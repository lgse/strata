// SPDX-License-Identifier: MIT

//! Format Drive dialog: async preflight, step 1 configuration, and step 2 confirmation.

use std::{future::Future, pin::Pin};

use rune::{El, LiveRegion, TextEdit, Tx, col, row, text};
use strata_components::controls::form_check::FormCheck;
use strata_components::controls::text_field::text_input;
use strata_components::dialog::{
    Focus, StrataDialog, Tone,
    dropdown::Dropdown,
    form::{self, EntryState},
    keep_words_whole, remaining, trim_insertion, trim_to_fit,
};
use strata_core::i18n::{count, file_size, tr};
use strata_kit::{icons::IconName, look::Look};

use super::{
    ActiveDialog, dismiss,
    facts::{DriveFacts, DriveTarget},
    format_progress,
};
use crate::{
    App,
    drive_ops::{DriveOpError, FilesystemType},
};

pub(crate) struct FormatChoice {
    pub(crate) fs_type: FilesystemType,
    pub(crate) label: String,
    pub(crate) quick: bool,
}

pub(crate) type FormatFuture = Pin<Box<dyn Future<Output = Result<(), DriveOpError>>>>;
pub(crate) type FormatStarter = Box<dyn FnOnce(&mut App, FormatChoice) -> FormatFuture>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum FormatStage {
    Loading,
    Configure,
    Confirm,
}

pub(super) struct FormatState {
    pub(super) generation: u64,
    pub(super) target: DriveTarget,
    pub(super) device_label: String,
    pub(super) stage: FormatStage,
    pub(super) facts: Option<DriveFacts>,
    pub(super) fs_type: FilesystemType,
    pub(super) fs_open: bool,
    pub(super) label: TextEdit,
    pub(super) quick: bool,
    pub(super) starter: Option<FormatStarter>,
    pub(super) return_focus: Option<String>,
}

impl FormatState {
    pub(super) fn new(
        generation: u64,
        target: DriveTarget,
        starter: FormatStarter,
        return_focus: Option<String>,
    ) -> Self {
        let device_label = target
            .block_device
            .as_ref()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| tr("unknown device"));
        Self {
            generation,
            target,
            device_label,
            stage: FormatStage::Loading,
            facts: None,
            fs_type: FilesystemType::Fat32,
            fs_open: false,
            label: TextEdit::new(""),
            quick: true,
            starter: Some(starter),
            return_focus,
        }
    }

    pub(super) fn apply_facts(&mut self, facts: DriveFacts) {
        self.fs_type = FilesystemType::ALL
            .into_iter()
            .find(|fs| facts.filesystem.as_deref() == Some(fs.label()))
            .unwrap_or(FilesystemType::Fat32);
        self.facts = Some(facts);
        self.stage = FormatStage::Configure;
    }

    pub(super) fn dialog_key(&self) -> String {
        format!("drive-format-{}", self.generation)
    }

    pub(super) fn label_input_key(&self) -> String {
        format!("{}-label", self.dialog_key())
    }

    pub(super) fn fs_key(&self) -> String {
        format!("{}-fs", self.dialog_key())
    }

    #[cfg(test)]
    pub(super) fn fs_option_key(&self, fs: FilesystemType) -> String {
        let index = FilesystemType::ALL
            .iter()
            .position(|&f| f == fs)
            .unwrap_or(0);
        format!("{}-option-{index}", self.fs_key())
    }

    pub(super) fn quick_key(&self) -> String {
        format!("{}-quick", self.dialog_key())
    }

    pub(super) fn label_error(&self) -> Option<String> {
        self.fs_type.label_error(&self.label.text)
    }

    pub(super) fn display_name(&self) -> String {
        format!("{} ({})", self.target.name, self.device_label)
    }

    pub(super) fn summary_text(&self) -> String {
        let size = self
            .facts
            .as_ref()
            .and_then(|facts| facts.total_bytes)
            .map(file_size)
            .unwrap_or_else(|| tr("unknown size"));
        let label_value = if self.label.text.is_empty() {
            tr("(none)")
        } else {
            self.label.text.clone()
        };
        let mode = tr(if self.quick {
            "Quick format"
        } else {
            "Full format"
        });
        rust_i18n::t!(
            "Drive: %{value1} (%{value2}, %{value3})\nFilesystem: %{value4}\nLabel: %{value5}\nMode: %{value6}",
            value1 = self.target.name,
            value2 = self.device_label,
            value3 = size,
            value4 = self.fs_type.label(),
            value5 = label_value,
            value6 = mode
        )
        .into_owned()
    }
}

/// GTK's 560 px content and the panel's border.
const WIDTH: f32 = 562.0;
/// The body's width inside the panel's border and side padding.
const BODY_WIDTH: f32 = WIDTH - 2.0 - 2.0 * 20.0;
const CHECK_ROW_GAP: f32 = 12.0;

pub(super) fn build(app: &App, state: &FormatState, open: bool, layer: &mut Vec<El>) {
    let look = &app.look;
    let key = state.dialog_key();
    let mut popups = Vec::new();
    let mut dialog = StrataDialog::new(&key, tr("Format Drive"), dismiss)
        .open(open)
        .subtitle(state.display_name())
        .expose_subtitle(true)
        .icon(IconName::Warning)
        .tone(Tone::Danger)
        .width(WIDTH)
        .close_label(tr("Close dialog"))
        .secondary(tr("Cancel"), dismiss);

    match state.stage {
        FormatStage::Loading => {
            dialog = dialog
                .primary_tx(tr("Continue"), primary_pressed)
                .primary_enabled(false)
                .initial_focus(Focus::Secondary);
        }
        FormatStage::Configure => {
            let error = state.label_error();
            dialog = dialog
                .children(configure_body(look, state, error.as_deref(), &mut popups))
                .primary_tx(tr("Continue"), primary_pressed)
                .primary_enabled(error.is_none())
                .initial_focus(Focus::First);
        }
        FormatStage::Confirm => {
            dialog = dialog
                .children(confirm_body(look, state))
                .primary_tx(tr("Format"), primary_pressed)
                .initial_focus(Focus::Primary);
        }
    }

    if let Some(focus) = &state.return_focus {
        dialog = dialog.return_focus(focus.clone());
    }
    dialog.build(look, layer);
    layer.extend(popups);
}

fn configure_body(
    look: &Look,
    state: &FormatState,
    error: Option<&str>,
    popups: &mut Vec<El>,
) -> Vec<El> {
    let quick = FormCheck::new(state.quick, tr("Quick format"))
        .on_toggle(toggle_quick)
        .build(look)
        .key(state.quick_key());
    let mut children = vec![
        form::field_block(look, tr("Filesystem"), fs_selector(look, state, popups)),
        form::field_block(
            look,
            tr("Filesystem label"),
            label_field(look, state, error),
        ),
        row().gap(CHECK_ROW_GAP).child(quick),
    ];
    if state.target.mount_root.is_some() {
        let note = tr(
            "This volume is currently mounted. It will be unmounted to format it; click it in the sidebar afterwards to mount it again.",
        );
        children.push(
            text(keep_words_whole(&note))
                .label(note)
                .font(form::font(look, 1.0))
                .color(look.kit.c.text_muted)
                .wrap()
                .w_full(),
        );
    }
    children
}

fn confirm_body(look: &Look, state: &FormatState) -> Vec<El> {
    let summary = state.summary_text();
    let warning = tr("This permanently erases ALL DATA on this volume. This cannot be undone.");
    vec![
        text(keep_words_whole(&summary))
            .key(format!("{}-summary", state.dialog_key()))
            .label(summary)
            .font(form::font(look, 1.0))
            .color(look.kit.c.text_base)
            .wrap()
            .w_full(),
        form::error_message(look, warning).key(format!("{}-warning", state.dialog_key())),
    ]
}

fn fs_selector(look: &Look, state: &FormatState, popups: &mut Vec<El>) -> El {
    let current = state
        .facts
        .as_ref()
        .and_then(|facts| facts.filesystem.as_deref());
    let options = FilesystemType::ALL
        .iter()
        .map(|fs| {
            if current == Some(fs.label()) {
                rust_i18n::t!("%{filesystem} (current)", filesystem = fs.label()).into_owned()
            } else {
                fs.label().to_owned()
            }
        })
        .collect();
    let selected = FilesystemType::ALL
        .iter()
        .position(|&fs| fs == state.fs_type)
        .unwrap_or(0);
    Dropdown::new(state.fs_key(), tr("Filesystem"), options, selected)
        .open(state.fs_open)
        .popup_width(BODY_WIDTH)
        .on_toggle(|app: &mut App, _: &mut Tx| {
            if let Some(ActiveDialog::Format(state)) = &mut app.drive_dialogs.dialog {
                state.fs_open = !state.fs_open;
            }
        })
        .on_close(close_filesystems)
        .on_choose(|app: &mut App, index, _: &mut Tx| {
            if let Some(&fs) = FilesystemType::ALL.get(index) {
                choose_filesystem(app, fs);
            }
        })
        .build(look, popups)
}

fn close_filesystems(app: &mut App) {
    if let Some(ActiveDialog::Format(state)) = &mut app.drive_dialogs.dialog {
        state.fs_open = false;
    }
}

/// GTK's `FormTextField`: the entry over its "N chars remaining" count.
fn label_field(look: &Look, state: &FormatState, error: Option<&str>) -> El {
    let field_label = tr("Filesystem label");
    let invalid = error.is_some();
    let ink = look.kit.c.text_base;
    let input_key = state.label_input_key();
    let mut input = text_input(&state.label, form::entry_font(look))
        .single_line()
        .key(input_key.clone())
        .label(field_label)
        .placeholder(tr("Volume label (optional)"), look.kit.c.text_faint)
        .color(ink)
        .caret(look.kit.c.bg_accent, look.kit.c.bg_accent)
        .selection_style(form::entry_selection(look))
        .spellcheck(false)
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .invalid(invalid)
        .on_edit(|app: &mut App| match &mut app.drive_dialogs.dialog {
            Some(ActiveDialog::Format(state)) => &mut state.label,
            _ => unreachable!("format label edit while format dialog is closed"),
        })
        .on_input_change(label_input_changed);
    if let Some(message) = error {
        input = input.description(message.to_owned());
    }
    let entry_state = EntryState {
        focused: state.label.focused,
        invalid,
        disabled: false,
    };
    let frame = row()
        .key(format!("{input_key}-frame"))
        .items_center()
        .min_w(0.0)
        .child(input);
    let left = remaining(
        &state.label.text,
        state.fs_type.max_label_len(),
        state.fs_type.label_measure(),
    );
    let mut field = col()
        .w_full()
        .gap(form::FIELD_GAP)
        .child(form::entry_frame(look, frame, entry_state))
        .child(
            form::field_counter(
                look,
                count("chars_remaining", left),
                tr("Characters remaining"),
            )
            .key(format!("{}-limit", state.dialog_key())),
        );
    if let Some(message) = error {
        field = field.child(
            form::field_error(look, message.to_owned())
                .key(format!("{}-error", state.dialog_key()))
                .live_region(LiveRegion::Polite),
        );
    }
    field
}

fn choose_filesystem(app: &mut App, fs: FilesystemType) {
    if let Some(ActiveDialog::Format(state)) = &mut app.drive_dialogs.dialog
        && state.stage == FormatStage::Configure
    {
        state.fs_type = fs;
        trim_to_fit(&mut state.label, fs.max_label_len(), fs.label_measure());
    }
}

fn label_input_changed(app: &mut App, _: &mut Tx) {
    if let Some(ActiveDialog::Format(state)) = &mut app.drive_dialogs.dialog
        && state.stage == FormatStage::Configure
    {
        let limit = state.fs_type.max_label_len();
        let measure = state.fs_type.label_measure();
        trim_insertion(&mut state.label, limit, measure);
    }
}

fn toggle_quick(app: &mut App) {
    if let Some(ActiveDialog::Format(state)) = &mut app.drive_dialogs.dialog
        && state.stage == FormatStage::Configure
    {
        state.quick = !state.quick;
    }
}

fn primary_pressed(app: &mut App, tx: &mut Tx) {
    let action = match &mut app.drive_dialogs.dialog {
        Some(ActiveDialog::Format(state)) => match state.stage {
            FormatStage::Loading => None,
            FormatStage::Configure => {
                if state.label_error().is_some() {
                    None
                } else {
                    state.stage = FormatStage::Confirm;
                    let primary_key = format!("{}-primary", state.dialog_key());
                    tx.focus(primary_key, true);
                    None
                }
            }
            FormatStage::Confirm => state.starter.take().map(|starter| {
                let choice = FormatChoice {
                    fs_type: state.fs_type,
                    label: state.label.text.clone(),
                    quick: state.quick,
                };
                (state.display_name(), starter, choice)
            }),
        },
        _ => None,
    };
    let Some((display_name, starter, choice)) = action else {
        return;
    };
    dismiss(app);
    let future = starter(app, choice);
    format_progress::start(app, display_name, future, tx);
}
