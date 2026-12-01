// SPDX-License-Identifier: MIT

//! Drive Properties dialog: metadata grid, capacity bar, and safe footer actions.

use gio::prelude::FileExt;
use rune::{El, Tx, col, el, row, text};
use strata_components::dialog::{Focus, StrataDialog, Tone, keep_words_whole};
use strata_core::i18n::{file_size, tr};
use strata_kit::{icons::IconName, look::Look, typography};

use super::{
    ActiveDialog, dismiss,
    facts::{DriveFacts, DriveTarget, PropertiesRelease},
    open_format_for_target, open_set_label_for_target,
};
use crate::{App, device_labels, shell};

const LABEL_WIDTH: f32 = 128.0;
const BAR_HEIGHT: f32 = 8.0;
const BAR_RADIUS: f32 = 5.0;

pub(super) struct PropertiesState {
    pub(super) generation: u64,
    pub(super) target: DriveTarget,
    pub(super) release: Option<PropertiesRelease>,
    pub(super) facts: Option<DriveFacts>,
    pub(super) return_focus: Option<String>,
}

impl PropertiesState {
    pub(super) fn dialog_key(&self) -> String {
        format!("drive-properties-{}", self.generation)
    }
}

pub(super) fn build(app: &App, state: &PropertiesState, open: bool, layer: &mut Vec<El>) {
    let look = &app.look;
    let key = state.dialog_key();
    let prefs = shell::preferences(app);
    let subtitle =
        device_labels::display_name(prefs, state.target.label_id.as_deref(), &state.target.name);
    let can_label = state.target.label_id.is_some();
    let editable = state.target.eligible_format;
    let has_release = state.release.is_some();

    // Only Set label may take initial focus so Enter never releases or formats a drive.
    let initial_focus = if can_label {
        Focus::Action("set-label".into())
    } else {
        Focus::Close
    };

    let mut dialog = StrataDialog::new(&key, tr("Properties"), dismiss)
        .open(open)
        .subtitle(subtitle)
        .expose_subtitle(true)
        .icon(IconName::Info)
        .tone(Tone::Accent)
        .default_button(false)
        .initial_focus(initial_focus)
        .close_label(tr("Close dialog"))
        .child(details_grid(look, &key, state, prefs));

    if can_label {
        dialog = dialog.action_tx("set-label", tr("Set label"), set_label_clicked);
    }
    if editable || has_release {
        let release_label = state
            .release
            .as_ref()
            .map_or("Eject", |release| release.label);
        dialog = dialog
            .action_tx("release", tr(release_label), release_clicked)
            .action_enabled("release", has_release);
    }
    if editable {
        dialog = dialog.danger_action_tx("format", tr("Format"), format_clicked);
    }
    if let Some(focus) = &state.return_focus {
        dialog = dialog.return_focus(focus.clone());
    }
    dialog.build(look, layer);
}

fn set_label_clicked(app: &mut App, tx: &mut Tx) {
    let target = match &app.drive_dialogs.dialog {
        Some(ActiveDialog::Properties(state)) => state.target.clone(),
        _ => return,
    };
    open_set_label_for_target(app, target, tx);
}

fn release_clicked(app: &mut App, tx: &mut Tx) {
    let release = match &app.drive_dialogs.dialog {
        Some(ActiveDialog::Properties(state)) => state.release.clone(),
        _ => return,
    };
    dismiss(app);
    if let Some(release) = release {
        (release.run)(app, tx);
    }
}

fn format_clicked(app: &mut App, tx: &mut Tx) {
    let target = match &app.drive_dialogs.dialog {
        Some(ActiveDialog::Properties(state)) => state.target.clone(),
        _ => return,
    };
    open_format_for_target(app, target, tx);
}

fn details_grid(
    look: &Look,
    key: &str,
    state: &PropertiesState,
    prefs: &strata_desktop::settings::Preferences,
) -> El {
    let mut list = col()
        .key(format!("{key}-details"))
        .w_full()
        .gap(look.space.xs)
        .child(detail_row(look, &tr("System name"), &state.target.name));

    if let Some(id) = &state.target.label_id {
        let value = device_labels::device_label(prefs, id).unwrap_or_else(|| tr("Not set"));
        list = list.child(detail_row(look, &tr("Strata label"), &value));
    }

    let device = state
        .target
        .block_device
        .as_ref()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|| "—".to_owned());
    list = list.child(detail_row(look, &tr("Device"), &device));

    match &state.facts {
        Some(facts) => append_facts(list, look, key, facts),
        None => append_pending_facts(list, look, state.target.mount_root.as_ref()),
    }
}

fn append_pending_facts(mut list: El, look: &Look, mount_root: Option<&gio::File>) -> El {
    list = list.child(detail_row(look, &tr("Filesystem"), "—"));
    match mount_root {
        Some(root) => {
            list = list
                .child(detail_row(
                    look,
                    &tr("Mount point"),
                    &mount_point_text(root.path().as_deref()),
                ))
                .child(detail_row(look, &tr("Status"), &tr("Mounted")));
        }
        None => {
            list = list.child(detail_row(look, &tr("Status"), "—"));
        }
    }
    list.child(detail_row(look, &tr("Capacity"), "—"))
        .child(detail_row(look, &tr("Used"), "—"))
}

fn append_facts(mut list: El, look: &Look, key: &str, facts: &DriveFacts) -> El {
    let filesystem = facts.filesystem.clone().unwrap_or_else(|| tr("Unknown"));
    list = list.child(detail_row(look, &tr("Filesystem"), &filesystem));

    if !facts.mounted {
        list = list.child(detail_row(look, &tr("Status"), &tr("Not mounted")));
        if let Some(total) = facts.total_bytes {
            list = list.child(detail_row(look, &tr("Capacity"), &file_size(total)));
        }
        return list.child(detail_row(
            look,
            &tr("Used"),
            &tr("Unavailable (not mounted)"),
        ));
    }

    list = list
        .child(detail_row(
            look,
            &tr("Mount point"),
            &mount_point_text(facts.mount_point.as_deref()),
        ))
        .child(detail_row(look, &tr("Status"), &tr("Mounted")));

    let total = facts
        .usage
        .map(|(total, _)| total)
        .filter(|total| *total > 0)
        .or(facts.total_bytes);

    match (total, facts.usage) {
        (Some(total), Some((_, available))) => {
            let used = total.saturating_sub(available);
            list.child(detail_row(look, &tr("Capacity"), &file_size(total)))
                .child(detail_row(look, &tr("Used"), &file_size(used)))
                .child(detail_row(look, &tr("Free"), &file_size(available)))
                .child(capacity_summary(look, key, total, available))
        }
        (Some(total), None) => list
            .child(detail_row(look, &tr("Capacity"), &file_size(total)))
            .child(detail_row(look, &tr("Used"), &tr("Unavailable"))),
        (None, _) => list.child(detail_row(look, &tr("Capacity"), &tr("Unavailable"))),
    }
}

fn mount_point_text(path: Option<&std::path::Path>) -> String {
    path.map(|path| path.display().to_string())
        .unwrap_or_else(|| "—".to_owned())
}

fn detail_row(look: &Look, heading: &str, value: &str) -> El {
    let kit = &look.kit;
    let heading_offset =
        ((typography::line_of(kit.ty.ui) - typography::line_of(look.ty.heading)) * 0.5).max(0.0);
    row()
        .w_full()
        .gap(look.space.md)
        .items_start()
        .child(
            text(keep_words_whole(heading))
                .label(heading.to_owned())
                .font(look.ty.heading)
                .color(kit.c.text_muted)
                .w(LABEL_WIDTH)
                .mt(heading_offset),
        )
        .child(
            text(keep_words_whole(value))
                .label(value.to_owned())
                .font(kit.ty.ui)
                .color(kit.c.text_base)
                .selectable(true)
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        )
}

fn capacity_summary(look: &Look, key: &str, total: u64, available: u64) -> El {
    let kit = &look.kit;
    let used = total.saturating_sub(available);
    let fraction = (used as f64 / total.max(1) as f64).clamp(0.0, 1.0) as f32;
    let amount = format!("{} / {}", file_size(used), file_size(total));
    let header = row()
        .w_full()
        .gap(look.space.sm)
        .center_y()
        .child(
            text(tr("Used"))
                .font(kit.ty.small)
                .color(kit.c.text_muted)
                .grow(1.0),
        )
        .child(
            text(amount.clone())
                .label(amount.clone())
                .font(kit.ty.small)
                .color(kit.c.text_base),
        );
    let bar = row()
        .key(format!("{key}-capacity-bar"))
        .role("progressbar")
        .label(tr("Used"))
        .a11y_value(amount)
        .range_value(f64::from(fraction), 0.0, 1.0)
        .w_full()
        .h(BAR_HEIGHT)
        .radius(look.round(BAR_RADIUS))
        .fill(kit.alpha(kit.c.bg_base, 0.72))
        .border(1.0, kit.alpha(kit.c.std_border, 0.42))
        .clip_soft(0.0)
        .child(
            el().h_full()
                .w_frac(fraction)
                .radius(look.round(BAR_RADIUS - 1.0))
                .fill(kit.c.border_active),
        );
    col()
        .key(format!("{key}-capacity"))
        .w_full()
        .pt(look.space.sm)
        .gap(look.space.xs)
        .child(header)
        .child(bar)
}
