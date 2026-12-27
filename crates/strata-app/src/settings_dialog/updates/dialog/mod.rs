// SPDX-License-Identifier: MIT

//! Standalone modal update dialog: release details, formatted notes, install progress,
//! dismiss-to-cancel, finalizing lock, package-managed launch, and live channel withdrawal.

#[cfg(test)]
mod tests;
mod view;

use std::sync::mpsc::{Receiver, TryRecvError};

use rune::Tx;
use strata_core::i18n::{decimal, tr};
use strata_desktop::services::{
    InstallCancel, InstallRequest, ReleaseMetadata, UpdateInstall, UpdateMethod,
};

use super::{
    POLL_INTERVAL, available_update,
    install::{
        FINALIZING_STATUS, InstallLock, aur_update_action_label, restart_after_install,
        spawn_install, spawn_managed_update_for,
    },
    messages::offer_still_eligible,
    release_notes,
};
use crate::{App, shell};

pub(in crate::settings_dialog) use view::build;
#[cfg(test)]
pub(super) use view::{
    CANCEL_KEY, CLOSE_KEY, DETAILS_KEY, DIALOG_KEY, GITHUB_LINK_KEY, NOTES_SCROLL_KEY, PRIMARY_KEY,
    PROGRESS_KEY, STATUS_KEY, SUBTITLE_KEY,
};

pub(super) const WITHDRAWN_NOTICE: &str =
    "This build is no longer offered on your update channel — check for updates again.";

/// Whether the dialog was opened for the channel's newest offer or a release picked from a list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::settings_dialog) enum UpdateOffer {
    Available,
    Chosen,
}

/// Inputs for opening the standalone update dialog for a specific release.
pub(in crate::settings_dialog) struct ReleaseOfferSpec {
    pub(in crate::settings_dialog) release: ReleaseMetadata,
    pub(in crate::settings_dialog) install: InstallRequest,
    pub(in crate::settings_dialog) method: UpdateMethod,
    pub(in crate::settings_dialog) offer: UpdateOffer,
    pub(in crate::settings_dialog) opener: Option<String>,
}

pub(super) struct DialogProgress {
    pub(super) fraction: Option<f32>,
    pub(super) status: String,
}

impl DialogProgress {
    fn starting() -> Self {
        Self {
            fraction: Some(0.0),
            status: tr("Starting download…"),
        }
    }

    fn apply_downloading(&mut self, downloaded: u64, total: Option<u64>) {
        if let Some(total) = total.filter(|total| *total > 0) {
            let ratio = (downloaded as f64 / total as f64).clamp(0.0, 1.0);
            #[expect(clippy::cast_possible_truncation, reason = "clamped 0.0..=1.0")]
            {
                self.fraction = Some(ratio as f32);
            }
            self.status = rust_i18n::t!(
                "Downloading… %{value1}%  (%{value2} of %{value3} MB)",
                value1 = format!("{:.0}", ratio * 100.0),
                value2 = decimal(downloaded as f64 / 1_048_576.0, 1),
                value3 = decimal(total as f64 / 1_048_576.0, 1)
            )
            .into_owned();
        } else {
            self.fraction = None;
            self.status = rust_i18n::t!(
                "Downloading… %{value1} MB",
                value1 = decimal(downloaded as f64 / 1_048_576.0, 1)
            )
            .into_owned();
        }
    }
}

pub(super) enum DialogPhase {
    Ready {
        withdrawn: bool,
        install_busy: bool,
        managed_launching: bool,
        managed_error: Option<String>,
    },
    Downloading {
        receiver: Receiver<UpdateInstall>,
        cancel: InstallCancel,
        progress: DialogProgress,
        lock: InstallLock,
    },
    Finalizing {
        receiver: Receiver<UpdateInstall>,
        progress: DialogProgress,
        _lock: InstallLock,
    },
    Installed,
    Failed {
        message: Option<String>,
        fraction: Option<f32>,
    },
}

pub(super) struct ActiveDialog {
    pub(super) generation: u64,
    pub(super) release: Box<ReleaseMetadata>,
    pub(super) install: InstallRequest,
    pub(super) method: UpdateMethod,
    pub(super) offer: UpdateOffer,
    pub(super) opener: Option<String>,
    pub(super) phase: DialogPhase,
}

impl ActiveDialog {
    pub(super) fn is_finalizing(&self) -> bool {
        matches!(self.phase, DialogPhase::Finalizing { .. })
    }

    pub(super) fn is_polling(&self) -> bool {
        matches!(
            self.phase,
            DialogPhase::Downloading { .. } | DialogPhase::Finalizing { .. }
        )
    }
}

struct DrainingInstall {
    receiver: Receiver<UpdateInstall>,
    _lock: InstallLock,
}

impl DrainingInstall {
    /// Returns `true` when the cancelled installer has ended and its lock may drop.
    fn is_done(&self) -> bool {
        loop {
            match self.receiver.try_recv() {
                Ok(
                    UpdateInstall::Cancelled | UpdateInstall::Failed(_) | UpdateInstall::Installed,
                )
                | Err(TryRecvError::Disconnected) => return true,
                Ok(_) => continue,
                Err(TryRecvError::Empty) => return false,
            }
        }
    }
}

#[derive(Default)]
pub(super) struct UpdateDialogState {
    pub(super) active: Option<ActiveDialog>,
    draining: Vec<DrainingInstall>,
    generation: u64,
}

impl UpdateDialogState {
    pub(super) fn is_open(&self) -> bool {
        self.active.is_some()
    }

    pub(super) fn is_polling(&self) -> bool {
        self.active.as_ref().is_some_and(ActiveDialog::is_polling) || !self.draining.is_empty()
    }
}

impl Drop for UpdateDialogState {
    fn drop(&mut self) {
        if let Some(active) = &self.active
            && let DialogPhase::Downloading { cancel, .. } = &active.phase
        {
            let _ = cancel.cancel();
        }
    }
}

pub(in crate::settings_dialog) fn open_available_tx(
    app: &mut App,
    opener: Option<String>,
    tx: &mut Tx,
) {
    let Some(available) = available_update(app) else {
        return;
    };
    open_release_tx(
        app,
        ReleaseOfferSpec {
            release: available.release,
            install: available.install,
            method: available.method,
            offer: UpdateOffer::Available,
            opener,
        },
        tx,
    );
}

pub(in crate::settings_dialog) fn open_release_tx(
    app: &mut App,
    mut spec: ReleaseOfferSpec,
    tx: &mut Tx,
) {
    if app.settings_dialog.updates.dialog.is_open() {
        return;
    }
    release_notes::resolve_note_blocks(&mut spec.release);
    let opener = spec.opener.or_else(|| tx.focused().map(str::to_owned));
    let dialog = &mut app.settings_dialog.updates.dialog;
    dialog.generation = dialog.generation.saturating_add(1);
    dialog.active = Some(ActiveDialog {
        generation: dialog.generation,
        release: Box::new(spec.release),
        install: spec.install,
        method: spec.method,
        offer: spec.offer,
        opener,
        phase: DialogPhase::Ready {
            withdrawn: false,
            install_busy: false,
            managed_launching: false,
            managed_error: None,
        },
    });
}

/// Withdraws an open `Ready` dialog if the live release channel no longer allows its build kind.
pub(super) fn sync_channel_eligibility(app: &mut App) -> bool {
    let channel = shell::live_update_preferences(app).1;
    let Some(active) = app.settings_dialog.updates.dialog.active.as_mut() else {
        return false;
    };
    let DialogPhase::Ready { withdrawn, .. } = &mut active.phase else {
        return false;
    };
    if *withdrawn || offer_still_eligible(channel, active.release.kind) {
        return false;
    }
    *withdrawn = true;
    true
}

pub(super) fn dismiss_tx(app: &mut App, tx: &mut Tx) {
    let state = &mut app.settings_dialog.updates.dialog;
    let Some(active) = state.active.take() else {
        return;
    };
    match active.phase {
        DialogPhase::Finalizing { .. } => {
            state.active = Some(active);
        }
        DialogPhase::Downloading {
            receiver,
            cancel,
            progress,
            lock,
        } => {
            if !cancel.cancel() {
                // Installer committed before Finalizing reached the UI: stay open and lock dismissal.
                let mut progress = progress;
                progress.fraction = Some(1.0);
                progress.status = tr(FINALIZING_STATUS);
                state.active = Some(ActiveDialog {
                    phase: DialogPhase::Finalizing {
                        receiver,
                        progress,
                        _lock: lock,
                    },
                    ..active
                });
                tx.wake_after(POLL_INTERVAL);
                return;
            }
            // Keep InstallLock held until the cancelled installer terminates.
            state.draining.push(DrainingInstall {
                receiver,
                _lock: lock,
            });
            tx.wake_after(POLL_INTERVAL);
        }
        DialogPhase::Ready { .. } | DialogPhase::Installed | DialogPhase::Failed { .. } => {}
    }
}

pub(super) fn on_primary_press(app: &mut App, tx: &mut Tx) {
    let Some((method, generation, withdrawn)) = app
        .settings_dialog
        .updates
        .dialog
        .active
        .as_ref()
        .map(|active| {
            (
                active.method,
                active.generation,
                matches!(
                    active.phase,
                    DialogPhase::Ready {
                        withdrawn: true,
                        ..
                    }
                ),
            )
        })
    else {
        return;
    };

    if withdrawn {
        dismiss_tx(app, tx);
        return;
    }
    if matches!(method, UpdateMethod::Pacman | UpdateMethod::Notify) {
        dismiss_tx(app, tx);
        return;
    }
    if method == UpdateMethod::Aur {
        let label = aur_update_action_label(app.settings_dialog.updates.managed());
        if label == "Close" {
            dismiss_tx(app, tx);
            return;
        }
    }
    if matches!(method, UpdateMethod::Aur | UpdateMethod::Omarchy) {
        launch_managed(app, method, generation);
        return;
    }
    handle_in_place_primary(app, tx);
}

fn launch_managed(app: &mut App, method: UpdateMethod, generation: u64) {
    let Some(active) = app.settings_dialog.updates.dialog.active.as_mut() else {
        return;
    };
    let DialogPhase::Ready {
        managed_launching,
        managed_error,
        ..
    } = &mut active.phase
    else {
        return;
    };
    if *managed_launching {
        return;
    }
    *managed_launching = true;
    *managed_error = None;
    spawn_managed_update_for(app, method, move |app, outcome| {
        finish_managed_launch(app, generation, outcome)
    });
}

fn finish_managed_launch(app: &mut App, generation: u64, outcome: Result<String, String>) -> bool {
    let state = &mut app.settings_dialog.updates.dialog;
    let Some(active) = state.active.as_mut() else {
        return false;
    };
    if active.generation != generation {
        return false;
    }
    match outcome {
        Ok(_) => {
            state.active = None;
            true
        }
        Err(error) => {
            if let DialogPhase::Ready {
                managed_launching,
                managed_error,
                ..
            } = &mut active.phase
            {
                *managed_launching = false;
                *managed_error = Some(error);
            }
            true
        }
    }
}

fn handle_in_place_primary(app: &mut App, tx: &mut Tx) {
    let action = match app
        .settings_dialog
        .updates
        .dialog
        .active
        .as_ref()
        .map(|active| &active.phase)
    {
        Some(DialogPhase::Installed) => InPlaceAction::Restart,
        Some(DialogPhase::Failed { .. }) => InPlaceAction::Close,
        Some(DialogPhase::Ready {
            withdrawn: true, ..
        }) => InPlaceAction::Close,
        Some(DialogPhase::Ready {
            withdrawn: false, ..
        }) => InPlaceAction::Install,
        Some(DialogPhase::Downloading { .. } | DialogPhase::Finalizing { .. }) | None => return,
    };

    match action {
        InPlaceAction::Restart => restart_after_install(app, tx),
        InPlaceAction::Close => dismiss_tx(app, tx),
        InPlaceAction::Install => {
            if sync_channel_eligibility(app) {
                return;
            }
            start_dialog_install(app, tx);
        }
    }
}

enum InPlaceAction {
    Install,
    Restart,
    Close,
}

fn start_dialog_install(app: &mut App, tx: &mut Tx) {
    let Some(lock) = InstallLock::try_acquire() else {
        if let Some(active) = app.settings_dialog.updates.dialog.active.as_mut()
            && let DialogPhase::Ready { install_busy, .. } = &mut active.phase
        {
            *install_busy = true;
        }
        return;
    };
    let Some(request) = app
        .settings_dialog
        .updates
        .dialog
        .active
        .as_ref()
        .map(|active| active.install.clone())
    else {
        return;
    };
    let cancel = InstallCancel::new();
    let receiver = spawn_install(&app.settings_dialog.updates, request, cancel.clone());
    if let Some(active) = app.settings_dialog.updates.dialog.active.as_mut() {
        active.phase = DialogPhase::Downloading {
            receiver,
            cancel,
            progress: DialogProgress::starting(),
            lock,
        };
    }
    tx.wake_after(POLL_INTERVAL);
}

pub(super) fn poll(app: &mut App, tx: &mut Tx) -> bool {
    let mut changed = sync_channel_eligibility(app);
    let (active_changed, installed) = poll_active(&mut app.settings_dialog.updates.dialog);
    changed |= active_changed;
    changed |= poll_draining(&mut app.settings_dialog.updates.dialog);
    if installed {
        restart_after_install(app, tx);
    }
    if app.settings_dialog.updates.dialog.is_polling() {
        tx.wake_after(POLL_INTERVAL);
    }
    changed
}

fn poll_draining(state: &mut UpdateDialogState) -> bool {
    let before = state.draining.len();
    state.draining.retain(|item| !item.is_done());
    state.draining.len() != before
}

fn poll_active(state: &mut UpdateDialogState) -> (bool, bool) {
    let mut changed = false;
    loop {
        let next = match state.active.as_ref().map(|active| &active.phase) {
            Some(DialogPhase::Downloading { receiver, .. })
            | Some(DialogPhase::Finalizing { receiver, .. }) => receiver.try_recv(),
            _ => return (changed, false),
        };
        match next {
            Ok(event) => {
                changed = true;
                let installed = matches!(event, UpdateInstall::Installed);
                if apply_event(state, event) {
                    return (true, installed);
                }
            }
            Err(TryRecvError::Empty) => return (changed, false),
            Err(TryRecvError::Disconnected) => {
                if let Some(active) = state.active.as_mut() {
                    let fraction = current_fraction(&active.phase);
                    active.phase = DialogPhase::Failed {
                        message: None,
                        fraction,
                    };
                }
                return (true, false);
            }
        }
    }
}

fn current_fraction(phase: &DialogPhase) -> Option<f32> {
    match phase {
        DialogPhase::Downloading { progress, .. } | DialogPhase::Finalizing { progress, .. } => {
            progress.fraction
        }
        _ => None,
    }
}

/// Applies one installer event and returns `true` if the dialog left polling phases.
fn apply_event(state: &mut UpdateDialogState, event: UpdateInstall) -> bool {
    let Some(active) = state.active.as_mut() else {
        return true;
    };
    match event {
        UpdateInstall::Downloading { downloaded, total } => {
            if let DialogPhase::Downloading { progress, .. } = &mut active.phase {
                progress.apply_downloading(downloaded, total);
            }
            false
        }
        UpdateInstall::Verifying => {
            if let DialogPhase::Downloading { progress, .. } = &mut active.phase {
                progress.status = tr("Verifying update…");
            }
            false
        }
        UpdateInstall::Installing => {
            if let DialogPhase::Downloading { progress, .. } = &mut active.phase {
                progress.fraction = Some(1.0);
                progress.status = tr("Installing update…");
            }
            false
        }
        UpdateInstall::Finalizing => {
            enter_finalizing(state);
            false
        }
        UpdateInstall::Installed => {
            active.phase = DialogPhase::Installed;
            true
        }
        UpdateInstall::Cancelled => {
            state.active = None;
            true
        }
        UpdateInstall::Failed(message) => {
            let fraction = current_fraction(&active.phase);
            active.phase = DialogPhase::Failed {
                message: Some(message),
                fraction,
            };
            true
        }
    }
}

fn enter_finalizing(state: &mut UpdateDialogState) {
    let Some(active) = state.active.take() else {
        return;
    };
    let next_phase = match active.phase {
        DialogPhase::Downloading {
            receiver,
            mut progress,
            lock,
            ..
        } => {
            progress.fraction = Some(1.0);
            progress.status = tr(FINALIZING_STATUS);
            DialogPhase::Finalizing {
                receiver,
                progress,
                _lock: lock,
            }
        }
        other => other,
    };
    state.active = Some(ActiveDialog {
        phase: next_phase,
        ..active
    });
}
