// SPDX-License-Identifier: MIT

use rune::Tx;
use strata_components::dialog::{Focus, MESSAGE_WIDTH, StrataDialog, Tone};
use strata_core::i18n::tr;
use strata_desktop::keys::Map;
use strata_kit::icons::IconName;

use super::{RESET_ALL_KEY, map_segment_key};
use crate::{App, shell, slots::Frame};

#[cfg(test)]
pub(super) const CONFIRM_KEY: &str = "settings-keymap-reset-all-primary";

pub(super) fn ask(app: &mut App) {
    let state = &mut app.settings_dialog.keyboard;
    state.end_capture();
    state.confirm = Some(state.shown);
}

pub(in crate::settings_dialog) fn dismiss(app: &mut App) {
    app.settings_dialog.keyboard.confirm = None;
}

fn confirm(app: &mut App, tx: &mut Tx) {
    if let Some(map) = app.settings_dialog.keyboard.confirm.take() {
        shell::saved(app).change(|s| s.keymap.reset_map(map));
        shell::live_keys(app);
        crate::preview::sync_media_keys(app);
        tx.focus(map_segment_key(map), tx.focus_visible() || tx.by_keys());
    }
}

fn mode_name(map: Map) -> String {
    tr(match map {
        Map::Default => "Default",
        Map::Tenxer => "10xer mode",
    })
}

/// Builds the stacked confirmation dialog on `frame.layer` while it is open.
pub(in crate::settings_dialog) fn build_dialog(app: &App, frame: &mut Frame<'_, App>) {
    let Some(map) = app.settings_dialog.keyboard.confirm else {
        return;
    };
    StrataDialog::new(
        "settings-keymap-reset-all",
        tr("Reset all keybinds?"),
        dismiss,
    )
    .open(true)
    .stacked(true)
    .reduced_motion(frame.cx.is_reduced_motion())
    .icon(IconName::Refresh)
    .tone(Tone::Danger)
    .subtitle(mode_name(map))
    .expose_subtitle(true)
    .message(tr(
        "Restore the shipped keys of every action in the shown mode.",
    ))
    .secondary(tr("Cancel"), dismiss)
    .primary_tx(tr("Reset"), confirm)
    .initial_focus(Focus::Primary)
    .return_focus(RESET_ALL_KEY)
    .close_label(tr("Close dialog"))
    .width(MESSAGE_WIDTH)
    .build(&app.look, frame.layer);
}
