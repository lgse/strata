// SPDX-License-Identifier: MIT

//! Set label… dialog: edit or clear a Strata-only display label stored in preferences.

use rune::{El, LiveRegion, TextEdit, Tx, col, row, text};
use strata_components::controls::text_field::text_input;
use strata_components::dialog::{
    Focus, Measure, StrataDialog, Tone,
    form::{self, EntryState},
    keep_words_whole, remaining, trim_insertion,
};
use strata_core::i18n::{count, tr};
use strata_kit::{icons::IconName, look::Look};

use super::{ActiveDialog, dismiss};
use crate::{App, device_labels, shell};

#[derive(Clone)]
pub(super) enum Target {
    Device { id: String, name: String },
    Pin(strata_core::model::Location),
}

impl Target {
    pub(super) fn saved(&self, app: &App) -> String {
        let settings = shell::preferences(app);
        match self {
            Self::Device { id, .. } => device_labels::device_label(settings, id),
            Self::Pin(location) => crate::sidebar::pin_alias(settings, location).map(str::to_owned),
        }
        .unwrap_or_default()
    }
}

pub(super) struct LabelState {
    pub(super) generation: u64,
    target: Target,
    pub(super) system_name: String,
    pub(super) edit: TextEdit,
    pub(super) return_focus: Option<String>,
}

impl LabelState {
    pub(super) fn new(
        generation: u64,
        target: Target,
        current_label: String,
        return_focus: Option<String>,
    ) -> Self {
        let system_name = match &target {
            Target::Device { name, .. } => name.clone(),
            Target::Pin(location) => location.display_path(),
        };
        let mut edit = TextEdit::new(&current_label);
        edit.set_selection(0, current_label.len());
        Self {
            generation,
            target,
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
        let saved = self.target.saved(app);
        let can_save = error.is_none() && self.edit.text.trim() != saved.trim();
        (error, can_save)
    }
}

pub(super) fn build(app: &App, state: &LabelState, open: bool, layer: &mut Vec<El>) {
    let look = &app.look;
    let key = state.dialog_key();
    let (error, can_save) = state.validation(app);

    let title = match state.target {
        Target::Device { .. } => tr("Set label"),
        Target::Pin(_) => tr("Rename pin"),
    };
    let mut dialog = StrataDialog::new(&key, title, dismiss)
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
    let (target, text) = match &app.drive_dialogs.dialog {
        Some(ActiveDialog::Label(state)) => {
            let (error, can_save) = state.validation(app);
            if error.is_some() || !can_save {
                return;
            }
            (state.target.clone(), state.edit.text.clone())
        }
        _ => return,
    };
    dismiss(app);
    match target {
        Target::Device { id, .. } => {
            device_labels::set_device_label(app, &id, &text);
        }
        Target::Pin(location) => crate::sidebar::set_pin_alias(app, &location, &text),
    }
}

/// GTK's `FormTextField` limit on a label.
const LABEL_LIMIT: usize = 255;

fn label_section(look: &Look, state: &LabelState, error: Option<&str>) -> El {
    let field_label = tr("Label shown in Strata");
    let invalid = error.is_some();
    let ink = look.kit.c.text_base;
    let input_key = state.input_key();
    let mut input = text_input(&state.edit, form::entry_font(look))
        .single_line()
        .key(input_key.clone())
        .label(field_label.clone())
        .placeholder(state.system_name.clone(), look.kit.c.text_faint)
        .color(ink)
        .caret(look.kit.c.bg_accent, look.kit.c.bg_accent)
        .selection_style(form::entry_selection(look))
        .spellcheck(false)
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .invalid(invalid)
        .on_edit(|app: &mut App| match &mut app.drive_dialogs.dialog {
            Some(ActiveDialog::Label(state)) => &mut state.edit,
            _ => unreachable!("label input edit while label dialog is closed"),
        })
        .on_input_change(|app: &mut App, _: &mut Tx| {
            if let Some(ActiveDialog::Label(state)) = &mut app.drive_dialogs.dialog {
                trim_insertion(&mut state.edit, LABEL_LIMIT, Measure::Chars);
            }
        });
    if let Some(message) = error {
        input = input.description(message.to_owned());
    }
    let entry_state = EntryState {
        focused: state.edit.focused,
        invalid,
        disabled: false,
    };
    let frame = row()
        .key(format!("{input_key}-frame"))
        .items_center()
        .min_w(0.0)
        .child(input);
    let left = remaining(&state.edit.text, LABEL_LIMIT, Measure::Chars);
    let mut field = col()
        .w_full()
        .gap(form::FIELD_GAP)
        .child(form::entry_frame(look, frame, entry_state))
        .child(form::field_counter(
            look,
            count("chars_remaining", left),
            tr("Characters remaining"),
        ));
    if let Some(message) = error {
        field = field.child(
            form::field_error(look, message.to_owned())
                .key(format!("{}-error", state.dialog_key()))
                .live_region(LiveRegion::Polite),
        );
    }
    form::field_block(look, field_label, field)
}

fn hint_text(look: &Look) -> El {
    let hint = tr("Strata-only display label; filesystem unchanged. Leave blank to reset.");
    text(keep_words_whole(&hint))
        .label(hint)
        .font(form::font(look, 1.0))
        .color(look.kit.c.text_muted)
        .wrap()
        .w_full()
}
