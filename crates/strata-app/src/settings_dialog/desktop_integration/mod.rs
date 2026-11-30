// SPDX-License-Identifier: MIT

//! Desktop integration settings: System file manager (portal + default file manager)
//! and Unlock encrypted volumes (udiskie).

#[cfg(test)]
mod tests;
mod view;

use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use rune::Tx;
use strata_core::i18n::tr;
use strata_desktop::{
    build_info,
    portal_setup::{
        self, FileManagerStatus, PortalStatus,
        udiskie::{self, UdiskieChange, UdiskieStatus},
    },
};

pub(in crate::settings_dialog) use view::section;

use crate::{App, settings_dialog::PageId, slots::Later};

const POLL_INTERVAL_SECS: f64 = 2.0;

static SETUP_RUNNING: AtomicBool = AtomicBool::new(false);

/// Process-wide mutual exclusion for desktop integration changes across windows and dialogs.
struct SetupLock;

impl Drop for SetupLock {
    fn drop(&mut self) {
        SETUP_RUNNING.store(false, Ordering::Release);
    }
}

fn try_acquire_setup_lock() -> Option<SetupLock> {
    SETUP_RUNNING
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .ok()
        .map(|_| SetupLock)
}

pub(super) fn setup_running() -> bool {
    SETUP_RUNNING.load(Ordering::Acquire)
}

pub(super) const PORTAL_PACKAGE_NOTE: &str = "The package that installed this build provides the file chooser portal and the file manager service. Enable them in your system configuration as the package documentation describes.";
pub(super) const UDISKIE_PACKAGE_NOTE: &str = "The package that installed this build provides the udiskie unlock hook. Configure udiskie in your system configuration as the package documentation describes.";

pub(super) type PortalPair = (PortalStatus, FileManagerStatus);
#[cfg(test)]
type PortalCheckResult = Result<PortalPair, String>;
type BlockingWork<T> = Box<dyn FnOnce() -> Result<T, String> + Send>;

#[cfg(test)]
pub(super) struct TestBackend {
    pub(super) portal_status: std::sync::Arc<dyn Fn() -> PortalCheckResult + Send + Sync>,
    pub(super) portal_apply: std::sync::Arc<dyn Fn(bool) -> Result<bool, String> + Send + Sync>,
    pub(super) udiskie_status:
        std::sync::Arc<dyn Fn() -> Result<UdiskieStatus, String> + Send + Sync>,
    pub(super) udiskie_apply:
        std::sync::Arc<dyn Fn(bool) -> Result<UdiskieChange, String> + Send + Sync>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Applying {
    Enable,
    Disable,
}

impl Applying {
    fn from_enable(enable: bool) -> Self {
        if enable { Self::Enable } else { Self::Disable }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MessageKind {
    StatusError,
    ApplyError,
    RestartNotice,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct InlineMessage {
    pub(super) text: String,
    pub(super) kind: MessageKind,
}

impl InlineMessage {
    pub(super) fn new(text: String, kind: MessageKind) -> Self {
        Self { text, kind }
    }

    pub(super) fn is_error(&self) -> bool {
        matches!(
            self.kind,
            MessageKind::StatusError | MessageKind::ApplyError
        )
    }
}

pub(super) struct RowState<T> {
    pub(super) checking: bool,
    pub(super) applying: Option<Applying>,
    pub(super) known: bool,
    pub(super) status: Option<T>,
    pub(super) message: Option<InlineMessage>,
    check_generation: u64,
}

impl<T> Default for RowState<T> {
    fn default() -> Self {
        Self {
            checking: false,
            applying: None,
            known: false,
            status: None,
            message: None,
            check_generation: 0,
        }
    }
}

impl<T> RowState<T> {
    pub(super) fn busy(&self) -> bool {
        self.checking || self.applying.is_some()
    }

    pub(super) fn has_error(&self) -> bool {
        self.message.as_ref().is_some_and(InlineMessage::is_error)
    }

    fn can_apply(&self, runtime_enabled: bool) -> bool {
        runtime_enabled && !self.busy() && self.known
    }

    fn set_message(&mut self, text: String, kind: MessageKind) {
        self.message = (!text.is_empty()).then_some(InlineMessage::new(text, kind));
    }

    fn clear_status_error(&mut self) {
        if self
            .message
            .as_ref()
            .is_some_and(|message| message.kind == MessageKind::StatusError)
        {
            self.message = None;
        }
    }

    fn start_check(&mut self) -> Option<u64> {
        if self.busy() {
            return None;
        }
        self.checking = true;
        self.check_generation = self.check_generation.saturating_add(1);
        Some(self.check_generation)
    }

    fn cancel_check(&mut self) {
        self.checking = false;
        self.check_generation = self.check_generation.saturating_add(1);
    }

    fn show_result(&mut self, result: Result<T, String>) {
        match result {
            Ok(value) => {
                self.known = true;
                self.status = Some(value);
                self.clear_status_error();
            }
            Err(error) => {
                self.known = false;
                self.status = None;
                self.set_message(
                    rust_i18n::t!("Integration status unavailable: %{error}", error = error)
                        .into_owned(),
                    MessageKind::StatusError,
                );
            }
        }
    }

    fn finish_check(
        &mut self,
        generation: u64,
        result: Result<T, String>,
        post_message: Option<InlineMessage>,
    ) -> bool {
        if self.check_generation != generation {
            return false;
        }
        self.checking = false;
        self.show_result(result);
        if let Some(message) = post_message {
            self.set_message(message.text, message.kind);
        }
        true
    }

    fn begin_apply(&mut self, runtime_enabled: bool, enable: bool) -> Option<SetupLock> {
        if !self.can_apply(runtime_enabled) {
            return None;
        }
        let Some(lock) = try_acquire_setup_lock() else {
            self.set_message(
                tr("Another integration change is running. Try again when it finishes."),
                MessageKind::ApplyError,
            );
            return None;
        };
        self.applying = Some(Applying::from_enable(enable));
        self.message = None;
        Some(lock)
    }
}

trait IntegrationRow: Sized + Send + 'static {
    type ApplyOutput: Send + 'static;

    fn row(state: &mut DesktopIntegrationState) -> &mut RowState<Self>;
    fn check_work(state: &DesktopIntegrationState) -> BlockingWork<Self>;
    fn apply_work(state: &DesktopIntegrationState, enable: bool)
    -> BlockingWork<Self::ApplyOutput>;
    fn on_status_ok(_state: &mut DesktopIntegrationState, _value: &Self) {}
    fn apply_notice(result: Result<Self::ApplyOutput, String>) -> Option<InlineMessage>;
}

impl IntegrationRow for PortalPair {
    type ApplyOutput = bool;

    fn row(state: &mut DesktopIntegrationState) -> &mut RowState<Self> {
        &mut state.portal
    }

    fn check_work(state: &DesktopIntegrationState) -> BlockingWork<Self> {
        #[cfg(test)]
        if let Some(hook) = state.backend.as_ref().map(|b| b.portal_status.clone()) {
            return Box::new(move || hook());
        }
        let _ = state;
        Box::new(|| {
            Ok((
                portal_setup::status()?,
                portal_setup::file_manager_status()?,
            ))
        })
    }

    fn apply_work(state: &DesktopIntegrationState, enable: bool) -> BlockingWork<bool> {
        #[cfg(test)]
        if let Some(hook) = state.backend.as_ref().map(|b| b.portal_apply.clone()) {
            return Box::new(move || hook(enable));
        }
        let _ = state;
        Box::new(move || {
            if enable {
                let outcome = portal_setup::install_outcome()?;
                portal_setup::install_file_manager()?;
                Ok(outcome.restart_needed)
            } else {
                portal_setup::uninstall_file_manager()?;
                let outcome = portal_setup::uninstall_outcome()?;
                Ok(outcome.restart_needed)
            }
        })
    }

    fn apply_notice(result: Result<bool, String>) -> Option<InlineMessage> {
        match result {
            Ok(true) => Some(InlineMessage::new(
                tr(portal_setup::PORTAL_RESTART_WARNING),
                MessageKind::RestartNotice,
            )),
            Ok(false) => None,
            Err(error) => Some(InlineMessage::new(error, MessageKind::ApplyError)),
        }
    }
}

impl IntegrationRow for UdiskieStatus {
    type ApplyOutput = UdiskieChange;

    fn row(state: &mut DesktopIntegrationState) -> &mut RowState<Self> {
        &mut state.udiskie
    }

    fn check_work(state: &DesktopIntegrationState) -> BlockingWork<Self> {
        #[cfg(test)]
        if let Some(hook) = state.backend.as_ref().map(|b| b.udiskie_status.clone()) {
            return Box::new(move || hook());
        }
        let _ = state;
        Box::new(udiskie::status)
    }

    fn apply_work(state: &DesktopIntegrationState, enable: bool) -> BlockingWork<UdiskieChange> {
        #[cfg(test)]
        if let Some(hook) = state.backend.as_ref().map(|b| b.udiskie_apply.clone()) {
            return Box::new(move || hook(enable));
        }
        let _ = state;
        Box::new(move || {
            if enable {
                udiskie::install()
            } else {
                udiskie::uninstall()
            }
        })
    }

    fn on_status_ok(state: &mut DesktopIntegrationState, value: &Self) {
        state.udiskie_available = value.available;
    }

    fn apply_notice(result: Result<UdiskieChange, String>) -> Option<InlineMessage> {
        match result {
            Ok(change) => change
                .restart_warning()
                .map(|warning| InlineMessage::new(warning, MessageKind::RestartNotice)),
            Err(error) => Some(InlineMessage::new(error, MessageKind::ApplyError)),
        }
    }
}

pub(in crate::settings_dialog) struct DesktopIntegrationState {
    later: Later<App>,
    pub(super) portal: RowState<PortalPair>,
    pub(super) udiskie: RowState<UdiskieStatus>,
    pub(super) udiskie_available: bool,
    next_poll_at: Option<f64>,
    last_setup_running: bool,
    #[cfg(test)]
    pub(super) runtime_override: Option<bool>,
    #[cfg(test)]
    pub(super) backend: Option<TestBackend>,
}

impl DesktopIntegrationState {
    pub(in crate::settings_dialog) fn new(later: Later<App>) -> Self {
        Self {
            later,
            portal: RowState::default(),
            udiskie: RowState::default(),
            udiskie_available: false,
            next_poll_at: None,
            last_setup_running: false,
            #[cfg(test)]
            runtime_override: None,
            #[cfg(test)]
            backend: None,
        }
    }

    pub(super) fn runtime_enabled(&self) -> bool {
        #[cfg(test)]
        if let Some(enabled) = self.runtime_override {
            return enabled;
        }
        build_info::runtime_integrations_enabled()
    }

    pub(in crate::settings_dialog) fn udiskie_available(&self) -> bool {
        if !self.runtime_enabled() {
            return true;
        }
        self.udiskie_available
    }

    pub(in crate::settings_dialog) fn closed(&mut self) {
        self.next_poll_at = None;
        self.portal.cancel_check();
        self.udiskie.cancel_check();
    }
}

pub(in crate::settings_dialog) fn on_open(app: &mut App) {
    if !app.settings_dialog.desktop_integration.runtime_enabled() {
        return;
    }
    let state = &mut app.settings_dialog.desktop_integration;
    state.next_poll_at = None;
    state.last_setup_running = setup_running();
    reload::<UdiskieStatus>(app, None);
    if app.settings_dialog.page == PageId::General {
        reload::<PortalPair>(app, None);
    }
}

pub(in crate::settings_dialog) fn on_page_selected(app: &mut App, page: PageId) {
    if page != PageId::General || !app.settings_dialog.desktop_integration.runtime_enabled() {
        return;
    }
    let state = &mut app.settings_dialog.desktop_integration;
    state.next_poll_at = None;
    state.last_setup_running = setup_running();
    reload::<PortalPair>(app, None);
    reload::<UdiskieStatus>(app, None);
}

pub(in crate::settings_dialog) fn poll(app: &mut App, clock: f64, tx: &mut Tx) -> bool {
    let state = &mut app.settings_dialog.desktop_integration;
    if !state.runtime_enabled() {
        return false;
    }
    if app.settings_dialog.page != PageId::General {
        state.next_poll_at = None;
        return false;
    }
    let setup_running = setup_running();
    let changed = state.last_setup_running != setup_running;
    state.last_setup_running = setup_running;
    if !advance_poll_timer(state, clock, tx) {
        return changed;
    }
    if !setup_running {
        reload::<PortalPair>(app, None);
        reload::<UdiskieStatus>(app, None);
    }
    changed
}

fn advance_poll_timer(state: &mut DesktopIntegrationState, clock: f64, tx: &mut Tx) -> bool {
    let Some(target) = state.next_poll_at else {
        state.next_poll_at = Some(clock + POLL_INTERVAL_SECS);
        tx.wake_after(Duration::from_secs_f64(POLL_INTERVAL_SECS));
        return false;
    };
    if clock < target {
        tx.wake_after(Duration::from_secs_f64((target - clock).max(0.01)));
        return false;
    }
    state.next_poll_at = Some(clock + POLL_INTERVAL_SECS);
    tx.wake_after(Duration::from_secs_f64(POLL_INTERVAL_SECS));
    true
}

pub(super) fn apply_portal(app: &mut App, enable: bool) {
    apply::<PortalPair>(app, enable);
}

pub(super) fn apply_udiskie(app: &mut App, enable: bool) {
    apply::<UdiskieStatus>(app, enable);
}

fn reload<R: IntegrationRow>(app: &mut App, post_message: Option<InlineMessage>) {
    let state = &mut app.settings_dialog.desktop_integration;
    let Some(generation) = R::row(state).start_check() else {
        return;
    };
    let work = R::check_work(state);
    spawn_blocking_work(&state.later, work, check_join_error, move |app, result| {
        finish_check::<R>(app, generation, result, post_message)
    });
}

fn finish_check<R: IntegrationRow>(
    app: &mut App,
    generation: u64,
    result: Result<R, String>,
    post_message: Option<InlineMessage>,
) -> bool {
    let state = &mut app.settings_dialog.desktop_integration;
    if R::row(state).check_generation != generation {
        return false;
    }
    if let Ok(value) = &result {
        R::on_status_ok(state, value);
    }
    R::row(state).finish_check(generation, result, post_message)
}

fn apply<R: IntegrationRow>(app: &mut App, enable: bool) {
    let state = &mut app.settings_dialog.desktop_integration;
    let runtime = state.runtime_enabled();
    let Some(lock) = R::row(state).begin_apply(runtime, enable) else {
        return;
    };
    let work = R::apply_work(state, enable);
    spawn_blocking_work(
        &state.later,
        move || {
            let _lock = lock;
            work()
        },
        apply_join_error,
        finish_apply::<R>,
    );
}

fn finish_apply<R: IntegrationRow>(app: &mut App, result: Result<R::ApplyOutput, String>) -> bool {
    let state = &mut app.settings_dialog.desktop_integration;
    R::row(state).applying = None;
    let notice = R::apply_notice(result);
    reload::<R>(app, notice);
    true
}

fn spawn_blocking_work<R, F, OnDone>(
    later: &Later<App>,
    work: F,
    on_join_error: fn(String) -> String,
    on_done: OnDone,
) where
    R: Send + 'static,
    F: FnOnce() -> Result<R, String> + Send + 'static,
    OnDone: FnOnce(&mut App, Result<R, String>) -> bool + 'static,
{
    let weak = later.downgrade();
    glib::MainContext::default().spawn_local(async move {
        let result = match gio::spawn_blocking(work).await {
            Ok(outcome) => outcome,
            Err(error) => Err(on_join_error(format!("{error:?}"))),
        };
        if let Some(later) = weak.upgrade() {
            later.then(move |app, _| on_done(app, result));
        }
    });
}

fn check_join_error(error: String) -> String {
    rust_i18n::t!(
        "Could not check integration status: %{error}",
        error = error
    )
    .into_owned()
}

fn apply_join_error(error: String) -> String {
    rust_i18n::t!("Integration change failed: %{error}", error = error).into_owned()
}
