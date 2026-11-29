// SPDX-License-Identifier: MIT

//! Desktop integration settings: System file manager (portal + default file manager)
//! and Unlock encrypted volumes (udiskie).

#[cfg(test)]
mod tests;
mod view;

use std::time::Duration;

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

use crate::{
    App,
    portal_offer::{self, SetupLock},
    settings_dialog::PageId,
    slots::Later,
};

const POLL_INTERVAL_SECS: f64 = 2.0;

pub(super) const PORTAL_PACKAGE_NOTE: &str = "The package that installed this build provides the file chooser portal and the file manager service. Enable them in your system configuration as the package documentation describes.";
pub(super) const UDISKIE_PACKAGE_NOTE: &str = "The package that installed this build provides the udiskie unlock hook. Configure udiskie in your system configuration as the package documentation describes.";

type PortalCheckResult = Result<(PortalStatus, FileManagerStatus), String>;

#[cfg(test)]
pub(super) struct TestBackend {
    pub(super) portal_status: std::rc::Rc<dyn Fn() -> PortalCheckResult>,
    pub(super) portal_apply: std::rc::Rc<dyn Fn(bool) -> Result<(), String>>,
    pub(super) udiskie_status: std::rc::Rc<dyn Fn() -> Result<UdiskieStatus, String>>,
    pub(super) udiskie_apply: std::rc::Rc<dyn Fn(bool) -> Result<UdiskieChange, String>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Applying {
    Enable,
    Disable,
}

pub(super) struct InlineMessage {
    pub(super) text: String,
    pub(super) is_error: bool,
}

#[derive(Default)]
pub(super) struct PortalRowState {
    pub(super) checking: bool,
    pub(super) applying: Option<Applying>,
    _lock: Option<SetupLock>,
    pub(super) known: bool,
    pub(super) status: Option<(PortalStatus, FileManagerStatus)>,
    pub(super) message: Option<InlineMessage>,
    check_generation: u64,
}

impl PortalRowState {
    pub(super) fn busy(&self) -> bool {
        self.checking || self.applying.is_some()
    }

    pub(super) fn has_error(&self) -> bool {
        self.message.as_ref().is_some_and(|m| m.is_error)
    }

    fn set_message(&mut self, text: String, is_error: bool) {
        self.message = (!text.is_empty()).then_some(InlineMessage { text, is_error });
    }

    fn show_result(&mut self, result: PortalCheckResult) {
        match result {
            Ok((chooser, manager)) => {
                self.known = true;
                self.status = Some((chooser, manager));
                if !self.has_error() {
                    self.message = None;
                }
            }
            Err(error) => {
                self.known = false;
                self.status = None;
                self.set_message(
                    rust_i18n::t!("Integration status unavailable: %{error}", error = error)
                        .into_owned(),
                    true,
                );
            }
        }
    }
}

#[derive(Default)]
pub(super) struct UdiskieRowState {
    pub(super) checking: bool,
    pub(super) applying: Option<Applying>,
    _lock: Option<SetupLock>,
    pub(super) known: bool,
    pub(super) available: bool,
    pub(super) status: Option<UdiskieStatus>,
    pub(super) message: Option<InlineMessage>,
    check_generation: u64,
}

impl UdiskieRowState {
    pub(super) fn busy(&self) -> bool {
        self.checking || self.applying.is_some()
    }

    pub(super) fn has_error(&self) -> bool {
        self.message.as_ref().is_some_and(|m| m.is_error)
    }

    fn set_message(&mut self, text: String, is_error: bool) {
        self.message = (!text.is_empty()).then_some(InlineMessage { text, is_error });
    }

    fn show_result(&mut self, result: Result<UdiskieStatus, String>) {
        match result {
            Ok(status) => {
                self.available = status.available;
                self.known = true;
                self.status = Some(status);
            }
            Err(error) => {
                self.known = false;
                self.status = None;
                self.set_message(
                    rust_i18n::t!("Integration status unavailable: %{error}", error = error)
                        .into_owned(),
                    true,
                );
            }
        }
    }
}

pub(in crate::settings_dialog) struct DesktopIntegrationState {
    later: Later<App>,
    pub(super) portal: PortalRowState,
    pub(super) udiskie: UdiskieRowState,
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
            portal: PortalRowState::default(),
            udiskie: UdiskieRowState::default(),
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
        self.udiskie.available
    }

    pub(in crate::settings_dialog) fn closed(&mut self) {
        self.next_poll_at = None;
        self.portal.checking = false;
        self.portal.check_generation = self.portal.check_generation.saturating_add(1);
        self.udiskie.checking = false;
        self.udiskie.check_generation = self.udiskie.check_generation.saturating_add(1);
    }
}

pub(in crate::settings_dialog) fn on_open(app: &mut App) {
    if !app.settings_dialog.desktop_integration.runtime_enabled() {
        return;
    }
    let state = &mut app.settings_dialog.desktop_integration;
    state.next_poll_at = None;
    state.last_setup_running = portal_offer::setup_running();
    reload_udiskie(app, None);
    if app.settings_dialog.page == PageId::General {
        reload_portal(app, None);
    }
}

pub(in crate::settings_dialog) fn on_page_selected(app: &mut App, page: PageId) {
    if page != PageId::General || !app.settings_dialog.desktop_integration.runtime_enabled() {
        return;
    }
    let portal = &app.settings_dialog.desktop_integration.portal;
    if !portal.busy() {
        reload_portal(app, None);
    }
}

pub(in crate::settings_dialog) fn poll(app: &mut App, clock: f64, tx: &mut Tx) -> bool {
    let state = &mut app.settings_dialog.desktop_integration;
    if !state.runtime_enabled() {
        return false;
    }
    let setup_running = portal_offer::setup_running();
    let changed = state.last_setup_running != setup_running;
    state.last_setup_running = setup_running;
    let target = match state.next_poll_at {
        Some(target) => target,
        None => {
            state.next_poll_at = Some(clock + POLL_INTERVAL_SECS);
            tx.wake_after(Duration::from_secs_f64(POLL_INTERVAL_SECS));
            return changed;
        }
    };
    if clock < target {
        tx.wake_after(Duration::from_secs_f64((target - clock).max(0.01)));
        return changed;
    }
    state.next_poll_at = Some(clock + POLL_INTERVAL_SECS);
    tx.wake_after(Duration::from_secs_f64(POLL_INTERVAL_SECS));
    if !setup_running {
        if app.settings_dialog.page == PageId::General {
            reload_portal(app, None);
        }
        reload_udiskie(app, None);
    }
    changed
}

pub(super) fn apply_portal(app: &mut App, enable: bool) {
    let state = &mut app.settings_dialog.desktop_integration;
    if !state.runtime_enabled() || state.portal.busy() || !state.portal.known {
        return;
    }
    let Some(lock) = portal_offer::try_acquire_setup_lock() else {
        state.portal.set_message(
            tr("Another integration change is running. Try again when it finishes."),
            true,
        );
        return;
    };
    state.portal.applying = Some(if enable {
        Applying::Enable
    } else {
        Applying::Disable
    });
    state.portal._lock = Some(lock);
    state.portal.message = None;
    spawn_portal_apply(app, enable);
}

pub(super) fn apply_udiskie(app: &mut App, enable: bool) {
    let state = &mut app.settings_dialog.desktop_integration;
    if !state.runtime_enabled() || state.udiskie.busy() || !state.udiskie.known {
        return;
    }
    let Some(lock) = portal_offer::try_acquire_setup_lock() else {
        state.udiskie.set_message(
            tr("Another integration change is running. Try again when it finishes."),
            true,
        );
        return;
    };
    state.udiskie.applying = Some(if enable {
        Applying::Enable
    } else {
        Applying::Disable
    });
    state.udiskie._lock = Some(lock);
    state.udiskie.message = None;
    spawn_udiskie_apply(app, enable);
}

fn reload_portal(app: &mut App, failure: Option<String>) {
    let state = &mut app.settings_dialog.desktop_integration;
    if state.portal.busy() {
        return;
    }
    state.portal.checking = true;
    state.portal.check_generation = state.portal.check_generation.saturating_add(1);
    let generation = state.portal.check_generation;
    let weak = state.later.downgrade();
    #[cfg(test)]
    if let Some(hook) = state.backend.as_ref().map(|b| b.portal_status.clone()) {
        glib::MainContext::default().spawn_local(async move {
            let result = hook();
            if let Some(later) = weak.upgrade() {
                later.then(move |app, _| finish_portal_check(app, generation, result, failure));
            }
        });
        return;
    }
    glib::MainContext::default().spawn_local(async move {
        let result = match gio::spawn_blocking(|| {
            Ok::<_, String>((
                portal_setup::status()?,
                portal_setup::file_manager_status()?,
            ))
        })
        .await
        {
            Ok(outcome) => outcome,
            Err(error) => Err(rust_i18n::t!(
                "Could not check integration status: %{error}",
                error = format!("{error:?}")
            )
            .into_owned()),
        };
        if let Some(later) = weak.upgrade() {
            later.then(move |app, _| finish_portal_check(app, generation, result, failure));
        }
    });
}

fn finish_portal_check(
    app: &mut App,
    generation: u64,
    result: PortalCheckResult,
    failure: Option<String>,
) -> bool {
    let portal = &mut app.settings_dialog.desktop_integration.portal;
    if portal.check_generation != generation {
        return false;
    }
    portal.checking = false;
    portal.show_result(result);
    if let Some(error) = failure {
        portal.set_message(error, true);
    }
    true
}

fn spawn_portal_apply(app: &App, enable: bool) {
    let state = &app.settings_dialog.desktop_integration;
    let weak = state.later.downgrade();
    #[cfg(test)]
    if let Some(hook) = state.backend.as_ref().map(|b| b.portal_apply.clone()) {
        glib::MainContext::default().spawn_local(async move {
            let result = hook(enable);
            if let Some(later) = weak.upgrade() {
                later.then(move |app, _| finish_portal_apply(app, result));
            }
        });
        return;
    }
    glib::MainContext::default().spawn_local(async move {
        let result = match gio::spawn_blocking(move || {
            if enable {
                portal_setup::install()?;
                portal_setup::install_file_manager()?;
            } else {
                portal_setup::uninstall_file_manager()?;
                portal_setup::uninstall()?;
            }
            Ok::<_, String>(())
        })
        .await
        {
            Ok(outcome) => outcome,
            Err(error) => Err(rust_i18n::t!(
                "Integration change failed: %{error}",
                error = format!("{error:?}")
            )
            .into_owned()),
        };
        if let Some(later) = weak.upgrade() {
            later.then(move |app, _| finish_portal_apply(app, result));
        }
    });
}

fn finish_portal_apply(app: &mut App, result: Result<(), String>) -> bool {
    let portal = &mut app.settings_dialog.desktop_integration.portal;
    portal.applying = None;
    portal._lock = None;
    let failure = result.err();
    reload_portal(app, failure);
    true
}

fn reload_udiskie(app: &mut App, notice: Option<(String, bool)>) {
    let state = &mut app.settings_dialog.desktop_integration;
    if state.udiskie.busy() {
        return;
    }
    state.udiskie.checking = true;
    state.udiskie.check_generation = state.udiskie.check_generation.saturating_add(1);
    let generation = state.udiskie.check_generation;
    let weak = state.later.downgrade();
    #[cfg(test)]
    if let Some(hook) = state.backend.as_ref().map(|b| b.udiskie_status.clone()) {
        glib::MainContext::default().spawn_local(async move {
            let result = hook();
            if let Some(later) = weak.upgrade() {
                later.then(move |app, _| finish_udiskie_check(app, generation, result, notice));
            }
        });
        return;
    }
    glib::MainContext::default().spawn_local(async move {
        let result = match gio::spawn_blocking(udiskie::status).await {
            Ok(outcome) => outcome,
            Err(error) => Err(rust_i18n::t!(
                "Could not check integration status: %{error}",
                error = format!("{error:?}")
            )
            .into_owned()),
        };
        if let Some(later) = weak.upgrade() {
            later.then(move |app, _| finish_udiskie_check(app, generation, result, notice));
        }
    });
}

fn finish_udiskie_check(
    app: &mut App,
    generation: u64,
    result: Result<UdiskieStatus, String>,
    notice: Option<(String, bool)>,
) -> bool {
    let udiskie = &mut app.settings_dialog.desktop_integration.udiskie;
    if udiskie.check_generation != generation {
        return false;
    }
    udiskie.checking = false;
    udiskie.show_result(result);
    if let Some((text, is_error)) = notice {
        udiskie.set_message(text, is_error);
    }
    true
}

fn spawn_udiskie_apply(app: &App, enable: bool) {
    let state = &app.settings_dialog.desktop_integration;
    let weak = state.later.downgrade();
    #[cfg(test)]
    if let Some(hook) = state.backend.as_ref().map(|b| b.udiskie_apply.clone()) {
        glib::MainContext::default().spawn_local(async move {
            let result = hook(enable);
            if let Some(later) = weak.upgrade() {
                later.then(move |app, _| finish_udiskie_apply(app, result));
            }
        });
        return;
    }
    glib::MainContext::default().spawn_local(async move {
        let result = match gio::spawn_blocking(move || {
            if enable {
                udiskie::install()
            } else {
                udiskie::uninstall()
            }
        })
        .await
        {
            Ok(outcome) => outcome,
            Err(error) => Err(rust_i18n::t!(
                "Integration change failed: %{error}",
                error = format!("{error:?}")
            )
            .into_owned()),
        };
        if let Some(later) = weak.upgrade() {
            later.then(move |app, _| finish_udiskie_apply(app, result));
        }
    });
}

fn finish_udiskie_apply(app: &mut App, result: Result<UdiskieChange, String>) -> bool {
    let udiskie = &mut app.settings_dialog.desktop_integration.udiskie;
    udiskie.applying = None;
    udiskie._lock = None;
    let notice = match result {
        Ok(change) => change.restart_warning().map(|warning| (warning, false)),
        Err(error) => Some((error, true)),
    };
    reload_udiskie(app, notice);
    true
}
