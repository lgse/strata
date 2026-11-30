// SPDX-License-Identifier: MIT

//! Set label… dialog: edit or clear a Strata-only display label stored in preferences.

use rune::{El, LiveRegion, TextEdit, col, row, text, text_input};
use strata_components::dialog::{Focus, StrataDialog, Tone, keep_words_whole};
use strata_core::i18n::tr;
use strata_kit::{icons::IconName, look::Look};

use super::{ActiveDialog, dismiss};
use crate::{App, device_labels, shell};

pub(super) struct LabelState {
    pub(super) generation: u64,
    pub(super) label_id: String,
    pub(super) system_name: String,
    pub(super) edit: TextEdit,
    pub(super) return_focus: Option<String>,
}

impl LabelState {
    pub(super) fn new(
        generation: u64,
        label_id: String,
        system_name: String,
        current_label: String,
        return_focus: Option<String>,
    ) -> Self {
        let mut edit = TextEdit::new(&current_label);
        edit.set_selection(0, current_label.len());
        Self {
            generation,
            label_id,
            system_name,
            edit,
            return_focus,
        }
    }

    pub(super) fn dialog_key(&self) -> String {
        format!("drive-label-{}", self.generation)
    }

    pub(super) fn input_key(&self) -> String {
        format!("{}-input", self.dialog_key())
    }

    fn validation(&self, app: &App) -> (Option<String>, bool) {
        let error = device_labels::validation_error(&self.edit.text);
        let saved = device_labels::device_label(shell::preferences(app), &self.label_id)
            .unwrap_or_default();
        let can_save = error.is_none() && self.edit.text.trim() != saved.trim();
        (error, can_save)
    }
}

pub(super) fn build(app: &App, state: &LabelState, open: bool, layer: &mut Vec<El>) {
    let look = &app.look;
    let key = state.dialog_key();
    let (error, can_save) = state.validation(app);

    let mut dialog = StrataDialog::new(&key, tr("Set label"), dismiss)
        .open(open)
        .subtitle(state.system_name.clone())
        .expose_subtitle(true)
        .icon(IconName::Rename)
        .tone(Tone::Accent)
        .initial_focus(Focus::First)
        .close_label(tr("Close dialog"))
        .secondary(tr("Cancel"), dismiss)
        .primary(tr("Save label"), submit)
        .primary_enabled(can_save)
        .child(label_section(look, state, error.as_deref()))
        .child(hint_text(look));

    if let Some(focus) = &state.return_focus {
        dialog = dialog.return_focus(focus.clone());
    }
    dialog.build(look, layer);
}

fn submit(app: &mut App) {
    let (id, text) = match &app.drive_dialogs.dialog {
        Some(ActiveDialog::Label(state)) => {
            let (error, can_save) = state.validation(app);
            if error.is_some() || !can_save {
                return;
            }
            (state.label_id.clone(), state.edit.text.clone())
        }
        _ => return,
    };
    dismiss(app);
    device_labels::set_device_label(app, &id, &text);
}

fn label_section(look: &Look, state: &LabelState, error: Option<&str>) -> El {
    let kit = &look.kit;
    let field_label = tr("Label shown in Strata");
    let invalid = error.is_some();
    let ink = if invalid && kit.invalid_text {
        kit.c.danger.fg
    } else {
        kit.c.text_base
    };
    let placeholder_ink = if invalid {
        kit.c.danger.fg
    } else {
        kit.c.text_faint
    };
    let input_key = state.input_key();
    let mut input = text_input(&state.edit, kit.ty.ui)
        .single_line()
        .key(input_key.clone())
        .label(field_label.clone())
        .placeholder(state.system_name.clone(), placeholder_ink)
        .color(ink)
        .caret(ink, kit.selection())
        .spellcheck(false)
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .invalid(invalid)
        .on_edit(|app: &mut App| match &mut app.drive_dialogs.dialog {
            Some(ActiveDialog::Label(state)) => &mut state.edit,
            _ => unreachable!("label input edit while label dialog is closed"),
        });
    if let Some(message) = error {
        input = input.description(message.to_owned());
    }
    let inner = row()
        .key(format!("{input_key}-frame"))
        .w_full()
        .h(look.frame.control)
        .px(look.space.sm)
        .gap(look.space.xs)
        .items_center()
        .min_w(0.0)
        .child(input)
        .role("textbox")
        .radius(kit.radius.md)
        .fill(kit.c.bg_base)
        .token_motion(kit.motion.control);
    let framed = if invalid {
        inner.outline(1.0, -1.0, kit.c.danger.fg)
    } else if state.edit.focused {
        inner.outline(1.0, -1.0, kit.c.border_focus)
    } else {
        kit.elevate(inner, kit.elevation.input())
    };
    let mut group = col()
        .w_full()
        .gap(look.space.xs)
        .child(
            text(field_label)
                .font(kit.ty.ui_medium)
                .color(kit.c.text_base),
        )
        .child(framed);
    if let Some(message) = error {
        group = group.child(
            text(keep_words_whole(message))
                .key(format!("{}-error", state.dialog_key()))
                .label(message.to_owned())
                .font(kit.ty.small)
                .color(kit.c.danger.fg)
                .wrap()
                .live_region(LiveRegion::Polite),
        );
    }
    group
}

fn hint_text(look: &Look) -> El {
    let hint = tr("Strata-only display label; filesystem unchanged. Leave blank to reset.");
    text(keep_words_whole(&hint))
        .label(hint)
        .font(look.kit.ty.small)
        .color(look.kit.c.text_muted)
        .wrap()
        .w_full()
}
