// SPDX-License-Identifier: MIT

//! `strata --unlock-volume DEVICE`: unlocks the encrypted volume a udiskie hook names.

use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

use gio::prelude::*;
use rune::{El, Tx};
use strata_core::i18n::tr;
use strata_fs::app::BrowserEvent;

use super::{
    crypto::{
        crypto_password_uuid_for_volume, gio_volume_is_encrypted, normalize_luks_uuid,
        orphaned_password_drives,
    },
    listing::{drive_identity, row_id_for_volume, unix_device},
    unlock,
};
use crate::{
    App,
    error_dialog::{self, Error},
    shell,
    slots::{Frame, Part, Place, Scope, Setup, WeakLater},
};

mod view;
#[cfg(test)]
pub(crate) use view::{CANCEL_KEY, DISMISS_KEY, STATUS_KEY};

/// Delay before showing the cancellable waiting card, matching `open_argument`.
const CONNECTING_DELAY: Duration = Duration::from_secs(1);
/// How long a device the hook announced may take to reach the volume monitor.
const APPEARANCE_WAIT: Duration = Duration::from_secs(8);

#[derive(Clone, Copy, Debug)]
struct WaitTimings {
    connecting_delay: Duration,
    appearance_wait: Duration,
}

impl Default for WaitTimings {
    fn default() -> Self {
        Self {
            connecting_delay: CONNECTING_DELAY,
            appearance_wait: APPEARANCE_WAIT,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Status {
    Waiting,
    NotFound,
}

struct MonitorSubscription {
    monitor: gio::VolumeMonitor,
    handlers: Vec<glib::SignalHandlerId>,
}

impl MonitorSubscription {
    fn disconnect(self) {
        for handler in self.handlers {
            self.monitor.disconnect(handler);
        }
    }
}

struct UnlockRequest {
    active: Cell<bool>,
    connecting_timer: RefCell<Option<glib::SourceId>>,
    timeout_timer: RefCell<Option<glib::SourceId>>,
    monitor: RefCell<Option<MonitorSubscription>>,
    #[cfg(test)]
    test_subscription: RefCell<Option<TestSignalSubscription>>,
}

impl UnlockRequest {
    fn new() -> Rc<Self> {
        Rc::new(Self {
            active: Cell::new(true),
            connecting_timer: RefCell::new(None),
            timeout_timer: RefCell::new(None),
            monitor: RefCell::new(None),
            #[cfg(test)]
            test_subscription: RefCell::new(None),
        })
    }

    fn is_active(&self) -> bool {
        self.active.get()
    }

    fn finish(&self) -> bool {
        if !self.active.replace(false) {
            return false;
        }
        if let Some(timer) = self.connecting_timer.take() {
            timer.remove();
        }
        if let Some(timer) = self.timeout_timer.take() {
            timer.remove();
        }
        if let Some(subscription) = self.monitor.take() {
            subscription.disconnect();
        }
        #[cfg(test)]
        if let Some(subscription) = self.test_subscription.take() {
            subscription.disconnect();
        }
        true
    }
}

/// Window-scoped state for an in-flight `--unlock-volume` wait and its status overlay.
#[derive(Default)]
pub(crate) struct UnlockArgument {
    active: Option<Rc<UnlockRequest>>,
    status: Option<Status>,
}

impl UnlockArgument {
    fn reset(&mut self) {
        if let Some(request) = self.active.take() {
            request.finish();
        }
        self.status = None;
    }

    fn is_active_request(&self, request: &Rc<UnlockRequest>) -> bool {
        self.active
            .as_ref()
            .is_some_and(|active| Rc::ptr_eq(active, request))
    }

    fn clear_active_if(&mut self, request: &Rc<UnlockRequest>) -> bool {
        if self.is_active_request(request) {
            self.active = None;
            return true;
        }
        false
    }
}

impl Drop for UnlockArgument {
    fn drop(&mut self) {
        self.reset();
    }
}

fn nothing(_: &App, _: &mut Frame<'_, App>) -> Option<El> {
    None
}

impl Part for UnlockArgument {
    const PLACE: Place<App> = Place::Overlays(nothing);
    const SCOPE: Scope = Scope::Window;

    fn new(_: &Setup<'_>) -> Self {
        Self::default()
    }
}

pub(crate) fn overlay(app: &App) -> Option<El> {
    Some(match app.unlock_argument.status? {
        Status::Waiting => view::waiting(&app.look),
        Status::NotFound => view::not_found(&app.look),
    })
}

pub(super) fn cancel(app: &mut App, tx: &mut Tx) {
    app.unlock_argument.reset();
    restore_focus(app, tx);
}

pub(super) fn dismiss(app: &mut App, tx: &mut Tx) {
    app.unlock_argument.status = None;
    restore_focus(app, tx);
}

/// Cancels an active wait or dismisses a not-found card when the user presses Escape.
pub(crate) fn dismiss_escape(app: &mut App, tx: &mut Tx) -> bool {
    match app.unlock_argument.status {
        Some(Status::Waiting) => {
            cancel(app, tx);
            true
        }
        Some(Status::NotFound) => {
            dismiss(app, tx);
            true
        }
        None => false,
    }
}

fn restore_focus(app: &mut App, tx: &mut Tx) {
    if let Some(view) = shell::view_focus(app) {
        tx.focus(view, true);
    }
    shell::settle(app, tx);
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct UnlockTarget {
    unix_device: Option<PathBuf>,
    uuid: Option<String>,
}

impl UnlockTarget {
    /// A device path or a LUKS UUID.
    pub(crate) fn parse(operand: &str) -> Option<Self> {
        if operand.starts_with('/') {
            return Some(Self {
                unix_device: Some(PathBuf::from(operand)),
                uuid: None,
            });
        }
        normalize_luks_uuid(operand).map(|uuid| Self {
            unix_device: None,
            uuid: Some(uuid),
        })
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct VolumeIdentity {
    pub(super) unix_device: Option<String>,
    pub(super) uuid: Option<String>,
    pub(super) crypto_uuid: Option<String>,
    pub(super) encrypted: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct DriveIdentity {
    pub(super) unix_device: Option<String>,
    pub(super) uuid: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Resolution {
    EncryptedVolume(usize),
    PasswordDrive(usize),
    NotEncrypted,
    Unmatched,
}

fn same_device(target: &UnlockTarget, device: Option<&str>) -> bool {
    target
        .unix_device
        .as_deref()
        .zip(device)
        .is_some_and(|(wanted, device)| Path::new(device) == wanted)
}

fn same_uuid(target: &UnlockTarget, candidate: Option<&str>) -> bool {
    target
        .uuid
        .as_deref()
        .zip(candidate.and_then(normalize_luks_uuid))
        .is_some_and(|(wanted, candidate)| wanted == candidate)
}

/// A device path wins over a UUID, and a volume over a password drive.
pub(super) fn classify(
    target: &UnlockTarget,
    volumes: &[VolumeIdentity],
    drives: &[DriveIdentity],
) -> Resolution {
    let by_device = volumes
        .iter()
        .position(|volume| same_device(target, volume.unix_device.as_deref()));
    let by_uuid = || {
        volumes.iter().position(|volume| {
            same_uuid(target, volume.uuid.as_deref())
                || same_uuid(target, volume.crypto_uuid.as_deref())
        })
    };
    if let Some(index) = by_device.or_else(by_uuid) {
        return if volumes[index].encrypted {
            Resolution::EncryptedVolume(index)
        } else {
            Resolution::NotEncrypted
        };
    }
    drives
        .iter()
        .position(|drive| {
            same_device(target, drive.unix_device.as_deref())
                || same_uuid(target, drive.uuid.as_deref())
        })
        .map_or(Resolution::Unmatched, Resolution::PasswordDrive)
}

enum Found {
    Volume(gio::Volume),
    PasswordDrive(gio::Drive),
    NotEncrypted,
    #[cfg(test)]
    TestAction(Box<dyn FnOnce(&mut App)>),
}

#[cfg(test)]
type LookupFn = Box<dyn FnMut(&UnlockTarget) -> Option<Found>>;

#[cfg(test)]
type SignalListener = (u64, Rc<dyn Fn()>);

#[cfg(test)]
struct TestSignalHub {
    next_id: Cell<u64>,
    listeners: RefCell<Vec<SignalListener>>,
}

#[cfg(test)]
impl TestSignalHub {
    fn new() -> Rc<Self> {
        Rc::new(Self {
            next_id: Cell::new(1),
            listeners: RefCell::new(Vec::new()),
        })
    }

    fn subscribe(self: &Rc<Self>, callback: Rc<dyn Fn()>) -> TestSignalSubscription {
        let id = self.next_id.get();
        self.next_id.set(id + 1);
        self.listeners.borrow_mut().push((id, callback));
        TestSignalSubscription {
            hub: Rc::clone(self),
            id,
        }
    }

    fn emit(&self) {
        let callbacks: Vec<Rc<dyn Fn()>> = self
            .listeners
            .borrow()
            .iter()
            .map(|(_, callback)| Rc::clone(callback))
            .collect();
        for callback in callbacks {
            callback();
        }
    }

    fn subscriber_count(&self) -> usize {
        self.listeners.borrow().len()
    }
}

#[cfg(test)]
struct TestSignalSubscription {
    hub: Rc<TestSignalHub>,
    id: u64,
}

#[cfg(test)]
impl TestSignalSubscription {
    fn disconnect(self) {
        self.hub
            .listeners
            .borrow_mut()
            .retain(|(id, _)| *id != self.id);
    }
}

#[cfg(test)]
thread_local! {
    static TEST_LOOKUP: RefCell<Option<LookupFn>> = const { RefCell::new(None) };
    static TEST_TIMINGS: Cell<Option<WaitTimings>> = const { Cell::new(None) };
    static TEST_SIGNALS: RefCell<Option<Rc<TestSignalHub>>> = const { RefCell::new(None) };
}

#[cfg(test)]
struct TestLookupGuard;

#[cfg(test)]
impl Drop for TestLookupGuard {
    fn drop(&mut self) {
        TEST_LOOKUP.with(|slot| {
            let _ = slot.borrow_mut().take();
        });
    }
}

#[cfg(test)]
fn override_lookup(
    lookup: impl FnMut(&UnlockTarget) -> Option<Found> + 'static,
) -> TestLookupGuard {
    TEST_LOOKUP.with(|slot| {
        *slot.borrow_mut() = Some(Box::new(lookup));
    });
    TestLookupGuard
}

#[cfg(test)]
struct TestTimingsGuard;

#[cfg(test)]
impl Drop for TestTimingsGuard {
    fn drop(&mut self) {
        TEST_TIMINGS.with(|slot| slot.set(None));
    }
}

#[cfg(test)]
fn override_timings(timings: WaitTimings) -> TestTimingsGuard {
    TEST_TIMINGS.with(|slot| slot.set(Some(timings)));
    TestTimingsGuard
}

#[cfg(test)]
struct TestMonitorGuard {
    hub: Rc<TestSignalHub>,
}

#[cfg(test)]
impl TestMonitorGuard {
    fn emit(&self) {
        self.hub.emit();
    }

    fn subscriber_count(&self) -> usize {
        self.hub.subscriber_count()
    }
}

#[cfg(test)]
impl Drop for TestMonitorGuard {
    fn drop(&mut self) {
        TEST_SIGNALS.with(|slot| {
            let _ = slot.borrow_mut().take();
        });
    }
}

#[cfg(test)]
fn install_test_monitor() -> TestMonitorGuard {
    let hub = TestSignalHub::new();
    TEST_SIGNALS.with(|slot| {
        *slot.borrow_mut() = Some(Rc::clone(&hub));
    });
    TestMonitorGuard { hub }
}

fn wait_timings() -> WaitTimings {
    #[cfg(test)]
    if let Some(timings) = TEST_TIMINGS.with(Cell::get) {
        return timings;
    }
    WaitTimings::default()
}

fn find(target: &UnlockTarget, monitor: Option<&gio::VolumeMonitor>) -> Option<Found> {
    #[cfg(test)]
    {
        let overridden =
            TEST_LOOKUP.with(|slot| slot.borrow_mut().as_mut().map(|lookup| lookup(target)));
        if let Some(found) = overridden {
            return found;
        }
    }
    let fallback;
    let monitor = match monitor {
        Some(monitor) => monitor,
        None => {
            fallback = gio::VolumeMonitor::get();
            &fallback
        }
    };
    let volumes = monitor.volumes();
    let drives = orphaned_password_drives(&volumes, &monitor.connected_drives());
    let volume_identities: Vec<VolumeIdentity> = volumes
        .iter()
        .map(|volume| VolumeIdentity {
            unix_device: unix_device(volume).map(String::from),
            uuid: volume.uuid().map(String::from),
            crypto_uuid: crypto_password_uuid_for_volume(volume),
            encrypted: gio_volume_is_encrypted(volume),
        })
        .collect();
    let drive_identities: Vec<DriveIdentity> = drives
        .iter()
        .map(|drive| DriveIdentity {
            unix_device: drive
                .identifier(gio::VOLUME_IDENTIFIER_KIND_UNIX_DEVICE.as_str())
                .map(String::from),
            uuid: drive
                .identifier(gio::VOLUME_IDENTIFIER_KIND_UUID.as_str())
                .map(String::from),
        })
        .collect();
    match classify(target, &volume_identities, &drive_identities) {
        Resolution::EncryptedVolume(index) => Some(Found::Volume(volumes[index].clone())),
        Resolution::PasswordDrive(index) => Some(Found::PasswordDrive(drives[index].clone())),
        Resolution::NotEncrypted => Some(Found::NotEncrypted),
        Resolution::Unmatched => None,
    }
}

fn tell(app: &mut App, message: String) {
    error_dialog::show(app, Error::new(tr("Unlock"), message));
}

fn apply(app: &mut App, found: Found) {
    match found {
        Found::Volume(volume) => {
            let id = row_id_for_volume(&volume);
            unlock::mount_volume(app, id, volume);
        }
        Found::PasswordDrive(drive) => {
            let id = drive_identity(&drive).unwrap_or_else(|| format!("drive:{}", drive.name()));
            unlock::start_password_drive(app, id, drive);
        }
        Found::NotEncrypted => tell(app, tr("This is not an encrypted volume")),
        #[cfg(test)]
        Found::TestAction(action) => action(app),
    }
}

fn schedule_if_live(later: WeakLater<App>, start: impl FnOnce(WeakLater<App>) + 'static) {
    glib::idle_add_local_once(move || {
        if later.is_live() {
            start(later);
        }
    });
}

/// Defers `start` until the window's initial folder emits its first `BrowserEvent::Reset`
/// so unlock dialogs never race ahead of initial startup.
fn after_first_folder(app: &App, start: impl FnOnce(WeakLater<App>) + 'static) {
    let later = shell::window_later(app).downgrade();
    if app.browser.active_location().is_some() {
        schedule_if_live(later, start);
        return;
    }
    let start = Cell::new(Some(start));
    app.browser.observe(move |event| {
        if !matches!(event, BrowserEvent::Reset) {
            return;
        }
        let Some(start) = start.take() else {
            return;
        };
        schedule_if_live(later.clone(), start);
    });
}

fn start_on_window(later: WeakLater<App>, target: UnlockTarget) {
    let Some(later) = later.upgrade() else {
        return;
    };
    later.then(move |app: &mut App, _| {
        start_wait(app, target);
        true
    });
    crate::host::queues::wake_pending();
}

// Subscribe before scanning so a newly appearing volume or drive cannot be missed.
fn start_wait(app: &mut App, target: UnlockTarget) {
    app.unlock_argument.reset();
    let request = UnlockRequest::new();
    app.unlock_argument.active = Some(Rc::clone(&request));

    let later = shell::window_later(app).downgrade();
    let monitor = subscribe_signals(&request, &later, &target);

    if let Some(found) = find(&target, monitor.as_ref()) {
        request.finish();
        app.unlock_argument.clear_active_if(&request);
        app.unlock_argument.status = None;
        apply(app, found);
        return;
    }

    let timings = wait_timings();
    install_connecting_timer(&request, &later, timings.connecting_delay);
    install_timeout_timer(&request, &later, target, timings.appearance_wait);
}

fn subscribe_signals(
    request: &Rc<UnlockRequest>,
    later: &WeakLater<App>,
    target: &UnlockTarget,
) -> Option<gio::VolumeMonitor> {
    #[cfg(test)]
    if let Some(hub) = TEST_SIGNALS.with(|slot| slot.borrow().clone()) {
        let on_event = make_signal_handler(request, later, target, None);
        request
            .test_subscription
            .replace(Some(hub.subscribe(on_event)));
        return None;
    }
    Some(subscribe_volume_monitor(request, later, target))
}

fn subscribe_volume_monitor(
    request: &Rc<UnlockRequest>,
    later: &WeakLater<App>,
    target: &UnlockTarget,
) -> gio::VolumeMonitor {
    let monitor = gio::VolumeMonitor::get();
    let on_event = make_signal_handler(request, later, target, Some(monitor.clone()));
    let handlers = vec![
        monitor.connect_volume_added({
            let on_event = Rc::clone(&on_event);
            move |_, _| on_event()
        }),
        monitor.connect_volume_changed({
            let on_event = Rc::clone(&on_event);
            move |_, _| on_event()
        }),
        monitor.connect_drive_connected({
            let on_event = Rc::clone(&on_event);
            move |_, _| on_event()
        }),
        monitor.connect_drive_changed(move |_, _| on_event()),
    ];
    request.monitor.replace(Some(MonitorSubscription {
        monitor: monitor.clone(),
        handlers,
    }));
    monitor
}

fn make_signal_handler(
    request: &Rc<UnlockRequest>,
    later: &WeakLater<App>,
    target: &UnlockTarget,
    monitor: Option<gio::VolumeMonitor>,
) -> Rc<dyn Fn()> {
    let request = Rc::clone(request);
    let later = later.clone();
    let target = target.clone();
    Rc::new(move || {
        if !request.is_active() {
            return;
        }
        let Some(strong_later) = later.upgrade() else {
            request.finish();
            return;
        };
        let Some(found) = find(&target, monitor.as_ref()) else {
            return;
        };
        if !request.finish() {
            return;
        }
        let done_request = Rc::clone(&request);
        strong_later.then(move |app: &mut App, _| complete_found(app, &done_request, found));
        crate::host::queues::wake_pending();
    })
}

fn install_connecting_timer(request: &Rc<UnlockRequest>, later: &WeakLater<App>, delay: Duration) {
    let timer_request = Rc::clone(request);
    let timer_later = later.clone();
    let timer = glib::timeout_add_local_once(delay, move || {
        timer_request.connecting_timer.take();
        if !timer_request.is_active() {
            return;
        }
        let Some(strong_later) = timer_later.upgrade() else {
            timer_request.finish();
            return;
        };
        let show_request = Rc::clone(&timer_request);
        strong_later.then(move |app: &mut App, _| show_waiting(app, &show_request));
        crate::host::queues::wake_pending();
    });
    request.connecting_timer.replace(Some(timer));
}

fn install_timeout_timer(
    request: &Rc<UnlockRequest>,
    later: &WeakLater<App>,
    target: UnlockTarget,
    wait: Duration,
) {
    let timer_request = Rc::clone(request);
    let timer_later = later.clone();
    let timer = glib::timeout_add_local_once(wait, move || {
        timer_request.timeout_timer.take();
        if !timer_request.finish() {
            return;
        }
        tracing::warn!(
            ?target,
            "encrypted volume was not found within the appearance wait"
        );
        let Some(strong_later) = timer_later.upgrade() else {
            return;
        };
        let done_request = Rc::clone(&timer_request);
        strong_later.then(move |app: &mut App, _| show_not_found(app, &done_request));
        crate::host::queues::wake_pending();
    });
    request.timeout_timer.replace(Some(timer));
}

fn show_waiting(app: &mut App, request: &Rc<UnlockRequest>) -> bool {
    if !request.is_active() || !app.unlock_argument.is_active_request(request) {
        return false;
    }
    app.unlock_argument.status = Some(Status::Waiting);
    true
}

fn show_not_found(app: &mut App, request: &Rc<UnlockRequest>) -> bool {
    if !app.unlock_argument.clear_active_if(request) {
        return false;
    }
    app.unlock_argument.status = Some(Status::NotFound);
    true
}

fn complete_found(app: &mut App, request: &Rc<UnlockRequest>, found: Found) -> bool {
    if !app.unlock_argument.clear_active_if(request) {
        return false;
    }
    app.unlock_argument.status = None;
    apply(app, found);
    true
}

/// Unlocks `target` in this window once the initial folder opens and the volume monitor shows it.
pub(crate) fn begin(app: &mut App, target: UnlockTarget) {
    app.unlock_argument.reset();
    after_first_folder(app, move |later| start_on_window(later, target));
}

#[cfg(test)]
mod tests;
