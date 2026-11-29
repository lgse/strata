// SPDX-License-Identifier: MIT

//! Process-wide automatic update check scheduler, shared result store, and sidebar notice feed.

use std::{
    cell::RefCell,
    sync::{
        OnceLock,
        mpsc::{Receiver, TryRecvError},
    },
    time::{Duration, Instant},
};

use strata_core::i18n::tr;
use strata_desktop::{
    build_info::{installed_version, updater_enabled},
    services::{
        Channel, InstallRequest, InstallSource, ReleaseMetadata, UpdateCheck, UpdateMethod,
        check_for_updates, update_method,
    },
};
use strata_fs::services::UNEXPECTED_SYSTEM_ERROR;

use super::{
    POLL_INTERVAL,
    messages::{effective_update_channel, offer_still_eligible},
};
use crate::{
    App, shell,
    slots::{Later, WeakLater},
};

/// Minimum interval between automatic background checks within one process.
pub(super) const UPDATE_DUE_INTERVAL: Duration = Duration::from_secs(24 * 3600);

static UPDATE_METHOD_CACHE: OnceLock<UpdateMethod> = OnceLock::new();

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AvailableUpdate {
    pub(crate) release: ReleaseMetadata,
    pub(crate) install: InstallRequest,
    pub(crate) method: UpdateMethod,
}

#[derive(Clone)]
pub(super) struct CompletedCheck {
    pub(super) channel: Channel,
    pub(super) method: UpdateMethod,
    pub(super) result: UpdateCheck,
}

#[derive(Default)]
struct Coordinator {
    last_completed: Option<Instant>,
    check_in_flight: bool,
    in_flight_channel: Option<Channel>,
    generation: u64,
    current: Option<CompletedCheck>,
    revision: u64,
    windows: Vec<WeakLater<App>>,
    daily_timer: Option<glib::SourceId>,
    #[cfg(test)]
    test_check_hook: Option<super::CheckHook>,
    #[cfg(test)]
    test_method_override: Option<UpdateMethod>,
    #[cfg(test)]
    test_daily_interval: Option<Duration>,
    #[cfg(test)]
    test_now_offset: Duration,
}

impl Coordinator {
    fn now(&self) -> Instant {
        #[cfg(test)]
        {
            Instant::now() + self.test_now_offset
        }
        #[cfg(not(test))]
        {
            Instant::now()
        }
    }

    fn bump_generation(&mut self) -> u64 {
        self.generation = self.generation.saturating_add(1);
        self.generation
    }

    fn live_windows(&mut self) -> Vec<Later<App>> {
        self.windows.retain(WeakLater::is_live);
        self.windows.iter().filter_map(WeakLater::upgrade).collect()
    }
}

thread_local! {
    static COORDINATOR: RefCell<Coordinator> = RefCell::new(Coordinator::default());
}

pub(super) fn update_check_due(last: Option<Instant>, now: Instant) -> bool {
    last.is_none_or(|completed| now.duration_since(completed) >= UPDATE_DUE_INTERVAL)
}

/// The first check of a session refreshes past the 6-hour on-disk cache (still using ETags).
pub(super) fn force_due_update_check(last: Option<Instant>) -> bool {
    last.is_none()
}

pub(super) fn cached_method() -> Option<UpdateMethod> {
    #[cfg(test)]
    if let Some(method) = COORDINATOR.with(|c| c.borrow().test_method_override) {
        return Some(method);
    }
    UPDATE_METHOD_CACHE.get().copied()
}

pub(super) fn detect_update_method() -> UpdateMethod {
    *UPDATE_METHOD_CACHE.get_or_init(|| {
        if let Some(managed) = InstallSource::detect().managed() {
            managed.find_installed_aur_helper();
        }
        update_method()
    })
}

/// Invokes `callback` on the UI thread, detecting the update method on a worker thread on miss.
pub(super) fn resolve_update_method_async(callback: impl FnOnce(UpdateMethod) + 'static) {
    if let Some(method) = cached_method() {
        callback(method);
        return;
    }
    glib::MainContext::default().spawn_local(async move {
        let detected = gio::spawn_blocking(detect_update_method).await;
        callback(detected.unwrap_or(UpdateMethod::InPlace));
    });
}

pub(crate) fn register_window(later: Later<App>) {
    COORDINATOR.with(|coord| {
        let mut coord = coord.borrow_mut();
        coord.windows.retain(WeakLater::is_live);
        coord.windows.push(later.downgrade());
    });
}

pub(crate) fn schedule_startup_check(app: &App) {
    if app.browser.is_chooser_mode() || !updater_enabled() {
        return;
    }
    ensure_daily_timer();
    let weak = shell::window_later(app).downgrade();
    glib::idle_add_local_once(move || {
        let Some(later) = weak.upgrade() else {
            return;
        };
        later.then(|app, _| {
            maybe_run_due_check(app);
            false
        });
        crate::host::windowed::wake_pending();
    });
}

pub(super) fn ensure_daily_timer() {
    if !updater_enabled() {
        return;
    }
    let already_running = COORDINATOR.with(|c| c.borrow().daily_timer.is_some());
    if already_running {
        return;
    }
    let interval = {
        #[cfg(test)]
        {
            COORDINATOR
                .with(|c| c.borrow().test_daily_interval)
                .unwrap_or(UPDATE_DUE_INTERVAL)
        }
        #[cfg(not(test))]
        {
            UPDATE_DUE_INTERVAL
        }
    };
    let source = glib::timeout_add_local(interval, on_daily_timer_tick);
    COORDINATOR.with(|c| c.borrow_mut().daily_timer = Some(source));
}

fn on_daily_timer_tick() -> glib::ControlFlow {
    let first = first_live_window();
    let Some(later) = first else {
        COORDINATOR.with(|c| c.borrow_mut().daily_timer = None);
        return glib::ControlFlow::Break;
    };
    later.then(|app, _| {
        maybe_run_due_check(app);
        false
    });
    crate::host::windowed::wake_pending();
    glib::ControlFlow::Continue
}

pub(crate) fn shutdown() {
    let timer = COORDINATOR.with(|c| c.borrow_mut().daily_timer.take());
    if let Some(id) = timer {
        id.remove();
    }
}

pub(super) fn maybe_run_due_check(app: &mut App) {
    super::sync_observed_preferences(app);
    if due_check_blocked(app) {
        return;
    }
    let (last_completed, now) = COORDINATOR.with(|c| {
        let coord = c.borrow();
        (coord.last_completed, coord.now())
    });
    if !update_check_due(last_completed, now) {
        return;
    }
    let force = force_due_update_check(last_completed);
    let requested_channel = shell::preferences(app).release_channel();
    let generation = begin_due_check(requested_channel);
    let weak_later = shell::window_later(app).downgrade();

    resolve_update_method_async(move |method| {
        if is_superseded(generation) {
            return;
        }
        let channel = effective_update_channel(requested_channel, method);
        let receiver = spawn_due_check(channel, method, force);
        let due = DueCheck {
            weak_later,
            requested_channel,
            method,
            generation,
        };
        glib::timeout_add_local(POLL_INTERVAL, move || due.poll(&receiver));
    });
}

fn due_check_blocked(app: &App) -> bool {
    if !updater_enabled() || app.browser.is_chooser_mode() {
        return true;
    }
    if !shell::preferences(app).check_for_updates {
        return true;
    }
    COORDINATOR.with(|c| {
        let coord = c.borrow();
        if coord.check_in_flight {
            return true;
        }
        #[cfg(test)]
        if coord.test_check_hook.is_none() {
            return true;
        }
        false
    })
}

fn begin_due_check(requested_channel: Channel) -> u64 {
    COORDINATOR.with(|c| {
        let mut coord = c.borrow_mut();
        coord.check_in_flight = true;
        coord.in_flight_channel = Some(requested_channel);
        coord.bump_generation()
    })
}

fn spawn_due_check(channel: Channel, method: UpdateMethod, force: bool) -> Receiver<UpdateCheck> {
    let version = installed_version();
    #[cfg(test)]
    if let Some(hook) = COORDINATOR.with(|c| c.borrow().test_check_hook.clone()) {
        return hook(channel, version, method, force);
    }
    check_for_updates(channel, version, method, force)
}

struct DueCheck {
    weak_later: WeakLater<App>,
    requested_channel: Channel,
    method: UpdateMethod,
    generation: u64,
}

struct DueCheckOutcome {
    requested_channel: Channel,
    method: UpdateMethod,
    result: UpdateCheck,
    generation: u64,
}

impl DueCheck {
    fn poll(&self, receiver: &Receiver<UpdateCheck>) -> glib::ControlFlow {
        if is_superseded(self.generation) {
            return glib::ControlFlow::Break;
        }
        let result = match receiver.try_recv() {
            Err(TryRecvError::Empty) => return glib::ControlFlow::Continue,
            Err(TryRecvError::Disconnected) => UpdateCheck::Failed(tr(UNEXPECTED_SYSTEM_ERROR)),
            Ok(result) => result,
        };
        dispatch_due_completion(
            &self.weak_later,
            DueCheckOutcome {
                requested_channel: self.requested_channel,
                method: self.method,
                result,
                generation: self.generation,
            },
        );
        glib::ControlFlow::Break
    }
}

fn dispatch_due_completion(weak_later: &WeakLater<App>, outcome: DueCheckOutcome) {
    let target = weak_later.upgrade().or_else(first_live_window);
    let Some(later) = target else {
        finish_in_flight(outcome.generation);
        return;
    };
    later.then(move |app, _| finish_due_check(app, outcome));
    crate::host::windowed::wake_pending();
}

fn finish_due_check(app: &mut App, outcome: DueCheckOutcome) -> bool {
    if is_superseded(outcome.generation) {
        return false;
    }
    let prefs = shell::preferences(app);
    if !prefs.check_for_updates || prefs.release_channel() != outcome.requested_channel {
        finish_in_flight(outcome.generation);
        return false;
    }
    let channel = effective_update_channel(outcome.requested_channel, outcome.method);
    let completed = CompletedCheck {
        channel,
        method: outcome.method,
        result: outcome.result,
    };
    publish_completed(completed, outcome.generation, true);
    super::sync_from_coordinator(app);
    true
}

fn finish_in_flight(generation: u64) {
    COORDINATOR.with(|c| {
        let mut coord = c.borrow_mut();
        if coord.generation == generation {
            coord.check_in_flight = false;
            coord.in_flight_channel = None;
        }
    });
}

/// Starts a row-initiated check, superseding any earlier check and hiding stale notices
/// while leaving other open Settings windows' existing display intact until the result lands.
pub(super) fn begin_row_check(selected_channel: Channel) -> u64 {
    let (generation, had_current) = COORDINATOR.with(|c| {
        let mut coord = c.borrow_mut();
        let had = coord.current.take().is_some();
        coord.check_in_flight = true;
        coord.in_flight_channel = Some(selected_channel);
        (coord.bump_generation(), had)
    });
    if had_current {
        wake_windows_redraw();
    }
    generation
}

pub(super) fn complete_row_check(
    channel: Channel,
    method: UpdateMethod,
    result: UpdateCheck,
    generation: u64,
) {
    if is_superseded(generation) {
        return;
    }
    publish_completed(
        CompletedCheck {
            channel,
            method,
            result,
        },
        generation,
        true,
    );
}

pub(super) fn abandon_row_check(channel: Channel, method: UpdateMethod, generation: u64) {
    if is_superseded(generation) {
        return;
    }
    publish_completed(
        CompletedCheck {
            channel,
            method,
            result: UpdateCheck::Failed(tr(UNEXPECTED_SYSTEM_ERROR)),
        },
        generation,
        false,
    );
}

pub(super) fn cancel_row_check(generation: u64) {
    COORDINATOR.with(|c| {
        let mut coord = c.borrow_mut();
        if coord.generation == generation {
            coord.check_in_flight = false;
            coord.in_flight_channel = None;
            coord.bump_generation();
        }
    });
}

fn publish_completed(check: CompletedCheck, generation: u64, record_timestamp: bool) {
    COORDINATOR.with(|c| {
        let mut coord = c.borrow_mut();
        if coord.generation != generation {
            return;
        }
        coord.check_in_flight = false;
        coord.in_flight_channel = None;
        if record_timestamp {
            coord.last_completed = Some(coord.now());
        }
        coord.current = Some(check);
        coord.revision = coord.revision.saturating_add(1);
    });
    notify_windows_sync();
}

/// Clears cached notices and supersedes any in-flight check when automatic checks are turned off.
pub(super) fn clear_for_auto_disabled() {
    COORDINATOR.with(|c| {
        let mut coord = c.borrow_mut();
        coord.check_in_flight = false;
        coord.in_flight_channel = None;
        coord.bump_generation();
        coord.current = None;
        coord.revision = coord.revision.saturating_add(1);
    });
    notify_windows_sync();
}

/// Clears cached notices and in-flight checks that belong to a different release channel.
pub(super) fn clear_for_channel(new_channel: Channel) {
    let changed = COORDINATOR.with(|c| {
        let mut coord = c.borrow_mut();
        let mut changed = false;
        let current_mismatch = coord.current.as_ref().is_some_and(|check| {
            check.channel != effective_update_channel(new_channel, check.method)
        });
        if current_mismatch {
            coord.current = None;
            coord.revision = coord.revision.saturating_add(1);
            changed = true;
        }
        if coord.check_in_flight && coord.in_flight_channel != Some(new_channel) {
            coord.check_in_flight = false;
            coord.in_flight_channel = None;
            coord.bump_generation();
            changed = true;
        }
        changed
    });
    if changed {
        notify_windows_sync();
    }
}

pub(super) fn is_superseded(generation: u64) -> bool {
    COORDINATOR.with(|c| c.borrow().generation != generation)
}

pub(super) fn current() -> Option<CompletedCheck> {
    COORDINATOR.with(|c| c.borrow().current.clone())
}

pub(super) fn revision() -> u64 {
    COORDINATOR.with(|c| c.borrow().revision)
}

pub(crate) fn available_update(app: &App) -> Option<AvailableUpdate> {
    if app.browser.is_chooser_mode() || !updater_enabled() {
        return None;
    }
    let selected = shell::preferences(app).release_channel();
    COORDINATOR.with(|c| {
        let coord = c.borrow();
        let check = coord.current.as_ref()?;
        if check.channel != effective_update_channel(selected, check.method) {
            return None;
        }
        let UpdateCheck::Available { release, install } = &check.result else {
            return None;
        };
        if !offer_still_eligible(selected, release.kind) {
            return None;
        }
        Some(AvailableUpdate {
            release: release.clone(),
            install: install.clone(),
            method: check.method,
        })
    })
}

fn first_live_window() -> Option<Later<App>> {
    COORDINATOR.with(|c| c.borrow_mut().live_windows().into_iter().next())
}

fn notify_windows_sync() {
    let windows = COORDINATOR.with(|c| c.borrow_mut().live_windows());
    for later in windows {
        later.then(|app, _| {
            super::sync_from_coordinator(app);
            true
        });
    }
    crate::host::windowed::wake_pending();
}

fn wake_windows_redraw() {
    let windows = COORDINATOR.with(|c| c.borrow_mut().live_windows());
    for later in windows {
        later.then(|_, _| true);
    }
    crate::host::windowed::wake_pending();
}

#[cfg(test)]
pub(super) fn set_test_check_hook(hook: Option<super::CheckHook>) {
    COORDINATOR.with(|c| c.borrow_mut().test_check_hook = hook);
}

#[cfg(test)]
pub(super) fn test_check_hook() -> Option<super::CheckHook> {
    COORDINATOR.with(|c| c.borrow().test_check_hook.clone())
}

#[cfg(test)]
pub(super) fn set_test_method_override(method: Option<UpdateMethod>) {
    COORDINATOR.with(|c| c.borrow_mut().test_method_override = method);
}

#[cfg(test)]
pub(super) fn set_test_daily_interval(interval: Option<Duration>) {
    COORDINATOR.with(|c| c.borrow_mut().test_daily_interval = interval);
}

#[cfg(test)]
pub(super) fn advance_test_clock(delta: Duration) {
    COORDINATOR.with(|c| c.borrow_mut().test_now_offset += delta);
}

#[cfg(test)]
mod tests;
