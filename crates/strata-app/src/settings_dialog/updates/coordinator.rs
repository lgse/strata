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
    App,
    settings::Saved,
    settings_dialog::extras,
    shell,
    slots::{Later, WeakLater},
};

/// Minimum interval between successful automatic background checks within one process.
pub(super) const UPDATE_DUE_INTERVAL: Duration = Duration::from_secs(24 * 3600);
/// Backoff before retrying an automatic background check after a failed check.
pub(super) const UPDATE_RETRY_INTERVAL: Duration = Duration::from_secs(3600);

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

#[cfg(test)]
pub(super) type MethodResolveHook = std::rc::Rc<dyn Fn(Box<dyn FnOnce(UpdateMethod)>)>;

#[derive(Default)]
struct Coordinator {
    last_succeeded: Option<Instant>,
    next_due_at: Option<Instant>,
    check_in_flight: bool,
    in_flight_channel: Option<Channel>,
    generation: u64,
    current: Option<CompletedCheck>,
    revision: u64,
    observed_prefs: Option<(bool, Channel)>,
    windows: Vec<WeakLater<App>>,
    daily_timer: Option<glib::SourceId>,
    #[cfg(test)]
    test_check_hook: Option<super::CheckHook>,
    #[cfg(test)]
    test_method_override: Option<UpdateMethod>,
    #[cfg(test)]
    test_method_resolve_hook: Option<MethodResolveHook>,
    #[cfg(test)]
    test_daily_interval: Option<Duration>,
    #[cfg(test)]
    test_due_interval: Option<Duration>,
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

    fn due_interval(&self) -> Duration {
        #[cfg(test)]
        if let Some(interval) = self.test_due_interval {
            return interval;
        }
        UPDATE_DUE_INTERVAL
    }

    fn next_due_after(&self, result: &UpdateCheck, now: Instant) -> Instant {
        let wait = match result {
            UpdateCheck::Failed(_) => UPDATE_RETRY_INTERVAL,
            UpdateCheck::UpToDate | UpdateCheck::Available { .. } => self.due_interval(),
        };
        now + wait
    }

    fn timer_delay(&self) -> Duration {
        let now = self.now();
        let remaining = match self.next_due_at {
            Some(due) if due > now => ceil_millis(due.saturating_duration_since(now)),
            Some(_) => Duration::from_millis(1),
            None => self.due_interval(),
        };
        #[cfg(test)]
        if let Some(cap) = self.test_daily_interval {
            return remaining.min(cap).max(Duration::from_millis(1));
        }
        remaining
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

fn ceil_millis(duration: Duration) -> Duration {
    let millis = duration.as_millis();
    let rounded = if !duration.subsec_nanos().is_multiple_of(1_000_000) {
        millis.saturating_add(1)
    } else {
        millis
    };
    Duration::from_millis(u64::try_from(rounded).unwrap_or(u64::MAX).max(1))
}

pub(in crate::settings_dialog) fn qa_mode_active() -> bool {
    #[cfg(feature = "qa")]
    {
        crate::qa::is_active()
    }
    #[cfg(not(feature = "qa"))]
    {
        false
    }
}

fn auto_updates_supported() -> bool {
    updater_enabled() && !qa_mode_active()
}

fn auto_updates_supported_for(app: &App) -> bool {
    auto_updates_supported() && !app.browser.is_chooser_mode()
}

pub(super) fn update_check_due(next_due_at: Option<Instant>, now: Instant) -> bool {
    next_due_at.is_none_or(|due| now >= due)
}

/// The first successful check of a session refreshes past the 6-hour on-disk cache (still using ETags).
pub(super) fn force_due_update_check(last_succeeded: Option<Instant>) -> bool {
    last_succeeded.is_none()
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
    #[cfg(test)]
    if let Some(hook) = COORDINATOR.with(|c| c.borrow().test_method_resolve_hook.clone()) {
        hook(Box::new(callback));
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
    if !auto_updates_supported_for(app) {
        return;
    }
    if shell::live_update_preferences(app).0 {
        ensure_daily_timer();
    }
    let weak = shell::window_later(app).downgrade();
    glib::idle_add_local_once(move || {
        let Some(later) = weak.upgrade() else {
            return;
        };
        later.then(|app, _| {
            maybe_run_due_check(app);
            false
        });
        crate::host::queues::wake_pending();
    });
}

pub(super) fn ensure_daily_timer() {
    let already_running = COORDINATOR.with(|c| c.borrow().daily_timer.is_some());
    if already_running {
        return;
    }
    reschedule_daily_timer();
}

fn reschedule_daily_timer() {
    let previous = COORDINATOR.with(|c| c.borrow_mut().daily_timer.take());
    if let Some(id) = previous {
        id.remove();
    }
    if !auto_updates_supported() {
        return;
    }
    let delay = COORDINATOR.with(|c| {
        let mut coord = c.borrow_mut();
        if coord.observed_prefs.is_some_and(|(auto, _)| !auto) || coord.live_windows().is_empty() {
            return None;
        }
        Some(coord.timer_delay())
    });
    let Some(delay) = delay else {
        return;
    };
    let source = glib::timeout_add_local_once(delay, on_daily_timer_tick);
    COORDINATOR.with(|c| c.borrow_mut().daily_timer = Some(source));
}

enum TickAction {
    None,
    Reschedule,
    RunDueCheck,
}

struct PendingTick {
    ran: bool,
}

impl PendingTick {
    fn mark_ran(&mut self) {
        self.ran = true;
    }
}

impl Drop for PendingTick {
    fn drop(&mut self) {
        if self.ran {
            return;
        }
        let retry = COORDINATOR
            .try_with(|c| {
                let Ok(mut coord) = c.try_borrow_mut() else {
                    return false;
                };
                coord.daily_timer.is_none()
                    && !coord.check_in_flight
                    && coord.observed_prefs.is_none_or(|(auto, _)| auto)
                    && !coord.live_windows().is_empty()
            })
            .unwrap_or(false);
        if retry {
            glib::idle_add_local_once(on_daily_timer_tick);
        }
    }
}

fn on_daily_timer_tick() {
    COORDINATOR.with(|c| c.borrow_mut().daily_timer = None);
    let Some(later) = first_live_window() else {
        return;
    };
    let action = COORDINATOR.with(|c| {
        let coord = c.borrow();
        if coord.check_in_flight || !auto_updates_supported() {
            return TickAction::None;
        }
        if !update_check_due(coord.next_due_at, coord.now()) {
            return TickAction::Reschedule;
        }
        TickAction::RunDueCheck
    });
    match action {
        TickAction::None => {}
        TickAction::Reschedule => reschedule_daily_timer(),
        TickAction::RunDueCheck => {
            let mut pending = PendingTick { ran: false };
            later.then(move |app, _| {
                pending.mark_ran();
                maybe_run_due_check(app);
                false
            });
            crate::host::queues::wake_pending();
        }
    }
}

pub(crate) fn shutdown() {
    let timer = COORDINATOR.with(|c| {
        let mut coord = c.borrow_mut();
        coord.bump_generation();
        coord.check_in_flight = false;
        coord.in_flight_channel = None;
        coord.daily_timer.take()
    });
    if let Some(id) = timer {
        id.remove();
    }
}

pub(super) fn maybe_run_due_check(app: &mut App) {
    super::sync_observed_preferences(app);
    if due_check_blocked(app) {
        return;
    }
    let (last_succeeded, next_due_at, now) = COORDINATOR.with(|c| {
        let coord = c.borrow();
        (coord.last_succeeded, coord.next_due_at, coord.now())
    });
    if !update_check_due(next_due_at, now) {
        ensure_daily_timer();
        return;
    }
    let force = force_due_update_check(last_succeeded);
    let requested_channel = shell::live_update_preferences(app).1;
    let generation = begin_due_check(requested_channel);
    let guard = InFlightGuard::new(generation);
    let settings = shell::share_settings(app);
    extras::updates::check(app);

    resolve_update_method_async(move |method| {
        let mut guard = guard;
        if is_superseded(generation) {
            guard.disarm();
            return;
        }
        let channel = effective_update_channel(requested_channel, method);
        let receiver = spawn_due_check(channel, method, force);
        let mut due = DueCheck {
            settings,
            requested_channel,
            method,
            generation,
            guard,
        };
        glib::timeout_add_local(POLL_INTERVAL, move || due.poll(&receiver));
    });
}

fn due_check_blocked(app: &App) -> bool {
    if !auto_updates_supported_for(app) || !shell::live_update_preferences(app).0 {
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

/// Ensures an abandoned or dropped due check releases `check_in_flight` on drop.
struct InFlightGuard {
    generation: u64,
    armed: bool,
}

impl InFlightGuard {
    fn new(generation: u64) -> Self {
        Self {
            generation,
            armed: true,
        }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        if self.armed {
            finish_in_flight(self.generation);
        }
    }
}

struct DueCheck {
    settings: Saved,
    requested_channel: Channel,
    method: UpdateMethod,
    generation: u64,
    guard: InFlightGuard,
}

struct DueCheckOutcome {
    requested_channel: Channel,
    method: UpdateMethod,
    result: UpdateCheck,
    generation: u64,
}

impl DueCheck {
    fn poll(&mut self, receiver: &Receiver<UpdateCheck>) -> glib::ControlFlow {
        if is_superseded(self.generation) {
            self.guard.disarm();
            return glib::ControlFlow::Break;
        }
        let result = match receiver.try_recv() {
            Err(TryRecvError::Empty) => return glib::ControlFlow::Continue,
            Err(TryRecvError::Disconnected) => UpdateCheck::Failed(tr(UNEXPECTED_SYSTEM_ERROR)),
            Ok(result) => result,
        };
        self.guard.disarm();
        complete_due_check(
            &mut self.settings,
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

fn complete_due_check(settings: &mut Saved, outcome: DueCheckOutcome) {
    if is_superseded(outcome.generation) {
        return;
    }
    settings.follow();
    let prefs = settings.preferences();
    if !prefs.check_for_updates || prefs.release_channel() != outcome.requested_channel {
        let current = (prefs.check_for_updates, prefs.release_channel());
        observe_preferences(current);
        finish_in_flight(outcome.generation);
        return;
    }
    let channel = effective_update_channel(outcome.requested_channel, outcome.method);
    let completed = CompletedCheck {
        channel,
        method: outcome.method,
        result: outcome.result,
    };
    publish_completed(completed, outcome.generation, true);
}

fn finish_in_flight(generation: u64) {
    let cleared = COORDINATOR
        .try_with(|c| {
            let Ok(mut coord) = c.try_borrow_mut() else {
                return false;
            };
            if coord.generation == generation {
                coord.check_in_flight = false;
                coord.in_flight_channel = None;
                return true;
            }
            false
        })
        .unwrap_or(false);
    if !cleared {
        return;
    }
    let should_reschedule = COORDINATOR
        .try_with(|c| {
            c.try_borrow()
                .is_ok_and(|coord| coord.next_due_at.is_none_or(|due| due > coord.now()))
        })
        .unwrap_or(false);
    if should_reschedule {
        ensure_daily_timer();
    }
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
    let next_generation = COORDINATOR
        .try_with(|c| {
            let Ok(mut coord) = c.try_borrow_mut() else {
                return None;
            };
            if coord.generation == generation {
                coord.check_in_flight = false;
                coord.in_flight_channel = None;
                return Some(coord.bump_generation());
            }
            None
        })
        .unwrap_or(None);
    if let Some(next_generation) = next_generation {
        // Defer re-arming so a dropping window finishes releasing its queue before liveness is checked.
        glib::idle_add_local_once(move || {
            if !is_superseded(next_generation) {
                ensure_daily_timer();
            }
        });
    }
}

fn publish_completed(check: CompletedCheck, generation: u64, record_timestamp: bool) {
    let published = COORDINATOR.with(|c| {
        let mut coord = c.borrow_mut();
        if coord.generation != generation {
            return false;
        }
        coord.check_in_flight = false;
        coord.in_flight_channel = None;
        if record_timestamp {
            let now = coord.now();
            if !matches!(check.result, UpdateCheck::Failed(_)) {
                coord.last_succeeded = Some(now);
            }
            coord.next_due_at = Some(coord.next_due_after(&check.result, now));
        }
        coord.current = Some(check);
        coord.revision = coord.revision.saturating_add(1);
        true
    });
    if !published {
        return;
    }
    reschedule_daily_timer();
    notify_windows_sync();
}

pub(super) fn seed_observed_preferences(initial: (bool, Channel)) {
    COORDINATOR.with(|c| {
        c.borrow_mut().observed_prefs.get_or_insert(initial);
    });
}

pub(super) fn record_observed_preferences(current: (bool, Channel)) {
    COORDINATOR.with(|c| {
        c.borrow_mut().observed_prefs = Some(current);
    });
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ObservedTransition {
    Unchanged,
    AutoDisabled,
    Updated,
}

/// Applies process-wide preference transitions once across all windows.
pub(super) fn observe_preferences(current: (bool, Channel)) -> ObservedTransition {
    let previous = COORDINATOR.with(|c| {
        let mut coord = c.borrow_mut();
        let prev = coord.observed_prefs;
        coord.observed_prefs = Some(current);
        prev
    });
    let Some(previous) = previous else {
        return ObservedTransition::Unchanged;
    };
    if previous == current {
        return ObservedTransition::Unchanged;
    }
    if previous.0 && !current.0 {
        clear_for_auto_disabled();
        return ObservedTransition::AutoDisabled;
    }
    if !previous.0 && current.0 {
        ensure_daily_timer();
    }
    if previous.1 != current.1 {
        clear_for_channel(current.1);
    }
    ObservedTransition::Updated
}

/// Clears cached notices and supersedes any in-flight check when automatic checks are turned off.
pub(super) fn clear_for_auto_disabled() {
    let timer = COORDINATOR.with(|c| {
        let mut coord = c.borrow_mut();
        coord.check_in_flight = false;
        coord.in_flight_channel = None;
        coord.bump_generation();
        coord.current = None;
        coord.revision = coord.revision.saturating_add(1);
        coord.daily_timer.take()
    });
    if let Some(id) = timer {
        id.remove();
    }
    notify_windows_sync();
}

/// Clears cached notices and in-flight checks that belong to a different release channel.
pub(super) fn clear_for_channel(new_channel: Channel) {
    let (changed, cancelled_in_flight) = COORDINATOR.with(|c| {
        let mut coord = c.borrow_mut();
        let mut changed = false;
        let mut cancelled_in_flight = false;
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
            cancelled_in_flight = true;
        }
        (changed, cancelled_in_flight)
    });
    if cancelled_in_flight {
        ensure_daily_timer();
    }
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
    let selected = shell::live_update_preferences(app).1;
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
    crate::host::queues::wake_pending();
}

fn wake_windows_redraw() {
    for_each_window(|_| {});
}

/// Runs `work` in every browser window, which then redraws.
pub(in crate::settings_dialog) fn for_each_window(work: impl Fn(&mut App) + Clone + 'static) {
    let windows = COORDINATOR.with(|c| c.borrow_mut().live_windows());
    for later in windows {
        let work = work.clone();
        later.then(move |app, _| {
            work(app);
            true
        });
    }
    crate::host::queues::wake_pending();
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
pub(super) fn set_test_method_resolve_hook(hook: Option<MethodResolveHook>) {
    COORDINATOR.with(|c| c.borrow_mut().test_method_resolve_hook = hook);
}

#[cfg(test)]
pub(super) fn set_test_daily_interval(interval: Option<Duration>) {
    COORDINATOR.with(|c| c.borrow_mut().test_daily_interval = interval);
}

#[cfg(test)]
pub(super) fn set_test_due_interval(interval: Option<Duration>) {
    COORDINATOR.with(|c| c.borrow_mut().test_due_interval = interval);
}

#[cfg(test)]
pub(super) fn advance_test_clock(delta: Duration) {
    COORDINATOR.with(|c| c.borrow_mut().test_now_offset += delta);
}

#[cfg(test)]
pub(super) fn is_check_in_flight() -> bool {
    COORDINATOR.with(|c| c.borrow().check_in_flight)
}

#[cfg(test)]
pub(super) fn daily_timer_active() -> bool {
    COORDINATOR.with(|c| c.borrow().daily_timer.is_some())
}

#[cfg(test)]
mod tests;
