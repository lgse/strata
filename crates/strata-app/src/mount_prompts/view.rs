// SPDX-License-Identifier: MIT

use rune::El;
use strata_components::{
    dialog::{Focus, MESSAGE_WIDTH, StrataDialog, Tone},
    mount_prompts::{MountLabels, MountPrompts},
};
use strata_core::i18n::tr;
use strata_kit::icons::IconName;

use super::{
    ForgetPasswordDialog, ReleaseProgressOverlay, UnlockProgressOverlay, answer_prompt,
    cancel_forget_password, confirm_forget_password, dismiss_or_hide_release_overlay,
    hide_unlock_progress,
};
use crate::{App, slots::Frame};

/// `.action-dialog.compact`'s 440 px inside its 1 px border.
const COMPACT_WIDTH: f32 = 442.0;

pub(super) fn build(app: &App, frame: &mut Frame<'_, App>) -> Option<El> {
    let state = &app.mount_prompts;
    if let Some(overlay) = state.unlock_progress.as_ref() {
        build_unlock_progress(app, overlay, frame.layer);
    }
    if let Some(overlay) = state.release_overlay.as_ref() {
        build_release_overlay(app, overlay, frame.layer);
    }
    if let Some(dialog) = state.forget_password.as_ref() {
        build_forget_password(app, dialog, frame.layer);
    }
    let stacked = state.unlock_progress.is_some()
        || state.release_overlay.is_some()
        || state.forget_password.is_some()
        || app.connect_server.is_open();
    MountPrompts::new(
        "mount",
        |app: &App| &app.mount_prompts.prompt,
        |app: &mut App| &mut app.mount_prompts.prompt,
        answer_prompt,
    )
    .labels(translated_labels())
    .stacked(stacked)
    .on_end_process(|_app: &mut App, pid: u32| {
        let _ = end_process(pid);
    })
    .build(&app.look, app, frame.layer);
    None
}

#[expect(
    unsafe_code,
    reason = "sending SIGTERM to a blocking process calls libc::kill directly"
)]
pub(super) fn end_process(pid: u32) -> Result<(), std::io::Error> {
    let Ok(target) = libc::pid_t::try_from(pid) else {
        tracing::warn!(pid, "refusing to terminate process with invalid pid");
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "invalid process id",
        ));
    };
    if target <= 0 || pid == std::process::id() {
        tracing::warn!(pid, "refusing to terminate unsafe or self pid");
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "refusing to signal target pid",
        ));
    }
    // SAFETY: `target` is verified strictly positive (`> 0`) and not our own PID; `libc::kill`
    // takes no pointers and sends `SIGTERM` only to that specific process.
    let rc = unsafe { libc::kill(target, libc::SIGTERM) };
    if rc == 0 {
        return Ok(());
    }
    let error = std::io::Error::last_os_error();
    if error.raw_os_error() == Some(libc::ESRCH) {
        return Ok(());
    }
    tracing::warn!(pid, %error, "failed to terminate blocking process");
    Err(error)
}

fn translated_labels() -> MountLabels {
    MountLabels {
        sign_in_title: tr("Authentication required"),
        passphrase_title: tr("Passphrase required"),
        sign_in_subtitle: tr("Authenticate to access this volume or location"),
        connect: tr("Connect"),
        cancel: tr("Cancel"),
        username: tr("Username"),
        domain: tr("Domain"),
        password: tr("Password"),
        passphrase: tr("Passphrase"),
        connect_as: tr("Connect as"),
        registered: tr("Registered user"),
        anonymous: tr("Anonymous"),
        storage: tr("Password storage"),
        never: tr("Don't remember"),
        session: tr("Until logout"),
        forever: tr("Forever"),
        show_password: tr("Show password"),
        hide_password: tr("Hide password"),
        show_passphrase: tr("Show passphrase"),
        hide_passphrase: tr("Hide passphrase"),
        host_key_title: tr("Verify server identity"),
        host_key_subtitle: tr(
            "Only continue after verifying the SSH host key through a trusted source.",
        ),
        host_key_warning: tr(
            "If the server did not provide a fingerprint, verify it outside Strata before continuing.",
        ),
        certificate_title: tr("Verify server certificate"),
        certificate_subtitle: tr(
            "The server’s certificate couldn’t be verified. Someone may be impersonating it.",
        ),
        certificate_warning: tr(
            "Only continue if the server administrator confirmed this certificate. Strata never accepts it for you.",
        ),
        plaintext_title: tr("Connect without encryption?"),
        plaintext_subtitle: tr("This connection sends your password and files unencrypted."),
        plaintext_warning: tr(
            "Anyone on the network could read or change them. Use ftps:// or davs:// instead if the server supports it.",
        ),
        processes: tr("Programs using the volume"),
        pid: tr("PID"),
        end_process: tr("End process"),
        close: tr("Close dialog"),
    }
}

fn build_forget_password(app: &App, dialog: &ForgetPasswordDialog, layer: &mut Vec<El>) {
    StrataDialog::new(
        "forget-saved-password",
        tr("Forget saved password?"),
        cancel_forget_password,
    )
    .open(true)
    .subtitle(dialog.volume_name.clone())
    .icon(IconName::Key)
    .tone(Tone::Danger)
    .width(MESSAGE_WIDTH)
    .blocking(true)
    .message(tr(
        "This volume’s password is saved. Locking will forget it, and you’ll need to enter it again to unlock.",
    ))
    .secondary(tr("Cancel"), cancel_forget_password)
    .primary(tr("Forget and lock"), confirm_forget_password)
    .initial_focus(Focus::Primary)
    .close_label(tr("Close dialog"))
    .build(&app.look, layer);
}

fn build_unlock_progress(app: &App, overlay: &UnlockProgressOverlay, layer: &mut Vec<El>) {
    let title = tr("Unlocking volume");
    StrataDialog::new("unlock-progress", title.clone(), hide_unlock_progress)
        .open(true)
        .subtitle(overlay.volume_name.clone())
        .icon(IconName::Lock)
        .width(COMPACT_WIDTH)
        .blocking(true)
        .loading(Some(title))
        .message(tr(
            "You can hide this and keep working. Unlocking will continue in the background.",
        ))
        .primary(tr("Hide"), hide_unlock_progress)
        .initial_focus(Focus::Primary)
        .close_label(tr("Close dialog"))
        .build(&app.look, layer);
}

fn build_release_overlay(app: &App, overlay: &ReleaseProgressOverlay, layer: &mut Vec<El>) {
    let primary_label = if overlay.safe_to_remove {
        tr("Close")
    } else {
        tr("Hide")
    };
    let loading = (!overlay.safe_to_remove).then(|| overlay.title.clone());
    StrataDialog::new(
        "device-release",
        overlay.title.clone(),
        dismiss_or_hide_release_overlay,
    )
    .open(true)
    .subtitle(overlay.subtitle.clone())
    .icon(overlay.icon)
    .width(COMPACT_WIDTH)
    .blocking(!overlay.safe_to_remove)
    .loading(loading)
    .message(overlay.body.clone())
    .primary(primary_label, dismiss_or_hide_release_overlay)
    .initial_focus(Focus::Primary)
    .close_label(tr("Close dialog"))
    .build(&app.look, layer);
}
