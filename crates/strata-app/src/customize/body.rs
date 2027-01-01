// SPDX-License-Identifier: MIT

use rune::{Color, El, Shadow, TextStyle, Tx, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant};
use strata_components::{
    contract::{Entry, EntryId, EntryKind},
    thumbnails::entry_glyph,
};
use strata_core::{
    i18n::tr,
    model::{FolderColor, FolderColorValue},
};
use strata_desktop::settings::ICON_CHOICES;
use strata_kit::{icons::IconName, look::Look, typography::gtk_ui};

use super::{Item, choose_color, choose_icon, custom, emoji};
use crate::{
    App,
    slots::{SavedGlyph, color_of},
};

/// What the body shows: the item and what it wears now.
pub(super) struct Shown<'a> {
    pub(super) item: &'a Item,
    pub(super) color: Option<&'a FolderColorValue>,
    pub(super) icon: Option<&'a str>,
}

/// The key of the custom colour's button, where the keyboard goes back from its dialog.
pub(super) const CUSTOM: &str = "customize-color-custom";

/// GTK's `.customize-dialog .action-dialog-body` padding.
const BODY_PAD_Y: f32 = 16.0;
const BODY_PAD_X: f32 = 20.0;
const BODY_GAP: f32 = 12.0;
const SECTION_GAP: f32 = 8.0;
/// A colour dot: 24 px inside a 1 px border, 2 px margins, 4 px apart.
const DOT: f32 = 26.0;
const DOT_GAP: f32 = 8.0;
const THEME_GLYPH: f32 = 12.0;
const CHECK_GLYPH: f32 = 10.0;
const CUSTOM_DOT: f32 = 20.0;
/// An icon tile: 38 px plus 7 px padding and a 1 px border, centred in a 60 px flowbox cell.
const TILE: f32 = 54.0;
const TILE_GAP: f32 = 12.0;
const TILE_INSET: f32 = 3.0;
const TILE_RADIUS: f32 = 7.0;
const CHOICE_ICON: f32 = 20.0;
const TILES_PER_ROW: f32 = 8.0;
const PREVIEW: f32 = 56.0;
const PREVIEW_GAP: f32 = 7.0;

/// GTK's natural width: eight icon cells a row, the body's padding and the border.
pub(super) fn dialog_width() -> f32 {
    let cell = TILE + 2.0 * TILE_INSET;
    TILES_PER_ROW * cell
        + (TILES_PER_ROW - 1.0) * (TILE_GAP - 2.0 * TILE_INSET)
        + 2.0 * BODY_PAD_X
        + 2.0
}

pub(super) fn children(app: &App, shown: &Shown<'_>, over: &mut Vec<El>) -> Vec<El> {
    let look = &app.look;
    vec![
        col()
            .w_full()
            .py(BODY_PAD_Y)
            .px(BODY_PAD_X)
            .gap(BODY_GAP)
            .child(preview(look, shown))
            .child(section(look, "COLOR", color_bar(look, shown)))
            .child(
                section(look, "ICON", icon_section(app, shown, over))
                    .pt(16.0)
                    .border_sides([1.0, 0.0, 0.0, 0.0], rule(look))
                    .border_layout(),
            ),
    ]
}

fn rule(look: &Look) -> Color {
    let border = look.kit.c.std_border;
    look.kit.alpha(border, border.a * 0.22)
}

fn font(look: &Look, em: f32, weight: f32) -> TextStyle {
    gtk_ui(look.kit.ty.ui, em, weight)
}

fn icon_section(app: &App, shown: &Shown<'_>, over: &mut Vec<El>) -> El {
    col()
        .w_full()
        .gap(SECTION_GAP)
        .child(icon_choices(&app.look, shown))
        .child(emoji::button(app, shown.icon, over))
}

fn section(look: &Look, heading: &str, content: El) -> El {
    col()
        .w_full()
        .gap(SECTION_GAP)
        .child(
            text(tr(heading))
                .font(font(look, 0.78, 700.0))
                .color(look.kit.c.text_muted),
        )
        .child(content)
}

fn preview(look: &Look, shown: &Shown<'_>) -> El {
    let k = &look.kit;
    let kind = if shown.item.folder {
        EntryKind::Folder
    } else {
        EntryKind::File
    };
    let saved = shown.icon.and_then(SavedGlyph::parse);
    let icon_key = if shown.item.folder {
        crate::entry_icon::FOLDER
    } else {
        crate::entry_icon::icon_for_name(&shown.item.name)
    };
    let icon_category = (!shown.item.folder)
        .then(|| crate::entry_icon::category_for_name(&shown.item.name))
        .flatten();
    let entry = Entry::new(EntryId::new(0), &shown.item.name, kind, icon_key)
        .maybe_icon_category(icon_category)
        .maybe_color(shown.color.and_then(color_of))
        .maybe_glyph(saved.as_ref().map(SavedGlyph::as_entry));
    let glyph = entry_glyph(look, entry, PREVIEW, k.c.icon_accent);
    col()
        .key("customize-preview")
        .w_full()
        .pt(2.0)
        .pb(8.0)
        .gap(PREVIEW_GAP)
        .items_center()
        .child(glyph)
        .child(
            text(shown.item.name.clone())
                .font(font(look, 1.0, 700.0))
                .color(k.c.text_base)
                .max_w(MAX_NAME_CHARS * font_advance(look))
                .truncate_middle(),
        )
}

/// GTK cut the preview name at 30 characters.
const MAX_NAME_CHARS: f32 = 30.0;

fn font_advance(look: &Look) -> f32 {
    rune::text::measure("M", &[], font(look, 1.0, 700.0), None).0
}

struct Dot {
    key: String,
    name: String,
    active: bool,
    art: El,
}

/// A round button of the bar (`.folder-color-dot`), named `dot.name`, drawing `dot.art`.
fn dot_button(
    look: &Look,
    dot: Dot,
    (fill, border): (Color, Color),
    press: impl Fn(&mut App, &mut Tx) + 'static,
) -> El {
    let k = &look.kit;
    let shade = k.alpha(k.c.bg_base, 0.4);
    let mut button = Button::new(dot.name)
        .variant(ButtonVariant::Ghost)
        .label_with(move |_, _| dot.art)
        .on_press(press)
        .build(k)
        .key(dot.key)
        .hover(Color::TRANSPARENT)
        .press(Color::TRANSPARENT)
        .size(DOT, DOT)
        .padding(0.0)
        .center()
        .radius(DOT / 2.0)
        .fill(fill)
        .border(1.0, border)
        .border_layout()
        .box_shadow(Shadow {
            y: 1.0,
            blur: 2.0,
            color: shade,
            ..Shadow::default()
        })
        .hover_border(k.c.text_base)
        .press_scale(0.96)
        .focus_ring(2.0, 2.0, k.c.bg_accent);
    if dot.active {
        button = button.outline(2.0, 2.0, k.c.bg_accent);
    }
    button
}

fn color_bar(look: &Look, shown: &Shown<'_>) -> El {
    let k = &look.kit;
    let c = &k.c;
    let mut bar = row()
        .w_full()
        .flex_wrap()
        .gap(DOT_GAP)
        .pl(2.0)
        .pt(2.0)
        .pb(4.0)
        .items_center();
    let theme = look
        .icon_named("strata-palette")
        .unwrap_or_else(|| look.icon(IconName::Settings));
    let themed = shown.color.is_none();
    let theme_colors = if themed {
        (k.alpha(c.bg_accent, 0.3), c.bg_accent)
    } else {
        (k.alpha(c.bg_accent, 0.12), k.alpha(c.bg_accent, 0.4))
    };
    bar = bar.child(dot_button(
        look,
        Dot {
            key: "customize-color-default".to_owned(),
            name: tr("Default (Theme color)"),
            active: themed,
            art: icon(theme, THEME_GLYPH).color(c.icon_accent),
        },
        theme_colors,
        |app, _| choose_color(app, None),
    ));
    let rim = k.alpha(c.std_border, c.std_border.a * 0.48);
    for preset in FolderColor::ALL {
        let value = FolderColorValue::Preset(preset);
        let active = shown.color == Some(&value);
        let color = color_of(&value).unwrap_or(c.icon_accent);
        bar = bar.child(dot_button(
            look,
            Dot {
                key: format!("customize-color-{}", preset.name().to_ascii_lowercase()),
                name: tr(preset.name()),
                active,
                art: check(look, active),
            },
            (color, rim),
            // A second press on the active preset puts the theme's colour back.
            move |app, _| choose_color(app, (!active).then_some(FolderColorValue::Preset(preset))),
        ));
    }
    bar.child(custom_button(look, shown))
}

fn check(look: &Look, active: bool) -> El {
    let ink = if active {
        look.kit.c.white
    } else {
        Color::TRANSPARENT
    };
    icon(look.icon(IconName::Check), CHECK_GLYPH).color(ink)
}

/// "Custom color…", or the custom colour the item wears: "Custom (#34d399)".
fn custom_button(look: &Look, shown: &Shown<'_>) -> El {
    let k = &look.kit;
    let c = &k.c;
    let custom = shown
        .color
        .filter(|value| matches!(value, FolderColorValue::Custom(_)));
    let (name, art, colors) = match custom {
        Some(value) => (
            rust_i18n::t!("Custom (%{hex})", hex = value.hex()).into_owned(),
            el().size(CUSTOM_DOT, CUSTOM_DOT)
                .radius(CUSTOM_DOT / 2.0)
                .fill(color_of(value).unwrap_or(c.icon_accent)),
            (Color::TRANSPARENT, Color::TRANSPARENT),
        ),
        None => (
            tr("Custom color…"),
            icon(look.icon(IconName::Plus), CHECK_GLYPH).color(c.icon_accent),
            (k.alpha(c.bg_accent, 0.1), k.alpha(c.bg_accent, 0.4)),
        ),
    };
    let initial = shown.color.map(|value| value.hex().to_owned());
    dot_button(
        look,
        Dot {
            key: CUSTOM.to_owned(),
            name,
            active: custom.is_some(),
            art,
        },
        colors,
        move |app, _| custom::open(app, initial.as_deref()),
    )
}

/// `.customize-icon-button`'s surface, shared with the emoji button.
pub(super) fn tile_surface(look: &Look, tile: El, active: bool) -> El {
    let k = &look.kit;
    let c = &k.c;
    let tile = tile
        .hover(Color::TRANSPARENT)
        .press(Color::TRANSPARENT)
        .radius(look.round(TILE_RADIUS))
        .border_layout()
        .hover_fill(k.alpha(c.bg_accent, 0.14))
        .hover_border(k.alpha(c.bg_accent, 0.62))
        .press_scale(0.97)
        .focus_ring(2.0, 1.0, c.bg_accent);
    if active {
        return tile
            .fill(k.alpha(c.bg_accent, 0.2))
            .border(1.0, c.bg_accent)
            .box_shadow(Shadow {
                spread: 1.0,
                color: k.alpha(c.bg_accent, 0.5),
                inset: true,
                ..Shadow::default()
            });
    }
    let highlight = look.fill.highlight;
    tile.fill(k.alpha(highlight, highlight.a * 0.34))
        .border(1.0, k.alpha(c.std_border, c.std_border.a * 0.4))
}

fn icon_choices(look: &Look, shown: &Shown<'_>) -> El {
    let k = &look.kit;
    let mut grid = row()
        .w_full()
        .flex_wrap()
        .gap(TILE_GAP)
        .padding(TILE_INSET)
        .justify_between();
    for (index, (name, label)) in ICON_CHOICES.iter().enumerate() {
        let Some(art) = look.icon_named(name) else {
            continue;
        };
        let active = shown.icon == Some(*name);
        let ink = k.c.icon_accent;
        let tile = Button::new(tr(label))
            .variant(ButtonVariant::Ghost)
            .label_with(move |_, _| icon(art, CHOICE_ICON).color(ink))
            .on_press(move |app: &mut App, _: &mut Tx| choose_icon(app, name))
            .build(k)
            .key(format!("customize-icon-{index}"))
            .size(TILE, TILE)
            .padding(0.0)
            .center();
        grid = grid.child(tile_surface(look, tile, active));
    }
    grid
}
