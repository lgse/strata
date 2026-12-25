// SPDX-License-Identifier: MIT

//! In-place update installation, progress tracking, restart, and package-managed launch.

use std::{cell::Cell, ffi::OsStr, process::Child, sync::mpsc::Receiver};

use rune::Tx;
use strata_core::{
    error_text::error_detail,
    i18n::{decimal, tr},
};
use strata_desktop::services::{
    InstallCancel, InstallRequest, ManagedInstall, UpdateInstall, UpdateMethod, install_update,
};

use super::{UpdatePhase, UpdatesState};
use crate::{
    App,
    settings_dialog::install_command,
    terminal::{Emulator, no_terminal_message, omarchy_presentation_command},
};

pub(super) const FINALIZING_STATUS: &str = "Finalizing update…";

thread_local! {
    static INSTALL_RUNNING: Cell<bool> = const { Cell::new(false) };
}

pub(super) struct InstallLock;

impl InstallLock {
    pub(super) fn try_acquire() -> Option<Self> {
        INSTALL_RUNNING.with(|running| (!running.replace(true)).then(|| Self))
    }

    #[cfg(test)]
    pub(super) fn is_locked() -> bool {
        INSTALL_RUNNING.with(Cell::get)
    }
}

impl Drop for InstallLock {
    fn drop(&mut self) {
        INSTALL_RUNNING.with(|running| running.set(false));
    }
}

pub(super) struct InstallProgressState {
    pub(super) fraction: Option<f32>,
    pub(super) status: String,
}

impl InstallProgressState {
    pub(super) fn starting(returns_to_stable: bool) -> Self {
        Self {
            fraction: Some(0.0),
            status: tr(if returns_to_stable {
                "Downloading stable release…"
            } else {
                "Downloading update…"
            }),
        }
    }

    pub(super) fn apply_downloading(&mut self, downloaded: u64, total: Option<u64>) {
        if let Some(total) = total.filter(|total| *total > 0) {
            let ratio = (downloaded as f64 / total as f64).clamp(0.0, 1.0);
            #[expect(clippy::cast_possible_truncation, reason = "clamped 0.0..=1.0")]
            {
                self.fraction = Some(ratio as f32);
            }
            self.status = rust_i18n::t!(
                "Downloading update… %{value1}%",
                value1 = format!("{:.0}", ratio * 100.0)
            )
            .into_owned();
        } else {
            self.fraction = None;
            self.status = rust_i18n::t!(
                "Downloading update… %{value1} MB",
                value1 = decimal(downloaded as f64 / 1_048_576.0, 1)
            )
            .into_owned();
        }
    }
}

pub(super) fn install_failure_message(message: Option<String>) -> String {
    match message {
        Some(message) => rust_i18n::t!(
            "Couldn't install update: %{message}",
            message = error_detail(message)
        )
        .into_owned(),
        None => tr("Couldn't install update"),
    }
}

pub(super) fn spawn_install(
    state: &UpdatesState,
    request: InstallRequest,
    cancel: InstallCancel,
) -> Receiver<UpdateInstall> {
    #[cfg(test)]
    if let Some(hook) = &state.install_hook {
        return hook(request, cancel);
    }
    let _ = state;
    install_update(request, cancel)
}

pub(super) fn aur_update_action_label(managed: Option<&ManagedInstall>) -> &'static str {
    match managed {
        Some(managed) if managed.aur_update_target().is_some() => "Open AUR Update",
        Some(managed) if managed.package().is_some() => "View on AUR",
        _ => "Close",
    }
}

pub(super) fn launch_managed_update(app: &mut App, method: UpdateMethod) {
    let generation = {
        let updates = &mut app.settings_dialog.updates;
        let UpdatePhase::Available {
            managed_launching,
            managed_status,
            ..
        } = &mut updates.phase
        else {
            return;
        };
        if *managed_launching {
            return;
        }
        *managed_launching = true;
        *managed_status = None;
        updates.generation
    };
    spawn_managed_update_for(app, method, move |app, outcome| {
        let text = outcome.unwrap_or_else(|error| error);
        set_managed_status(app, generation, text)
    });
}

pub(super) fn spawn_managed_update_for(
    app: &mut App,
    method: UpdateMethod,
    on_done: impl FnOnce(&mut App, Result<String, String>) -> bool + 'static,
) {
    #[cfg(test)]
    if let Some(hook) = app
        .settings_dialog
        .updates
        .managed_launch_async_hook
        .clone()
    {
        let weak = app.settings_dialog.later.downgrade();
        let complete = Box::new(move |outcome| {
            let Some(later) = weak.upgrade() else {
                return;
            };
            later.then(move |app, _| on_done(app, outcome));
            crate::host::queues::wake_pending();
        });
        hook(method, complete);
        return;
    }

    #[cfg(test)]
    if let Some(hook) = app.settings_dialog.updates.managed_launch_hook.clone() {
        let outcome = hook(method);
        let _ = on_done(app, outcome);
        return;
    }

    match method {
        UpdateMethod::Aur => launch_aur_update(app, on_done),
        UpdateMethod::Omarchy => launch_omarchy_update(app, on_done),
        UpdateMethod::InPlace | UpdateMethod::Pacman | UpdateMethod::Notify => {}
    }
}

fn launch_aur_update(
    app: &mut App,
    on_done: impl FnOnce(&mut App, Result<String, String>) -> bool + 'static,
) {
    let managed = app.settings_dialog.updates.managed().cloned();
    let Some(managed) = managed else {
        let error = rust_i18n::t!(
            "Couldn't open AUR update: %{error}",
            error = tr("missing package metadata")
        )
        .into_owned();
        let _ = on_done(app, Err(error));
        return;
    };
    if let Some((helper, package)) = managed.aur_update_target() {
        let helper = helper.to_owned();
        let package = package.to_owned();
        let weak = app.settings_dialog.later.downgrade();
        let preferred = crate::terminal::preference_snapshot(app);
        install_command::spawn_reaped(
            weak,
            move || {
                let terminal =
                    Emulator::resolve(preferred.as_deref()).ok_or_else(no_terminal_message)?;
                terminal
                    .exec_command(&[helper.as_str(), "-Syu", package.as_str()])
                    .spawn()
                    .map_err(|error| terminal.launch_failure(&error))
            },
            move |app, outcome| {
                let result = match outcome {
                    Ok(()) => Ok(tr("AUR update opened in your terminal.")),
                    Err(error) => Err(rust_i18n::t!(
                        "Couldn't open AUR update: %{error}",
                        error = error
                    )
                    .into_owned()),
                };
                on_done(app, result)
            },
        );
        return;
    }
    let Some(package) = managed.package() else {
        let error = rust_i18n::t!(
            "Couldn't open AUR update: %{error}",
            error = tr("missing AUR package name")
        )
        .into_owned();
        let _ = on_done(app, Err(error));
        return;
    };
    let uri = format!("https://aur.archlinux.org/packages/{package}");
    let result = match super::open_uri(app, &uri) {
        Ok(()) => Ok(tr("AUR package page opened.")),
        Err(error) => {
            Err(rust_i18n::t!("Couldn't open AUR update: %{error}", error = error).into_owned())
        }
    };
    let _ = on_done(app, result);
}

pub(super) fn spawn_omarchy_update_process(
    path_var: Option<&OsStr>,
    terminal_var: Option<&OsStr>,
    preferred: Option<&OsStr>,
) -> Result<Child, String> {
    if let Some(mut command) = omarchy_presentation_command(path_var, "omarchy-update") {
        match command.spawn() {
            Ok(child) => return Ok(child),
            Err(error) => tracing::warn!(
                %error,
                "Omarchy presentation launcher failed to start; falling back to a plain terminal"
            ),
        }
    }
    let terminal = Emulator::resolve_with(path_var, terminal_var, preferred)
        .ok_or_else(no_terminal_message)?;
    terminal
        .exec_command(&["omarchy", "update"])
        .spawn()
        .map_err(|error| terminal.launch_failure(&error))
}

fn launch_omarchy_update(
    app: &mut App,
    on_done: impl FnOnce(&mut App, Result<String, String>) -> bool + 'static,
) {
    let weak = app.settings_dialog.later.downgrade();
    let preferred = crate::terminal::preference_snapshot(app);
    install_command::spawn_reaped(
        weak,
        move || {
            spawn_omarchy_update_process(
                std::env::var_os("PATH").as_deref(),
                std::env::var_os("TERMINAL").as_deref(),
                preferred.as_deref(),
            )
        },
        move |app, outcome| {
            let result = match outcome {
                Ok(()) => Ok(tr("Omarchy Update opened in your terminal.")),
                Err(error) => Err(rust_i18n::t!(
                    "Couldn't open Omarchy Update: %{error}",
                    error = error
                )
                .into_owned()),
            };
            on_done(app, result)
        },
    );
}

fn set_managed_status(app: &mut App, generation: u64, status: String) -> bool {
    let updates = &mut app.settings_dialog.updates;
    if updates.generation != generation {
        return false;
    }
    if let UpdatePhase::Available {
        managed_status,
        managed_launching,
        ..
    } = &mut updates.phase
    {
        *managed_launching = false;
        *managed_status = Some(status);
        return true;
    }
    false
}

pub(super) fn restart_after_install(app: &mut App, tx: &mut Tx) {
    #[cfg(test)]
    if let Some(hook) = app.settings_dialog.updates.restart_hook.clone() {
        crate::shell::restart_application(app, tx, move || {
            hook();
            true
        });
        return;
    }
    crate::settings_dialog::restart_process(app, tx);
}
