// SPDX-License-Identifier: MIT

//! Drive Properties dialog: metadata grid, capacity bar, and safe footer actions.

use gio::prelude::FileExt;
use rune::{El, Tx, col, el, row, text};
use strata_components::dialog::{Focus, StrataDialog, Tone, form};
use strata_core::i18n::{file_size, tr};
use strata_kit::{icons::IconName, look::Look};

use super::{
    ActiveDialog, dismiss,
    facts::{DriveFacts, DriveTarget, PropertiesRelease},
    open_format_for_target, open_set_label_for_target,
};
use crate::{App, device_labels, shell};

/// `.drive-properties-content`'s 382 px minimum and the panel's border.
const WIDTH: f32 = 384.0;
const COLUMN_GAP: f32 = 12.0;
const ROW_GAP: f32 = 8.0;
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
        .width(WIDTH)
        .tool_actions(true)
        .fill_actions(true)
        .child(details_grid(look, &key, state, prefs));

    if can_label {
        dialog = dialog
            .action_tx("set-label", tr("Set label"), set_label_clicked)
            .action_icon("set-label", IconName::Rename);
    }
    if editable || has_release {
        let release_label = state
            .release
            .as_ref()
            .map_or("Eject", |release| release.label);
        dialog = dialog
            .action_tx("release", tr(release_label), release_clicked)
            .action_icon("release", IconName::Eject)
            .action_enabled("release", has_release);
    }
    if editable {
        dialog = dialog
            .danger_action_tx("format", tr("Format"), format_clicked)
            .action_icon("format", IconName::Shredder);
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

type Rows = Vec<(String, String)>;

fn details_grid(
    look: &Look,
    key: &str,
    state: &PropertiesState,
    prefs: &strata_desktop::settings::Preferences,
) -> El {
    let mut rows: Rows = vec![(tr("System name"), state.target.name.clone())];
    if let Some(id) = &state.target.label_id {
        let value = device_labels::device_label(prefs, id).unwrap_or_else(|| tr("Not set"));
        rows.push((tr("Strata label"), value));
    }
    let device = state
        .target
        .block_device
        .as_ref()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|| "—".to_owned());
    rows.push((tr("Device"), device));

    let summary = match &state.facts {
        Some(facts) => push_facts(&mut rows, facts),
        None => {
            push_pending_facts(&mut rows, state.target.mount_root.as_ref());
            None
        }
    };
    let label_w = rows
        .iter()
        .map(|(heading, _)| rune::text::measure(heading, &[], form::font(look, 0.82), None).0)
        .fold(0.0, f32::max)
        .ceil();
    let mut grid = col()
        .key(format!("{key}-details"))
        .w_full()
        .gap(ROW_GAP)
        .children(rows.iter().map(|(h, v)| detail_row(look, label_w, h, v)));
    if let Some((total, available)) = summary {
        grid = grid.child(capacity_summary(look, key, total, available));
    }
    grid
}

fn push_pending_facts(rows: &mut Rows, mount_root: Option<&gio::File>) {
    rows.push((tr("Filesystem"), "—".to_owned()));
    match mount_root {
        Some(root) => {
            rows.push((tr("Mount point"), mount_point_text(root.path().as_deref())));
            rows.push((tr("Status"), tr("Mounted")));
        }
        None => rows.push((tr("Status"), "—".to_owned())),
    }
    rows.push((tr("Capacity"), "—".to_owned()));
    rows.push((tr("Used"), "—".to_owned()));
}

/// Adds the probed facts, returning the total and free bytes when the capacity bar shows.
fn push_facts(rows: &mut Rows, facts: &DriveFacts) -> Option<(u64, u64)> {
    let filesystem = facts.filesystem.clone().unwrap_or_else(|| tr("Unknown"));
    rows.push((tr("Filesystem"), filesystem));
    if !facts.mounted {
        rows.push((tr("Status"), tr("Not mounted")));
        if let Some(total) = facts.total_bytes {
            rows.push((tr("Capacity"), file_size(total)));
        }
        rows.push((tr("Used"), tr("Unavailable (not mounted)")));
        return None;
    }
    rows.push((
        tr("Mount point"),
        mount_point_text(facts.mount_point.as_deref()),
    ));
    rows.push((tr("Status"), tr("Mounted")));
    let total = facts
        .usage
        .map(|(total, _)| total)
        .filter(|total| *total > 0)
        .or(facts.total_bytes);
    match (total, facts.usage) {
        (Some(total), Some((_, available))) => {
            rows.push((tr("Capacity"), file_size(total)));
            rows.push((tr("Used"), file_size(total.saturating_sub(available))));
            rows.push((tr("Free"), file_size(available)));
            return Some((total, available));
        }
        (Some(total), None) => {
            rows.push((tr("Capacity"), file_size(total)));
            rows.push((tr("Used"), tr("Unavailable")));
        }
        (None, _) => rows.push((tr("Capacity"), tr("Unavailable"))),
    }
    None
}

fn mount_point_text(path: Option<&std::path::Path>) -> String {
    path.map(|path| path.display().to_string())
        .unwrap_or_else(|| "—".to_owned())
}

/// A `form_label` heading and its selectable value, one line each as GTK's grid set them.
fn detail_row(look: &Look, label_w: f32, heading: &str, value: &str) -> El {
    row()
        .w_full()
        .gap(COLUMN_GAP)
        .items_center()
        .child(form::field_label(look, heading.to_owned()).w(label_w))
        .child(
            text(value.to_owned())
                .label(value.to_owned())
                .font(form::font(look, 1.0))
                .color(look.kit.c.text_base)
                .selectable(true)
                .truncate()
                .grow(1.0)
                .min_w(0.0),
        )
}

fn capacity_summary(look: &Look, key: &str, total: u64, available: u64) -> El {
    capacity_meter(look, key, total, available).pt(look.space.sm)
}

pub(crate) fn capacity_meter(look: &Look, key: &str, total: u64, available: u64) -> El {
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
        .gap(look.space.xs)
        .child(header)
        .child(bar)
}
