// SPDX-License-Identifier: MIT

use rune::Tx;
use strata_components::{
    contract::EntryKind,
    controls::{
        color_chooser::{ChooserWords, ColorChooser, ColorChooserState},
        color_picker::Srgba,
    },
    dialog::{
        EntryIcon, Focus, ICON_BUTTON_WIDTH, MESSAGE_WIDTH, StrataDialog, WIDTH, icon_button,
    },
};
use strata_core::{i18n::tr, model::FolderColorValue};
use strata_kit::icons::IconName;

use super::{Item, body::CUSTOM, choose_color};
use crate::{App, slots::Frame};

const START: Srgba = Srgba::rgb(0x34, 0xd3, 0x99);

const CHOOSER: &str = "customize-chooser";

pub(super) struct Custom {
    open: bool,
    opened: u64,
    chooser: ColorChooserState,
}

impl Custom {
    pub(super) fn new() -> Self {
        Self {
            open: false,
            opened: 0,
            chooser: ColorChooserState::new(START),
        }
    }

    pub(super) fn is_open(&self) -> bool {
        self.open
    }

    pub(super) fn field_focused(&self) -> bool {
        self.open && self.chooser.editing() && self.chooser.edit().focused
    }

    pub(super) fn close(&mut self) {
        self.open = false;
    }
}

fn state(app: &App) -> &ColorChooserState {
    &app.customize.custom.chooser
}

fn state_mut(app: &mut App) -> &mut ColorChooserState {
    &mut app.customize.custom.chooser
}

/// "Custom color…": the palette opens with `initial`, the item's colour, selected.
pub(super) fn open(app: &mut App, initial: Option<&str>) {
    app.customize.emoji.close();
    let value = initial.and_then(Srgba::parse_hex).unwrap_or(START);
    let custom = &mut app.customize.custom;
    custom.chooser.close_editor();
    custom.chooser.select(value);
    custom.opened += 1;
    custom.open = true;
}

fn cancel(app: &mut App) {
    app.customize.custom.open = false;
}

/// Escape leaves the editor before it closes the dialog, as GTK's did.
fn dismiss(app: &mut App, tx: &mut Tx) {
    let chooser = &mut app.customize.custom.chooser;
    if tx.by_keys() && chooser.editing() {
        chooser.close_editor();
        return;
    }
    cancel(app);
}

fn back(app: &mut App, _: &mut Tx) {
    app.customize.custom.chooser.close_editor();
}

fn apply(app: &mut App) {
    let custom = &mut app.customize.custom;
    if !custom.open {
        return;
    }
    custom.open = false;
    let color = custom.chooser.value();
    custom.chooser.close_editor();
    custom.chooser.select(color);
    choose_color(app, Some(FolderColorValue::Custom(color.hex_rgb())));
}

fn header_icon(item: &Item, chooser: &ColorChooserState) -> EntryIcon {
    let (kind, icon) = if item.folder {
        (EntryKind::Folder, crate::entry_icon::FOLDER)
    } else {
        (
            EntryKind::File,
            crate::entry_icon::icon_for_name(&item.name),
        )
    };
    EntryIcon::new(kind, icon).color(chooser.value().to_color())
}

fn chooser() -> ColorChooser<App> {
    ColorChooser::new(CHOOSER, state, state_mut).words(words())
}

pub(super) fn build(app: &App, item: &Item, frame: &mut Frame<'_, App>) {
    let custom = &app.customize.custom;
    if custom.opened == 0 {
        return;
    }
    let editing = custom.chooser.editing();
    let (title, subtitle) = match (item.folder, editing) {
        (true, false) => ("Custom Folder Color", "Choose a color for this folder"),
        (true, true) => ("Custom Folder Color", "Customize folder color"),
        (false, false) => ("Custom File Color", "Choose a color for this file"),
        (false, true) => ("Custom File Color", "Customize file color"),
    };
    let mut dialog = StrataDialog::new(
        format!("customize-custom-{}", custom.opened),
        tr(title),
        cancel,
    )
    .on_dismiss_tx(dismiss)
    .open(custom.open)
    .subtitle(tr(subtitle))
    .entry_icon(header_icon(item, &custom.chooser))
    .child(chooser().build(app, &app.look))
    .secondary(tr("Cancel"), cancel)
    .primary(tr("Apply"), apply)
    .initial_focus(Focus::First)
    .close_label(tr("Close dialog"))
    .closable(false)
    .return_focus(CUSTOM)
    .width(if editing { WIDTH } else { MESSAGE_WIDTH });
    if editing {
        let back = icon_button(&app.look, IconName::Back, tr("Back to palette"), back)
            .key(format!("{CHOOSER}-back"));
        dialog = dialog.footer_start(back, ICON_BUTTON_WIDTH);
    }
    dialog.build(&app.look, frame.layer);
}

/// The chooser's words in the language now.
fn words() -> ChooserWords {
    ChooserWords {
        custom: tr("Custom").into(),
        add: tr("Custom color…").into(),
        plane: tr("Saturation and value").into(),
        hue: tr("Hue").into(),
        hex: tr("Hex color").into(),
        plane_value: |saturation, value| {
            rust_i18n::t!(
                "Saturation %{saturation}%, value %{value}%",
                saturation = saturation,
                value = value
            )
            .into_owned()
        },
        ..ChooserWords::default()
    }
}
