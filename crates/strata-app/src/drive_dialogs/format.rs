// SPDX-License-Identifier: MIT

//! Format Drive dialog: async preflight, step 1 configuration, and step 2 confirmation.

use std::{future::Future, pin::Pin};

use rune::{El, LiveRegion, TextEdit, Tx, col, row, text, text_input};
use rune_kit::{Button, ButtonVariant, ControlSize};
use strata_components::controls::form_check::FormCheck;
use strata_components::dialog::{
    Focus, MESSAGE_WIDTH, StrataDialog, Tone, keep_words_whole, trim_insertion,
};
use strata_core::i18n::{file_size, tr};
use strata_kit::{icons::IconName, look::Look};

use super::{
    ActiveDialog, dismiss,
    facts::{DriveFacts, DriveTarget},
    format_progress,
};
use crate::{
    App, buttons,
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

    pub(super) fn fs_button_key(&self, fs: FilesystemType) -> String {
        format!("{}-fs-{}", self.dialog_key(), fs.slug())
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

pub(super) fn build(app: &App, state: &FormatState, open: bool, layer: &mut Vec<El>) {
    let look = &app.look;
    let key = state.dialog_key();
    let mut dialog = StrataDialog::new(&key, tr("Format Drive"), dismiss)
        .open(open)
        .subtitle(state.display_name())
        .expose_subtitle(true)
        .icon(IconName::Warning)
        .tone(Tone::Danger)
        .width(MESSAGE_WIDTH)
        .close_label(tr("Close dialog"))
        .secondary(tr("Cancel"), dismiss);

    match state.stage {
        FormatStage::Loading => {
            dialog = dialog
                .loading(Some(tr("Loading…")))
                .primary_tx(tr("Continue"), primary_pressed)
                .primary_enabled(false)
                .initial_focus(Focus::Secondary);
        }
        FormatStage::Configure => {
            let error = state.label_error();
            dialog = dialog
                .children(configure_body(look, state, error.as_deref()))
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
}

fn configure_body(look: &Look, state: &FormatState, error: Option<&str>) -> Vec<El> {
    let mut children = vec![
        labeled_group(look, &tr("Filesystem"), fs_selector(look, state)),
        label_section(look, state, error),
        FormCheck::new(state.quick, tr("Quick format"))
            .on_toggle(toggle_quick)
            .build(look)
            .key(state.quick_key()),
    ];
    if state.target.mount_root.is_some() {
        let note = tr(
            "This volume is currently mounted. It will be unmounted to format it; click it in the sidebar afterwards to mount it again.",
        );
        children.push(
            text(keep_words_whole(&note))
                .label(note)
                .font(look.kit.ty.small)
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
            .font(look.kit.ty.ui)
            .color(look.kit.c.text_base)
            .wrap()
            .w_full(),
        text(keep_words_whole(&warning))
            .key(format!("{}-warning", state.dialog_key()))
            .label(warning)
            .font(look.kit.ty.ui_medium)
            .color(look.kit.c.danger.fg)
            .wrap()
            .w_full(),
    ]
}

fn labeled_group(look: &Look, label: &str, control: El) -> El {
    col()
        .w_full()
        .gap(look.space.xs)
        .child(
            text(label.to_owned())
                .font(look.kit.ty.ui_medium)
                .color(look.kit.c.text_base),
        )
        .child(control)
}

fn fs_selector(look: &Look, state: &FormatState) -> El {
    let current = state
        .facts
        .as_ref()
        .and_then(|facts| facts.filesystem.as_deref());
    let kit = &look.kit;
    let keys: Vec<String> = FilesystemType::ALL
        .iter()
        .map(|&fs| state.fs_button_key(fs))
        .collect();
    let fs_buttons = FilesystemType::ALL.map(|fs| {
        let active = state.fs_type == fs;
        let label = if current == Some(fs.label()) {
            rust_i18n::t!("%{filesystem} (current)", filesystem = fs.label()).into_owned()
        } else {
            fs.label().to_owned()
        };
        let variant = if active {
            ButtonVariant::Neutral
        } else {
            ButtonVariant::Ghost
        };
        Button::new(label)
            .variant(variant)
            .control_size(ControlSize::Small)
            .on_press(move |app: &mut App| choose_filesystem(app, fs))
            .build(kit)
            .key(state.fs_button_key(fs))
            .grow(1.0)
            .checked(active)
    });
    let bar = row()
        .key(format!("{}-fs", state.dialog_key()))
        .w_full()
        .gap(look.space.xxs)
        .px(look.space.xxs)
        .py(look.space.xxs)
        .radius(kit.radius.md)
        .fill(kit.c.layer_01)
        .children(fs_buttons);
    buttons::horizontal_arrows::<App>(bar, keys)
}

fn label_section(look: &Look, state: &FormatState, error: Option<&str>) -> El {
    let kit = &look.kit;
    let field_label = tr("Filesystem label");
    let invalid = error.is_some();
    let max_len = state.fs_type.max_label_len();
    let used = state.fs_type.label_measure().of(&state.label.text);
    let counter_text = format!("{used}/{max_len}");
    let counter_color = if used > max_len {
        kit.c.danger.fg
    } else {
        kit.c.text_muted
    };
    let header = row()
        .w_full()
        .gap(look.space.sm)
        .center_y()
        .child(
            text(field_label.clone())
                .font(kit.ty.ui_medium)
                .color(kit.c.text_base)
                .grow(1.0),
        )
        .child(
            text(counter_text.clone())
                .key(format!("{}-limit", state.dialog_key()))
                .label(counter_text)
                .font(kit.ty.small)
                .color(counter_color),
        );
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
    let input_key = state.label_input_key();
    let mut input = text_input(&state.label, kit.ty.ui)
        .single_line()
        .key(input_key.clone())
        .label(field_label)
        .placeholder(tr("Volume label (optional)"), placeholder_ink)
        .color(ink)
        .caret(ink, kit.selection())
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
    } else if state.label.focused {
        inner.outline(1.0, -1.0, kit.c.border_focus)
    } else {
        kit.elevate(inner, kit.elevation.input())
    };
    let mut group = col()
        .w_full()
        .gap(look.space.xs)
        .child(header)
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

fn choose_filesystem(app: &mut App, fs: FilesystemType) {
    if let Some(ActiveDialog::Format(state)) = &mut app.drive_dialogs.dialog
        && state.stage == FormatStage::Configure
    {
        state.fs_type = fs;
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
