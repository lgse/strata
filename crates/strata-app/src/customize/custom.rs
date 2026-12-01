// SPDX-License-Identifier: MIT

use rune::Tx;
use strata_components::{
    contract::EntryKind,
    controls::color_picker::{ColorPicker, ColorPickerState, PickerWords, Srgba},
    dialog::{EntryIcon, Focus, StrataDialog},
};
use strata_core::{i18n::tr, model::FolderColorValue};

use super::{Item, body::CUSTOM, choose_color};
use crate::{App, slots::Frame};

const START: Srgba = Srgba::rgb(0x34, 0xd3, 0x99);

const PICKER: &str = "customize-picker";

pub(super) struct Custom {
    open: bool,
    opened: u64,
    picker: ColorPickerState,
}

impl Custom {
    pub(super) fn new() -> Self {
        Self {
            open: false,
            opened: 0,
            picker: ColorPickerState::new(START),
        }
    }

    pub(super) fn is_open(&self) -> bool {
        self.open
    }

    pub(super) fn field_focused(&self) -> bool {
        self.open && self.picker.edit().focused
    }

    pub(super) fn close(&mut self) {
        self.open = false;
    }
}

fn state(app: &App) -> &ColorPickerState {
    &app.customize.custom.picker
}

fn state_mut(app: &mut App) -> &mut ColorPickerState {
    &mut app.customize.custom.picker
}

/// "Custom color…": the dialog opens on `initial`, the item's colour.
pub(super) fn open(app: &mut App, initial: Option<&str>) {
    app.customize.emoji.close();
    let value = initial.and_then(Srgba::parse_hex).unwrap_or(START);
    let custom = &mut app.customize.custom;
    custom.picker.set_value(value);
    custom.opened += 1;
    custom.open = true;
}

fn cancel(app: &mut App) {
    app.customize.custom.open = false;
}

fn apply(app: &mut App) {
    let custom = &mut app.customize.custom;
    if !custom.open {
        return;
    }
    custom.open = false;
    let color = live_color(&custom.picker);
    custom.picker.set_value(color);
    choose_color(app, Some(FolderColorValue::Custom(color.hex_rgb())));
}

fn live_color(picker: &ColorPickerState) -> Srgba {
    Srgba::parse_hex(&picker.edit().text)
        .map(Srgba::opaque)
        .unwrap_or_else(|| picker.value())
}

fn header_icon(item: &Item, picker: &ColorPickerState) -> EntryIcon {
    let (kind, icon) = if item.folder {
        (EntryKind::Folder, crate::entry_icon::FOLDER)
    } else {
        (
            EntryKind::File,
            crate::entry_icon::icon_for_name(&item.name),
        )
    };
    EntryIcon::new(kind, icon).color(live_color(picker).to_color())
}

#[cfg(test)]
pub(super) fn current_header_icon(app: &App) -> Option<EntryIcon> {
    let item = app.customize.item.as_ref()?;
    let custom = &app.customize.custom;
    custom.open.then(|| header_icon(item, &custom.picker))
}

fn picker() -> ColorPicker<App> {
    ColorPicker::new(PICKER, state, state_mut).words(words())
}

/// The picker's own timers, while its dialog is open.
pub(super) fn poll(app: &mut App, tx: &mut Tx) -> bool {
    if !app.customize.custom.open {
        return false;
    }
    app.customize
        .custom
        .picker
        .hold(crate::menus::field_menu_open(app, tx));
    picker().poll(app, tx)
}

pub(super) fn build(app: &App, item: &Item, frame: &mut Frame<'_, App>) {
    let custom = &app.customize.custom;
    if custom.opened == 0 {
        return;
    }
    let (title, subtitle) = if item.folder {
        ("Custom Folder Color", "Choose a color for this folder")
    } else {
        ("Custom File Color", "Choose a color for this file")
    };
    StrataDialog::new(
        format!("customize-custom-{}", custom.opened),
        tr(title),
        cancel,
    )
    .open(custom.open)
    .stacked(true)
    .subtitle(tr(subtitle))
    .entry_icon(header_icon(item, &custom.picker))
    .child(picker().build(app, &app.look))
    .secondary(tr("Cancel"), cancel)
    .primary(tr("Apply"), apply)
    .initial_focus(Focus::First)
    .close_label(tr("Close dialog"))
    .closable(false)
    .return_focus(CUSTOM)
    .build(&app.look, frame.layer);
}

/// The picker's words in the language now.
fn words() -> PickerWords {
    PickerWords {
        plane: tr("Saturation and value").into(),
        hue: tr("Hue").into(),
        alpha: tr("Alpha").into(),
        hex: tr("Hex color").into(),
        plane_value: |saturation, value| {
            rust_i18n::t!(
                "Saturation %{saturation}%, value %{value}%",
                saturation = saturation,
                value = value
            )
            .into_owned()
        },
        ..PickerWords::default()
    }
}
