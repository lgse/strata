// SPDX-License-Identifier: MIT

//! First-run file chooser portal offer and shared desktop-integration setup lock.

use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use rune::{El, Tx, text};
use strata_components::dialog::{Focus, MESSAGE_WIDTH, StrataDialog, Tone, keep_words_whole};
use strata_core::i18n::tr;
use strata_desktop::{build_info, portal_setup};
use strata_kit::icons::IconName;

use crate::{
    App,
    commands::Holds,
    launch, shell,
    slots::{Frame, Later, Part, Place, Scope, Setup},
};

#[cfg(test)]
mod tests;

const OFFER_DELAY_SECS: f64 = 2.0;

static SETUP_RUNNING: AtomicBool = AtomicBool::new(false);
static OFFER_SCHEDULED: AtomicBool = AtomicBool::new(false);

/// Process-wide mutual exclusion for desktop integration changes across windows and dialogs.
pub(crate) struct SetupLock;

impl Drop for SetupLock {
    fn drop(&mut self) {
        SETUP_RUNNING.store(false, Ordering::Release);
    }
}

pub(crate) fn try_acquire_setup_lock() -> Option<SetupLock> {
    SETUP_RUNNING
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .ok()
        .map(|_| SetupLock)
}

pub(crate) fn setup_running() -> bool {
    SETUP_RUNNING.load(Ordering::Acquire)
}

#[cfg(test)]
type OfferCheckHook = std::sync::Arc<dyn Fn() -> Result<bool, String> + Send + Sync>;
#[cfg(test)]
type OfferInstallHook =
    std::sync::Arc<dyn Fn() -> Result<portal_setup::PortalInstallOutcome, String> + Send + Sync>;

enum Phase {
    Idle,
    Armed { due_at: Option<f64> },
    Checking,
    PendingPrompt,
    Prompt { error: Option<String> },
    Installing,
    Succeeded { message: String },
    Done,
}

impl Phase {
    fn dialog_open(&self) -> bool {
        matches!(
            self,
            Self::Prompt { .. } | Self::Installing | Self::Succeeded { .. }
        )
    }

    fn busy(&self) -> bool {
        matches!(self, Self::Installing)
    }
}

pub(crate) struct PortalOffer {
    later: Later<App>,
    phase: Phase,
    #[cfg(test)]
    runtime_override: Option<bool>,
    #[cfg(test)]
    check_hook: Option<OfferCheckHook>,
    #[cfg(test)]
    install_hook: Option<OfferInstallHook>,
}

impl PortalOffer {
    fn new(later: Later<App>) -> Self {
        Self {
            later,
            phase: Phase::Idle,
            #[cfg(test)]
            runtime_override: None,
            #[cfg(test)]
            check_hook: None,
            #[cfg(test)]
            install_hook: None,
        }
    }

    fn runtime_enabled(&self) -> bool {
        #[cfg(test)]
        if let Some(enabled) = self.runtime_override {
            return enabled;
        }
        build_info::runtime_integrations_enabled()
    }
}

/// Normal browser launches may show the one-time file chooser offer; unlock/QA/chooser never do.
pub(crate) fn eligible_initial(initial: &launch::Initial) -> bool {
    matches!(
        initial,
        launch::Initial::Plain(_)
            | launch::Initial::Present
            | launch::Initial::Argument(_)
            | launch::Initial::Reveal(_)
    )
}

/// Arms the first-run portal offer once per process on an eligible browser window.
pub(crate) fn arm(app: &mut App) {
    if !app.portal_offer.runtime_enabled() || app.browser.is_chooser_mode() {
        return;
    }
    if OFFER_SCHEDULED.swap(true, Ordering::AcqRel) {
        return;
    }
    if matches!(app.portal_offer.phase, Phase::Idle) {
        app.portal_offer.phase = Phase::Armed { due_at: None };
    }
}

#[cfg(test)]
pub(crate) fn arm_for_test(app: &mut App) {
    if !app.portal_offer.runtime_enabled() || app.browser.is_chooser_mode() {
        return;
    }
    app.portal_offer.phase = Phase::Armed { due_at: None };
}

fn dismiss(app: &mut App) {
    if !app.portal_offer.phase.busy() {
        app.portal_offer.phase = Phase::Done;
    }
}

fn can_show_prompt(app: &App) -> bool {
    shell::window_active(app) && !shell::modal_open(app)
}

fn accept(app: &mut App) {
    if !matches!(app.portal_offer.phase, Phase::Prompt { .. }) {
        return;
    }
    let Some(lock) = try_acquire_setup_lock() else {
        app.portal_offer.phase = Phase::Prompt {
            error: Some(tr(
                "Another integration change is running. Try again when it finishes.",
            )),
        };
        return;
    };
    app.portal_offer.phase = Phase::Installing;
    spawn_install(app, lock);
}

fn spawn_check(app: &mut App) {
    app.portal_offer.phase = Phase::Checking;
    let weak = app.portal_offer.later.downgrade();
    #[cfg(test)]
    let hook = app.portal_offer.check_hook.clone();
    glib::MainContext::default().spawn_local(async move {
        let result = match gio::spawn_blocking(move || {
            #[cfg(test)]
            if let Some(hook) = hook {
                return hook();
            }
            portal_setup::take_prompt_offer()
        })
        .await
        {
            Ok(outcome) => outcome,
            Err(error) => Err(format!("{error:?}")),
        };
        if let Some(later) = weak.upgrade() {
            later.then(move |app, tx| finish_check(app, result, tx));
        }
    });
}

fn finish_check(app: &mut App, result: Result<bool, String>, tx: &mut Tx) -> bool {
    if !matches!(app.portal_offer.phase, Phase::Checking) {
        return false;
    }
    match result {
        Ok(true) if !app.browser.is_chooser_mode() => {
            if can_show_prompt(app) {
                app.portal_offer.phase = Phase::Prompt { error: None };
                true
            } else {
                app.portal_offer.phase = Phase::PendingPrompt;
                tx.wake_after(Duration::from_secs_f64(OFFER_DELAY_SECS));
                false
            }
        }
        Ok(_) => {
            app.portal_offer.phase = Phase::Done;
            false
        }
        Err(error) => {
            tracing::warn!(%error, "Could not offer file chooser integration");
            app.portal_offer.phase = Phase::Done;
            false
        }
    }
}

fn spawn_install(app: &App, lock: SetupLock) {
    let weak = app.portal_offer.later.downgrade();
    #[cfg(test)]
    let hook = app.portal_offer.install_hook.clone();
    glib::MainContext::default().spawn_local(async move {
        let result = match gio::spawn_blocking(move || {
            let _lock = lock;
            #[cfg(test)]
            if let Some(hook) = hook {
                return hook();
            }
            portal_setup::install_outcome()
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
            later.then(move |app, _| finish_install(app, result));
        }
    });
}

fn finish_install(
    app: &mut App,
    result: Result<portal_setup::PortalInstallOutcome, String>,
) -> bool {
    if !matches!(app.portal_offer.phase, Phase::Installing) {
        return false;
    }
    match result {
        Ok(outcome) => {
            app.portal_offer.phase = Phase::Succeeded {
                message: outcome.localized_message(),
            };
        }
        Err(error) => {
            app.portal_offer.phase = Phase::Prompt { error: Some(error) };
        }
    }
    true
}

fn poll_armed(app: &mut App, due_at: Option<f64>, clock: f64, tx: &mut Tx) -> bool {
    let target = match due_at {
        Some(target) => target,
        None => {
            let target = clock + OFFER_DELAY_SECS;
            app.portal_offer.phase = Phase::Armed {
                due_at: Some(target),
            };
            tx.wake_after(Duration::from_secs_f64(OFFER_DELAY_SECS));
            return false;
        }
    };
    if clock < target {
        tx.wake_after(Duration::from_secs_f64((target - clock).max(0.01)));
        return false;
    }
    if !can_show_prompt(app) {
        let next = clock + OFFER_DELAY_SECS;
        app.portal_offer.phase = Phase::Armed { due_at: Some(next) };
        tx.wake_after(Duration::from_secs_f64(OFFER_DELAY_SECS));
        return false;
    }
    spawn_check(app);
    false
}

fn poll_pending_prompt(app: &mut App, tx: &mut Tx) -> bool {
    if app.browser.is_chooser_mode() {
        app.portal_offer.phase = Phase::Done;
        return false;
    }
    if !can_show_prompt(app) {
        tx.wake_after(Duration::from_secs_f64(OFFER_DELAY_SECS));
        return false;
    }
    app.portal_offer.phase = Phase::Prompt { error: None };
    true
}

fn build(app: &App, frame: &mut Frame<'_, App>) -> Option<El> {
    if !app.portal_offer.phase.dialog_open() {
        return None;
    }
    let look = &app.look;
    let kit = &look.kit;
    let mut dialog = StrataDialog::new(
        "portal-offer",
        tr("Use Strata as your file chooser?"),
        dismiss,
    )
    .open(true)
    .icon(IconName::Folder)
    .tone(Tone::Accent)
    .subtitle(tr(
        "Open and Save dialogs, with your familiar Strata views.",
    ))
    .close_label(tr("Close dialog"))
    .width(MESSAGE_WIDTH);

    if let Some(view) = shell::view_focus(app) {
        dialog = dialog.return_focus(view);
    }

    match &app.portal_offer.phase {
        Phase::Prompt { error } => {
            dialog = dialog
                .message(tr(
                    "Only apps using the desktop FileChooser portal are affected. Requires xdg-desktop-portal. Changing this setting restarts the portal service; close any open file dialogs first. Your default file manager and other portals are unchanged.",
                ))
                .secondary(tr("Not now"), dismiss)
                .primary(tr("Use Strata"), accept)
                .initial_focus(Focus::Primary);
            if let Some(error) = error {
                dialog = dialog.child(
                    text(keep_words_whole(error))
                        .label(error.clone())
                        .font(kit.ty.small)
                        .color(kit.c.danger.fg)
                        .wrap(),
                );
            }
        }
        Phase::Installing => {
            dialog = dialog
                .message(tr("Configuring Strata and restarting the portal service…"))
                .blocking(true)
                .closable(false)
                .loading(Some(tr(
                    "Configuring Strata and restarting the portal service…",
                )))
                .action("dismiss", tr("Not now"), dismiss)
                .action_enabled("dismiss", false)
                .primary(tr("Use Strata"), accept)
                .primary_enabled(false);
        }
        Phase::Succeeded { message } => {
            dialog = dialog
                .message(message.clone())
                .primary(tr("Done"), dismiss)
                .initial_focus(Focus::Primary);
        }
        _ => return None,
    }

    dialog.build(look, frame.layer);
    None
}

impl Part for PortalOffer {
    const SCOPE: Scope = Scope::Window;
    const PLACE: Place<App> = Place::Dialogs(build);

    fn new(setup: &Setup<'_>) -> Self {
        Self::new(setup.later.clone())
    }

    fn keyboard(app: &App) -> Option<Holds> {
        app.portal_offer
            .phase
            .dialog_open()
            .then_some(Holds::Modal { field: false })
    }

    fn poll(app: &mut App, clock: f64, tx: &mut Tx) -> bool {
        match app.portal_offer.phase {
            Phase::Armed { due_at } => poll_armed(app, due_at, clock, tx),
            Phase::PendingPrompt => poll_pending_prompt(app, tx),
            _ => false,
        }
    }
}
