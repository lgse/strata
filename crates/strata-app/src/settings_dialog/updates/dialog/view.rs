// SPDX-License-Identifier: MIT

//! `StrataDialog` view builder for the standalone Update Dialog.

use crate::settings_dialog::fonts;
use rune::{El, ScrollSpec, TextStyle, col, el, row, text};
use strata_components::dialog::{Focus, MESSAGE_WIDTH, StrataDialog, Tone, form};
use strata_core::i18n::{join_sentences, tr};
use strata_desktop::{
    build_info::installed_version,
    services::{BuildKind, ManagedInstall, ReleaseMetadata, UpdateMethod},
};
use strata_kit::{icons::IconName, look::Look};

use super::{
    ActiveDialog, DialogPhase, UpdateOffer, WITHDRAWN_NOTICE, dismiss_tx, on_primary_press,
};
use crate::{
    App,
    settings_dialog::updates::{
        available_update,
        install::{aur_update_action_label, install_failure_message},
        release_notes,
    },
    shell,
    sidebar::update_notice,
    slots::Frame,
};

pub(in crate::settings_dialog::updates) const DIALOG_KEY: &str = "update-dialog";
#[cfg(test)]
pub(in crate::settings_dialog::updates) const SUBTITLE_KEY: &str = "update-dialog-subtitle";
#[cfg(test)]
pub(in crate::settings_dialog::updates) const PRIMARY_KEY: &str = "update-dialog-primary";
#[cfg(test)]
pub(in crate::settings_dialog::updates) const CANCEL_KEY: &str = "update-dialog-cancel";
#[cfg(test)]
pub(in crate::settings_dialog::updates) const CLOSE_KEY: &str = "update-dialog-close";
pub(in crate::settings_dialog::updates) const DETAILS_KEY: &str = "update-dialog-details";
pub(in crate::settings_dialog::updates) const NOTES_SCROLL_KEY: &str = "update-dialog-notes";
pub(in crate::settings_dialog::updates) const GITHUB_LINK_KEY: &str = "update-dialog-github";
pub(in crate::settings_dialog::updates) const STATUS_KEY: &str = "update-dialog-status";
pub(in crate::settings_dialog::updates) const PROGRESS_KEY: &str = "update-dialog-progress";

const NOTES_MIN_HEIGHT: f32 = 120.0;
const NOTES_MAX_HEIGHT: f32 = 300.0;
const NOTES_PAD: f32 = 10.0;
const DETAIL_ROW_PAD_Y: f32 = 3.0;
const DETAIL_GAP: f32 = 8.0;
const DETAIL_LABEL_EM: f32 = 0.88;
const PROGRESS_HEIGHT: f32 = 9.0;

pub(in crate::settings_dialog) fn build(app: &App, frame: &mut Frame<'_, App>) {
    let Some(active) = app.settings_dialog.updates.dialog.active.as_ref() else {
        return;
    };
    let look = &app.look;
    let managed = app.settings_dialog.updates.managed();
    let (title, subtitle) = header_copy(&active.release, active.offer);
    let finalizing = active.is_finalizing();
    let (primary_label, primary_enabled) = primary_button_spec(active, managed);

    let stacked = app.settings_dialog.is_open()
        || app.settings_dialog.notice.is_open()
        || crate::trash::empty::dialog_open(app)
        || crate::conflict_dialog::is_open(app);

    let mut dialog = StrataDialog::new(DIALOG_KEY, title, |_| {})
        .on_dismiss_tx(dismiss_tx)
        .open(true)
        .stacked(stacked)
        .blocking(finalizing)
        .closable(!finalizing)
        .reduced_motion(frame.cx.is_reduced_motion())
        .icon(IconName::Downloads)
        .tone(Tone::Accent)
        .subtitle(subtitle)
        .expose_subtitle(true)
        .flex_body(true)
        .children(body_children(look, active, managed))
        .action_tx("cancel", tr("Cancel"), dismiss_tx)
        .action_enabled("cancel", !finalizing)
        .primary_tx(primary_label, on_primary_press)
        .primary_enabled(primary_enabled)
        .initial_focus(Focus::Primary)
        .close_label(tr("Close dialog"))
        .width(MESSAGE_WIDTH);

    if let Some(return_key) = return_focus_target(app, active) {
        dialog = dialog.return_focus(return_key);
    }
    dialog.build(look, frame.layer);
}

fn return_focus_target(app: &App, active: &ActiveDialog) -> Option<String> {
    match active.opener.as_deref() {
        Some(key) if key == update_notice::KEY => {
            if available_update(app).is_some() {
                Some(key.to_owned())
            } else {
                shell::view_focus(app).map(str::to_owned)
            }
        }
        Some(key) => Some(key.to_owned()),
        None => shell::view_focus(app).map(str::to_owned),
    }
}

fn header_copy(release: &ReleaseMetadata, offer: UpdateOffer) -> (String, String) {
    let installed = installed_version();
    match offer {
        UpdateOffer::Available => (
            rust_i18n::t!("Strata v%{value1} is available", value1 = release.version).into_owned(),
            rust_i18n::t!(
                "Installed v%{value1}  →  Available v%{value2}",
                value1 = installed,
                value2 = release.version
            )
            .into_owned(),
        ),
        UpdateOffer::Chosen => (
            rust_i18n::t!("Install Strata v%{value1}", value1 = release.version).into_owned(),
            rust_i18n::t!(
                "Installed v%{value1}  →  Selected v%{value2}",
                value1 = installed,
                value2 = release.version
            )
            .into_owned(),
        ),
    }
}

fn primary_button_spec(active: &ActiveDialog, managed: Option<&ManagedInstall>) -> (String, bool) {
    let ready_label = || {
        tr(match (active.method, active.offer) {
            (UpdateMethod::InPlace, UpdateOffer::Available) => "Download update",
            (UpdateMethod::InPlace, UpdateOffer::Chosen) => "Install release",
            (UpdateMethod::Aur, _) => aur_update_action_label(managed),
            (UpdateMethod::Omarchy, _) => "Open Omarchy Update",
            (UpdateMethod::Pacman | UpdateMethod::Notify, _) => "Close",
        })
    };
    match &active.phase {
        DialogPhase::Ready {
            withdrawn: true, ..
        } => (tr("Close"), true),
        DialogPhase::Ready {
            managed_launching, ..
        } => (ready_label(), !*managed_launching),
        DialogPhase::Downloading { .. } | DialogPhase::Finalizing { .. } => (ready_label(), false),
        DialogPhase::Installed => (tr("Restart now"), true),
        DialogPhase::Failed { .. } => (tr("Close"), true),
    }
}

fn body_children(look: &Look, active: &ActiveDialog, managed: Option<&ManagedInstall>) -> Vec<El> {
    let kit = &look.kit;
    let release = &active.release;
    let mut children = Vec::new();

    if let Some(badge) = release_notes::prerelease_badge(look, release.kind) {
        children.push(row().w_full().child(badge));
    }
    if release.kind != BuildKind::Stable || active.offer == UpdateOffer::Chosen {
        children.push(release_details_card(look, release));
    }

    children.push(
        text(tr("What's new"))
            .font(TextStyle {
                weight: 700.0,
                ..fonts::text(look)
            })
            .color(kit.c.text_base),
    );
    children.push(notes_scroller(look, release));
    children.push(row().w_full().child(release_notes::link_button(
        look,
        GITHUB_LINK_KEY,
        tr("View release on GitHub"),
        release.url.clone(),
    )));

    children.push(status_el(look, active, managed));
    if let Some(progress) = progress_bar(look, active) {
        children.push(progress);
    }
    children
}

fn or_unknown(value: Option<String>) -> String {
    value.unwrap_or_else(|| tr("Unknown"))
}

fn release_detail_rows(release: &ReleaseMetadata) -> [(&'static str, String); 4] {
    [
        ("Channel", release.kind.localized_label()),
        ("Tag", release.tag.clone()),
        ("Commit", or_unknown(release.commit.clone())),
        (
            "Published",
            or_unknown(
                release
                    .published_at
                    .as_deref()
                    .map(release_notes::release_date),
            ),
        ),
    ]
}

fn release_details_card(look: &Look, release: &ReleaseMetadata) -> El {
    let kit = &look.kit;
    let mut rows = Vec::with_capacity(4);
    for (label, value) in release_detail_rows(release) {
        let value_font = TextStyle {
            weight: 700.0,
            ..fonts::text(look)
        };
        rows.push(
            row()
                .w_full()
                .min_w(0.0)
                .py(DETAIL_ROW_PAD_Y)
                .gap(DETAIL_GAP)
                .items_center()
                .child(
                    text(tr(label))
                        .font(form::font(look, DETAIL_LABEL_EM))
                        .color(kit.c.text_muted)
                        .grow(1.0)
                        .min_w(0.0),
                )
                .child(
                    text(value)
                        .font(value_font)
                        .color(kit.c.text_base)
                        .selectable(true)
                        .selection_color(kit.selection())
                        .truncate(),
                ),
        );
    }
    col()
        .key(DETAILS_KEY)
        .w_full()
        .min_w(0.0)
        .px(12.0)
        .py(10.0)
        .gap(2.0)
        .radius(look.round(6.0))
        .fill(kit.alpha(kit.c.bg_base, kit.c.bg_base.a * 0.3))
        .border(1.0, kit.alpha(kit.c.std_border, kit.c.std_border.a * 0.24))
        .border_layout()
        .children(rows)
}

/// GTK's `.update-dialog-notes`: a padded frame around a 120 to 300 px scrolled body.
fn notes_scroller(look: &Look, release: &ReleaseMetadata) -> El {
    let kit = &look.kit;
    let viewport = col()
        .key(NOTES_SCROLL_KEY)
        .w_full()
        .min_w(0.0)
        .shrink()
        .min_h(NOTES_MIN_HEIGHT)
        .max_h(NOTES_MAX_HEIGHT)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(release_notes::release_body(
            look,
            "update-dialog-note",
            release,
        ));
    col()
        .w_full()
        .min_w(0.0)
        .shrink()
        .min_h(0.0)
        .padding(NOTES_PAD)
        .radius(look.round(5.0))
        .fill(kit.alpha(kit.c.bg_base, kit.c.bg_base.a * 0.55))
        .border(1.0, kit.alpha(kit.c.std_border, kit.c.std_border.a * 0.3))
        .border_layout()
        .child(kit.scroll_bar(viewport))
}

fn initial_status_message(
    method: UpdateMethod,
    offer: UpdateOffer,
    managed: Option<&ManagedInstall>,
) -> String {
    match method {
        UpdateMethod::InPlace => tr(match offer {
            UpdateOffer::Available => "Review the release notes before downloading the update.",
            UpdateOffer::Chosen => "Review the release notes before installing this release.",
        }),
        UpdateMethod::Aur | UpdateMethod::Notify => managed
            .map(managed_dialog_status)
            .unwrap_or_else(|| tr("This installation is managed by its package manager.")),
        UpdateMethod::Omarchy => {
            tr("This installation is managed by Omarchy. Run “omarchy update” to install it.")
        }
        UpdateMethod::Pacman => {
            tr("This installation is managed by pacman. Install it through a full system update.")
        }
    }
}

fn managed_dialog_status(managed: &ManagedInstall) -> String {
    join_sentences(&managed.ownership_summary(), &managed.update_instruction())
}

fn installed_status_message(offer: UpdateOffer) -> String {
    tr(match offer {
        UpdateOffer::Available => "Update installed — restart to apply",
        UpdateOffer::Chosen => "Release installed — restart to apply",
    })
}

fn status_el(look: &Look, active: &ActiveDialog, managed: Option<&ManagedInstall>) -> El {
    let kit = &look.kit;
    let (message, danger) = match &active.phase {
        DialogPhase::Ready {
            withdrawn: true, ..
        } => (tr(WITHDRAWN_NOTICE), true),
        DialogPhase::Ready {
            managed_error: Some(error),
            ..
        } => (error.clone(), true),
        DialogPhase::Ready {
            install_busy: true, ..
        } => (
            tr("Another install is already running — try again shortly."),
            true,
        ),
        DialogPhase::Ready { .. } => (
            initial_status_message(active.method, active.offer, managed),
            false,
        ),
        DialogPhase::Downloading { progress, .. } | DialogPhase::Finalizing { progress, .. } => {
            (progress.status.clone(), false)
        }
        DialogPhase::Installed => (installed_status_message(active.offer), false),
        DialogPhase::Failed { message, .. } => (install_failure_message(message.clone()), true),
    };
    let color = if danger {
        kit.c.danger.fg
    } else {
        kit.c.text_muted
    };
    text(message)
        .key(STATUS_KEY)
        .font(fonts::text(look))
        .color(color)
        .wrap()
        .w_full()
        .min_w(0.0)
}

fn progress_bar(look: &Look, active: &ActiveDialog) -> Option<El> {
    let (fraction, description, is_error) = match &active.phase {
        DialogPhase::Ready { .. } => return None,
        DialogPhase::Downloading { progress, .. } | DialogPhase::Finalizing { progress, .. } => {
            (progress.fraction, progress.status.clone(), false)
        }
        DialogPhase::Installed => (Some(1.0), installed_status_message(active.offer), false),
        DialogPhase::Failed { message, fraction } => {
            (*fraction, install_failure_message(message.clone()), true)
        }
    };
    let kit = &look.kit;
    let fill_frac = fraction.unwrap_or(0.25).clamp(0.0, 1.0);
    let fill_color = if is_error {
        kit.c.danger.fg
    } else {
        kit.c.bg_accent
    };
    let fill = el()
        .h_full()
        .w_frac(fill_frac)
        .radius(look.round(4.0))
        .fill(fill_color);
    let track = el()
        .w_full()
        .h(PROGRESS_HEIGHT + 2.0)
        .radius(look.round(5.0))
        .fill(kit.alpha(kit.c.bg_base, kit.c.bg_base.a * 0.72))
        .border(1.0, kit.alpha(kit.c.std_border, kit.c.std_border.a * 0.42))
        .border_layout()
        .clip_soft(0.0)
        .child(fill)
        .a11y_hidden();
    let mut bar = col()
        .key(PROGRESS_KEY)
        .role("progressbar")
        .label(tr("Download update"))
        .description(description)
        .w_full()
        .child(track);
    if let Some(f) = fraction {
        bar = bar.range_value(f64::from(f), 0.0, 1.0);
    }
    Some(bar)
}
