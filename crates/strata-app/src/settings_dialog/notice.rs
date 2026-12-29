// SPDX-License-Identifier: MIT

use rune::Tx;
use strata_components::dialog::{Focus, MESSAGE_WIDTH, StrataDialog, Tone};
use strata_core::i18n::tr;
use strata_kit::icons::IconName;

use crate::{App, settings::PendingSaveNotice, shell, slots::Frame};

#[derive(Default)]
pub(super) struct NoticeState {
    shown: Option<PendingSaveNotice>,
    open: bool,
    opener: Option<String>,
}

impl NoticeState {
    pub(super) fn is_open(&self) -> bool {
        self.open
    }
}

pub(crate) fn deliver(
    app: &mut App,
    pending: PendingSaveNotice,
    complete: impl FnOnce(bool) -> bool,
    tx: &mut Tx,
) -> bool {
    let can_show =
        !app.browser.is_chooser_mode() && shell::window_active(app) && shell::window_on_screen(app);
    if !complete(can_show) {
        return false;
    }
    let notice = &mut app.settings_dialog.notice;
    if !notice.open {
        notice.opener = tx.focused().map(str::to_owned);
    }
    notice.shown = Some(pending);
    notice.open = true;
    true
}

pub(super) fn dismiss(app: &mut App) {
    let notice = &mut app.settings_dialog.notice;
    notice.open = false;
    notice.opener = None;
}

pub(super) fn build_dialog(app: &App, frame: &mut Frame<'_, App>) {
    let state = &app.settings_dialog.notice;
    if !state.open {
        return;
    }
    let Some(notice) = state.shown.as_ref() else {
        return;
    };
    let stacked = app.settings_dialog.is_open()
        || crate::trash::empty::dialog_open(app)
        || crate::conflict_dialog::is_open(app);
    let mut dialog = StrataDialog::new("settings-save-notice", notice.title.clone(), dismiss)
        .open(true)
        .stacked(stacked)
        .reduced_motion(frame.cx.is_reduced_motion())
        .icon(IconName::Close)
        .icon_tone(Tone::Danger)
        .subtitle(notice.summary.clone())
        .expose_subtitle(true)
        .message(notice.message.clone())
        .primary(tr("Close"), dismiss)
        .initial_focus(Focus::Primary)
        .close_label(tr("Close dialog"))
        .width(MESSAGE_WIDTH);
    let return_key = if app.settings_dialog.is_open() {
        state.opener.clone()
    } else {
        state
            .opener
            .clone()
            .or_else(|| shell::view_focus(app).map(str::to_owned))
    };
    if let Some(key) = return_key {
        dialog = dialog.return_focus(key);
    }
    dialog.build(&app.look, frame.layer);
}
