// SPDX-License-Identifier: MIT

use std::cell::RefCell;

use rune::{Color, Cursor, El, KeyEvent, LiveRegion, Tx, col, icon, row, text};
use rune_kit::{Button, ButtonVariant, TextInput};
use strata_components::controls::color_picker::{PickerWords, Swatch, SwatchRow};
use strata_core::i18n::tr;
use strata_desktop::keys::bindings::{ENTER, ESCAPE};
use strata_kit::{icons::IconName, look::Look, theme::Theme};

use super::{
    ColorField, EditorMode, ask_delete, confirm_delete, dismiss, dismiss_delete, open_create,
    open_edit, picker, save,
};
use crate::{
    App, buttons, commands,
    settings_dialog::{
        controls::{PageCtx, card_surface, panel_border},
        message::{MessageButton, MessageSpec, inline_message},
    },
};

pub(in crate::settings_dialog) const ADD_THEME_KEY: &str = "settings-theme-add";
pub(in crate::settings_dialog) const NAME_KEY: &str = "settings-theme-editor-name";
pub(in crate::settings_dialog) const CANCEL_KEY: &str = "settings-theme-editor-cancel";
pub(in crate::settings_dialog) const SAVE_KEY: &str = "settings-theme-editor-save";
pub(in crate::settings_dialog) const DELETE_CONFIRM_KEY: &str = "settings-theme-delete-confirm";

const EDITOR_PANEL_KEY: &str = "settings-theme-editor";
const ERROR_KEY: &str = "settings-theme-editor-error";

pub(in crate::settings_dialog) fn build_footer_and_editor(
    ctx: PageCtx<'_>,
    disabled: bool,
    menu_layer: &mut Vec<El>,
) -> Vec<El> {
    let mut blocks = vec![library_footer(ctx, disabled)];
    if ctx.app.settings_dialog.theme_editor.is_open() {
        blocks.push(editor_panel(ctx, disabled, menu_layer));
    }
    blocks
}

fn library_footer(ctx: PageCtx<'_>, disabled: bool) -> El {
    let look = &ctx.app.look;
    let kit = &look.kit;
    let location = text(tr("Custom themes live in ~/.config/strata/themes"))
        .font(kit.ty.small)
        .color(kit.c.text_muted)
        .wrap();
    let add_btn = Button::new(tr("Add theme"))
        .variant(ButtonVariant::Neutral)
        .disabled(disabled)
        .on_press_tx(open_create)
        .build(kit);
    let add = buttons::on_return(ADD_THEME_KEY, add_btn);
    if ctx.layout.compact_content {
        col()
            .w_full()
            .min_w(0.0)
            .px(4.0)
            .gap(look.space.sm)
            .child(location)
            .child(row().w_full().justify_end().child(add))
    } else {
        row()
            .w_full()
            .min_w(0.0)
            .px(4.0)
            .gap(look.space.md)
            .items_center()
            .child(location.grow(1.0).min_w(0.0))
            .child(add)
    }
}

fn editor_panel(ctx: PageCtx<'_>, disabled: bool, menu_layer: &mut Vec<El>) -> El {
    let app = ctx.app;
    let look = &app.look;
    let state = &app.settings_dialog.theme_editor;
    let heading = match &state.mode {
        EditorMode::Create => tr("Add a theme"),
        EditorMode::Edit { .. } => tr("Edit theme"),
    };
    let mut panel = col()
        .key(EDITOR_PANEL_KEY)
        .w_full()
        .min_w(0.0)
        .padding(18.0)
        .gap(12.0)
        .radius(look.round(10.0))
        .fill(card_surface(look))
        .border(1.0, panel_border(look))
        .child(
            text(heading)
                .font(look.kit.ty.ui_medium)
                .color(look.kit.c.text_base),
        )
        .child(name_input(app, disabled))
        .child(color_fields_grid(ctx, disabled, menu_layer));
    if let Some(error) = &state.error {
        panel = panel.child(
            text(error.clone())
                .key(ERROR_KEY)
                .role("alert")
                .live_region(LiveRegion::Assertive)
                .font(look.kit.ty.small)
                .color(look.kit.c.danger.fg)
                .wrap(),
        );
    }
    panel.child(editor_actions(app, disabled))
}

fn name_input(app: &App, disabled: bool) -> El {
    let state = &app.settings_dialog.theme_editor;
    let mut input = TextInput::new(&state.name)
        .label(tr("Theme name"))
        .placeholder(tr("Theme name"))
        .width(None)
        .disabled(disabled || state.saving)
        .invalid(state.error.is_some())
        .on_edit(|app: &mut App| &mut app.settings_dialog.theme_editor.name)
        .on_change(|app: &mut App, _| {
            app.settings_dialog.theme_editor.error = None;
        })
        .on_key(handle_name_key);
    if let Some(error) = &state.error {
        input = input.description(error.clone());
    }
    input.build(&app.look.kit).key(NAME_KEY).w_full().min_w(0.0)
}

fn handle_name_key(app: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let press = commands::read_pressed(ev, tx);
    if press.is(ENTER) {
        save(app, tx);
        return true;
    }
    if press.is(ESCAPE) {
        dismiss(app, tx);
        return true;
    }
    false
}

fn color_fields_grid(ctx: PageCtx<'_>, disabled: bool, menu_layer: &mut Vec<El>) -> El {
    let swatches = palette_swatches(ctx.app);
    let columns = if ctx.layout.compact_content { 1 } else { 2 };
    let mut grid = col().w_full().min_w(0.0).gap(10.0);
    for chunk in ColorField::ALL.chunks(columns) {
        let mut line = row().w_full().min_w(0.0).gap(16.0).items_center();
        for &field in chunk {
            line = line.child(color_field_cell(
                ctx.app,
                (field, disabled),
                &swatches,
                menu_layer,
            ));
        }
        grid = grid.child(line);
    }
    grid
}

fn color_field_cell(
    app: &App,
    (field, disabled): (ColorField, bool),
    swatches: &[SwatchRow],
    menu_layer: &mut Vec<El>,
) -> El {
    let look = &app.look;
    let saving = app.settings_dialog.theme_editor.saving;
    let button = picker(field)
        .swatches(swatches.to_vec())
        .disabled(disabled || saving)
        .button(app, look, menu_layer);
    let label = text(tr(field.label_key()))
        .font(look.kit.ty.ui)
        .color(look.kit.c.text_base)
        .truncate()
        .a11y_hidden();
    row()
        .key(format!("{}-cell", field.element_key()))
        .grow(1.0)
        .min_w(0.0)
        .gap(look.space.sm)
        .items_center()
        .child(button)
        .child(label)
}

fn palette_swatches(app: &App) -> Vec<SwatchRow> {
    let state = &app.settings_dialog.theme_editor;
    let base_fields = [
        ColorField::Background,
        ColorField::Surface,
        ColorField::Text,
        ColorField::Accent,
        ColorField::Danger,
        ColorField::Muted,
        ColorField::Highlight,
        ColorField::Border,
        ColorField::DimText,
    ];
    let theme_dots: Vec<Swatch> = base_fields
        .into_iter()
        .map(|field| Swatch::new(state.picker(field).value()).label(tr(field.label_key())))
        .collect();
    let mut rows = vec![SwatchRow::new(tr("Current theme"), theme_dots)];
    if !state.recent.is_empty() {
        let recent_dots = state.recent.iter().map(|&c| Swatch::new(c)).collect();
        rows.push(SwatchRow::new(tr("Recent"), recent_dots));
    }
    rows
}

fn editor_actions(app: &App, disabled: bool) -> El {
    let look = &app.look;
    let kit = &look.kit;
    let state = &app.settings_dialog.theme_editor;
    let save_label = match &state.mode {
        EditorMode::Create => tr("Add theme"),
        EditorMode::Edit { .. } => tr("Save changes"),
    };
    let cancel_btn = Button::new(tr("Cancel"))
        .variant(ButtonVariant::Neutral)
        .disabled(disabled)
        .on_press_tx(dismiss)
        .build(kit);
    let save_btn = Button::new(save_label)
        .variant(ButtonVariant::Submit)
        .disabled(disabled || state.saving)
        .on_press_tx(save)
        .build(kit);
    row()
        .w_full()
        .justify_end()
        .gap(look.space.sm)
        .child(buttons::on_return(CANCEL_KEY, cancel_btn))
        .child(buttons::on_return(SAVE_KEY, save_btn))
}

/// Edit and Delete icon buttons rendered alongside custom theme cards in the catalog.
pub(in crate::settings_dialog) fn custom_card_actions(
    look: &Look,
    theme: &Theme,
    disabled: bool,
) -> El {
    let edit_id = theme.id.clone();
    let delete_id = theme.id.clone();
    let delete_name = theme.name.clone();
    let edit = card_icon_button(
        look,
        CardButtonSpec {
            key: format!("settings-theme-edit-{}", theme.id),
            label: tr("Edit"),
            glyph: IconName::Rename,
            danger: false,
            disabled,
        },
        move |app, tx| open_edit(app, &edit_id, tx),
    );
    let delete = card_icon_button(
        look,
        CardButtonSpec {
            key: format!("settings-theme-delete-{}", theme.id),
            label: tr("Delete"),
            glyph: IconName::Trash,
            danger: true,
            disabled,
        },
        move |app, tx| ask_delete(app, delete_id.clone(), delete_name.clone(), tx),
    );
    row().gap(6.0).items_center().child(edit).child(delete)
}

struct CardButtonSpec {
    key: String,
    label: String,
    glyph: IconName,
    danger: bool,
    disabled: bool,
}

fn card_icon_button(
    look: &Look,
    spec: CardButtonSpec,
    on_press: impl Fn(&mut App, &mut Tx) + 'static,
) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let (border, ink, hover, press, ring) = if spec.danger {
        (
            kit.alpha(c.danger.fg, 0.40),
            c.danger.icon,
            kit.alpha(c.danger.fg, 0.14),
            kit.alpha(c.danger.fg, 0.22),
            c.danger.fg,
        )
    } else {
        (
            kit.alpha(c.std_border, c.std_border.a * 0.54),
            c.icon_accent,
            kit.alpha(c.bg_accent, 0.15),
            kit.alpha(c.bg_accent, 0.22),
            kit.alpha(c.border_focus, 0.50),
        )
    };
    let mut btn = row()
        .role("button")
        .label(spec.label.clone())
        .help(spec.label)
        .size(28.0, 28.0)
        .center()
        .radius(look.round(5.0))
        .fill(Color::TRANSPARENT)
        .border(1.0, border)
        .focusable(!spec.disabled)
        .disabled(spec.disabled)
        .focus_ring(2.0, 1.0, ring)
        .child(icon(look.icon(spec.glyph), 16.0).color(ink).a11y_hidden());
    if !spec.disabled {
        btn = btn
            .cursor(Cursor::Pointer)
            .hover(hover)
            .press(press)
            .on_press_tx(on_press);
    }
    buttons::on_return(spec.key, btn)
}

/// Confirmation overlay shown inside Settings before deleting a custom theme file.
pub(in crate::settings_dialog) fn delete_overlay(app: &App) -> Option<El> {
    let confirm = app.settings_dialog.theme_editor.delete_confirm.as_ref()?;
    let button = |key, label: &str, variant, on_press| MessageButton {
        key,
        label: tr(label),
        variant,
        on_press,
        autofocus: false,
    };
    Some(inline_message(
        &app.look,
        MessageSpec {
            key: "settings-theme-delete",
            icon: IconName::Trash,
            title: tr("Delete this theme?"),
            subtitle: confirm.name.clone(),
            body: tr("The theme file is removed from your themes directory."),
            buttons: vec![
                button(
                    "settings-theme-delete-cancel",
                    "Cancel",
                    ButtonVariant::Neutral,
                    dismiss_delete,
                ),
                button(
                    DELETE_CONFIRM_KEY,
                    "Delete",
                    ButtonVariant::Danger,
                    confirm_delete,
                ),
            ],
            close_key: "settings-theme-delete-close",
            dismiss: dismiss_delete,
            enter_dismisses: false,
        },
    ))
}

thread_local! {
    static PICKER_WORDS: RefCell<Vec<(String, PickerWords)>> = const { RefCell::new(Vec::new()) };
}

pub(super) fn picker_words() -> PickerWords {
    let locale = rust_i18n::locale().to_string();
    PICKER_WORDS.with_borrow_mut(|cache| {
        if let Some((_, words)) = cache.iter().find(|(saved, _)| *saved == locale) {
            return *words;
        }
        let leak = |value: String| -> &'static str { Box::leak(value.into_boxed_str()) };
        let words = PickerWords {
            plane: leak(tr("Saturation and value")),
            hue: leak(tr("Hue")),
            alpha: leak(tr("Alpha")),
            hex: leak(tr("Hex color")),
            plane_value: |saturation, value| {
                rust_i18n::t!(
                    "Saturation %{saturation}%, value %{value}%",
                    saturation = saturation,
                    value = value
                )
                .into_owned()
            },
            ..PickerWords::default()
        };
        cache.push((locale, words));
        words
    })
}
