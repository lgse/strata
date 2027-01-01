// SPDX-License-Identifier: MIT

use crate::settings_dialog::fonts;
use rune::{Color, Cursor, El, KeyEvent, LiveRegion, Tx, col, el, icon, row, text};
use rune_kit::TextInput;
use strata_components::{
    controls::color_picker::{PickerWords, Swatch, SwatchRow},
    dialog::{Focus, MESSAGE_WIDTH, StrataDialog, Tone},
};
use strata_core::i18n::tr;
use strata_desktop::keys::bindings::{ENTER, ESCAPE_ANY_SHIFT};
use strata_kit::{icons::IconName, look::Look, theme::Theme};

use super::{
    ColorField, EditorError, EditorMode, ask_delete, confirm_delete, dismiss, dismiss_delete,
    open_create, open_edit, picker, save,
};
use crate::{
    App, buttons,
    commands::{self, Situation},
    settings_dialog::controls::{
        DialogButton, PRESS_SCALE, PageCtx, dialog_button, entry_kit, entry_surface, panel_border,
        row_pad,
    },
    slots::Frame,
};

pub(in crate::settings_dialog) const ADD_THEME_KEY: &str = "settings-theme-add";
pub(in crate::settings_dialog) const NAME_KEY: &str = "settings-theme-editor-name";
pub(in crate::settings_dialog) const CANCEL_KEY: &str = "settings-theme-editor-cancel";
pub(in crate::settings_dialog) const SAVE_KEY: &str = "settings-theme-editor-save";
#[cfg(test)]
pub(in crate::settings_dialog) const DELETE_CONFIRM_KEY: &str = "settings-theme-delete-primary";
pub(in crate::settings_dialog) const EDITOR_PANEL_KEY: &str = "settings-theme-editor";
pub(in crate::settings_dialog) const EDITOR_HEADING_KEY: &str = "settings-theme-editor-heading";

const ERROR_KEY: &str = "settings-theme-editor-error";

const PANEL_MARGIN_TOP: f32 = 4.0;
const PANEL_PAD: f32 = 16.0;
const PANEL_GAP: f32 = 12.0;
const PANEL_RADIUS: f32 = 7.0;
const PANEL_FILL_ALPHA: f32 = 0.5;
const PANEL_BORDER_ALPHA: f32 = 0.45;
const FIELD_GAP: f32 = 7.0;
const FIELD_ROW_GAP: f32 = 10.0;
const FIELD_COLUMN_GAP: f32 = 18.0;
const ACTIONS_GAP: f32 = 8.0;

pub(in crate::settings_dialog) fn editor(
    ctx: PageCtx<'_>,
    disabled: bool,
    menu_layer: &mut Vec<El>,
) -> Option<El> {
    ctx.app
        .settings_dialog
        .theme_editor
        .is_open()
        .then(|| editor_panel(ctx, disabled, menu_layer))
}

/// The catalog card's last row: where custom themes live, and the button that adds one.
pub(in crate::settings_dialog) fn library_footer(ctx: PageCtx<'_>, disabled: bool) -> El {
    let look = &ctx.app.look;
    let location_text = match strata_core::storage::themes_dir_override() {
        Some(dir) => tr("Custom themes live in ~/.config/strata/themes").replace(
            "~/.config/strata/themes",
            &crate::settings_dialog::general_more::abbreviate_home(&dir),
        ),
        None => tr("Custom themes live in ~/.config/strata/themes"),
    };
    let location = text(location_text)
        .font(fonts::description(look))
        .color(look.kit.c.text_muted)
        .wrap();
    let footer = if ctx.layout.compact_content {
        col().child(location)
    } else {
        row().items_center().child(location.grow(1.0).min_w(0.0))
    };
    footer
        .w_full()
        .min_w(0.0)
        .padding(row_pad(ctx.app))
        .gap(12.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], panel_border(look))
        .child(add_theme_button(look, disabled))
}

fn add_theme_button(look: &Look, disabled: bool) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let font = fonts::description(look);
    let label = tr("Add theme");
    let mut button = row()
        .role("button")
        .label(label.clone())
        .h(font.line_height + 14.0)
        .px(12.0)
        .gap(7.0)
        .center()
        .radius(look.round(8.0))
        .fill(look.fill.muted)
        .border(1.0, kit.alpha(c.std_border, c.std_border.a * 0.8))
        .focusable(!disabled)
        .disabled(disabled)
        .child(
            icon(look.icon(IconName::Plus), fonts::icon_size(look, 16.0))
                .color(c.icon_accent)
                .a11y_hidden(),
        )
        .child(
            text(label)
                .font(font)
                .color(c.text_muted)
                .group_color(c.text_base)
                .a11y_hidden(),
        );
    if !disabled {
        button = button
            .cursor(Cursor::Pointer)
            .hover_group()
            .press_scale(PRESS_SCALE)
            .focus_ring(2.0, -2.0, c.border_focus)
            .on_press(open_create);
    }
    buttons::on_return(ADD_THEME_KEY, button)
}

/// GTK's `.theme-editor`, revealed in the catalog card under its footer.
fn editor_panel(ctx: PageCtx<'_>, disabled: bool, menu_layer: &mut Vec<El>) -> El {
    let app = ctx.app;
    let look = &app.look;
    let kit = &look.kit;
    let c = &kit.c;
    let state = &app.settings_dialog.theme_editor;
    let heading = match &state.mode {
        EditorMode::Create => tr("Add a theme"),
        EditorMode::Edit { .. } => tr("Edit theme"),
    };
    let mut panel = col()
        .key(EDITOR_PANEL_KEY)
        .w_full()
        .min_w(0.0)
        .mt(PANEL_MARGIN_TOP)
        .padding(PANEL_PAD)
        .gap(PANEL_GAP)
        .radius(look.round(PANEL_RADIUS))
        .fill(kit.alpha(c.bg_base, c.bg_base.a * PANEL_FILL_ALPHA))
        .border(
            1.0,
            kit.alpha(c.std_border, c.std_border.a * PANEL_BORDER_ALPHA),
        )
        .border_layout()
        .child(
            text(heading)
                .key(EDITOR_HEADING_KEY)
                .font(fonts::title(look))
                .color(c.text_base)
                .wrap(),
        )
        .child(name_input(app, disabled))
        .child(color_fields_grid(ctx, disabled, menu_layer));
    if let Some(error) = state.error.as_ref() {
        let (EditorError::Name(message) | EditorError::Other(message)) = error;
        panel = panel.child(
            text(message.clone())
                .key(ERROR_KEY)
                .role("alert")
                .live_region(LiveRegion::Assertive)
                .font(fonts::text(look))
                .color(c.text_accent)
                .wrap(),
        );
    }
    panel.child(editor_actions(app, disabled))
}

/// GTK's `form_entry`, in the Settings form-control look.
fn name_input(app: &App, disabled: bool) -> El {
    let look = &app.look;
    let state = &app.settings_dialog.theme_editor;
    let input = TextInput::new(&state.name)
        .label(tr("Theme name"))
        .placeholder(tr("Theme name"))
        .width(None)
        .disabled(disabled || state.saving)
        .on_edit(|app: &mut App| &mut app.settings_dialog.theme_editor.name)
        .on_change(|app: &mut App, _| {
            app.settings_dialog.theme_editor.error = None;
        })
        .on_key(handle_name_key)
        .build(&entry_kit(&look.kit))
        .key(NAME_KEY);
    entry_surface(look, input).w_full().min_w(0.0)
}

fn handle_name_key(app: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if app.settings_dialog.theme_editor.name.is_composing() {
        return false;
    }
    let at = Situation::of(app, tx);
    let press = commands::read(app, ev, &at, tx).untyped();
    if press.is(ENTER) {
        save(app, tx);
        return true;
    }
    if press.is(ESCAPE_ANY_SHIFT) {
        dismiss(app, tx);
        return true;
    }
    false
}

/// GTK's homogeneous `.theme-color-fields` flow box: one column when compact, else four.
fn color_fields_grid(ctx: PageCtx<'_>, disabled: bool, menu_layer: &mut Vec<El>) -> El {
    let swatches = palette_swatches(ctx.app);
    let columns = if ctx.layout.compact_content { 1 } else { 4 };
    let mut grid = col().w_full().min_w(0.0).gap(FIELD_ROW_GAP);
    for chunk in ColorField::ALL.chunks(columns) {
        let mut line = row()
            .w_full()
            .min_w(0.0)
            .gap(FIELD_COLUMN_GAP)
            .items_center();
        for &field in chunk {
            line = line.child(color_field_cell(
                ctx.app,
                (field, disabled),
                &swatches,
                menu_layer,
            ));
        }
        for _ in chunk.len()..columns {
            line = line.child(el().grow(1.0).min_w(0.0));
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
        .font(fonts::text(look))
        .color(look.kit.c.text_base)
        .wrap()
        .grow(1.0)
        .min_w(0.0)
        .a11y_hidden();
    row()
        .key(format!("{}-cell", field.element_key()))
        .grow(1.0)
        .min_w(0.0)
        .gap(FIELD_GAP)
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
    let state = &app.settings_dialog.theme_editor;
    let save_label = match &state.mode {
        EditorMode::Create => tr("Add theme"),
        EditorMode::Edit { .. } => tr("Save changes"),
    };
    let cancel_btn = dialog_button(
        look,
        DialogButton {
            label: tr("Cancel"),
            primary: false,
            disabled,
            on_press: dismiss,
        },
    );
    let save_btn = dialog_button(
        look,
        DialogButton {
            label: save_label,
            primary: true,
            disabled: disabled || state.saving,
            on_press: save,
        },
    );
    row()
        .w_full()
        .justify_end()
        .gap(ACTIONS_GAP)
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
            tooltip: tr("Edit"),
            accessible: rust_i18n::t!("Edit %{name}", name = theme.name).into_owned(),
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
            tooltip: tr("Delete"),
            accessible: rust_i18n::t!("Delete %{name}", name = theme.name).into_owned(),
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
    tooltip: String,
    accessible: String,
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
        .label(spec.accessible)
        .help(spec.tooltip)
        .size(28.0, 28.0)
        .center()
        .radius(look.round(5.0))
        .fill(Color::TRANSPARENT)
        .border(1.0, border)
        .focusable(!spec.disabled)
        .disabled(spec.disabled)
        .focus_ring(2.0, 1.0, ring)
        .child(
            icon(look.icon(spec.glyph), fonts::icon_size(look, 16.0))
                .color(ink)
                .a11y_hidden(),
        );
    if !spec.disabled {
        btn = btn
            .cursor(Cursor::Pointer)
            .hover(hover)
            .press(press)
            .on_press(on_press);
    }
    buttons::on_return(spec.key, btn)
}

/// Builds the stacked confirmation dialog shown over Settings before deleting a custom theme.
pub(in crate::settings_dialog) fn build_delete_dialog(app: &App, frame: &mut Frame<'_, App>) {
    let Some(confirm) = app.settings_dialog.theme_editor.delete_confirm.as_ref() else {
        return;
    };
    let return_focus = if app.settings_dialog.theme_editor.is_creating() {
        NAME_KEY
    } else {
        ADD_THEME_KEY
    };
    StrataDialog::new(
        "settings-theme-delete",
        tr("Delete this theme?"),
        dismiss_delete,
    )
    .open(true)
    .stacked(true)
    .reduced_motion(frame.cx.is_reduced_motion())
    .icon(IconName::Trash)
    .tone(Tone::Danger)
    .subtitle(confirm.name.clone())
    .expose_subtitle(true)
    .message(tr("The theme file is removed from your themes directory."))
    .secondary(tr("Cancel"), dismiss_delete)
    .primary_tx(tr("Delete"), confirm_delete)
    .initial_focus(Focus::Primary)
    .return_focus(return_focus)
    .close_label(tr("Close dialog"))
    .width(MESSAGE_WIDTH)
    .build(&app.look, frame.layer);
}

pub(in crate::settings_dialog) fn picker_words() -> PickerWords {
    PickerWords {
        plane: tr("Saturation and value").into(),
        hue: tr("Hue").into(),
        alpha: tr("Alpha").into(),
        hex: tr("Hex color").into(),
        done: tr("Done").into(),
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
