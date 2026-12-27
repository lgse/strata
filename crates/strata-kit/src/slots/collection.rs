// SPDX-License-Identifier: MIT

use rune::Color;

use crate::look::Look;
use crate::tokens::Token;
use crate::typography::BASE_PX;

#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct Collection {
    pub row_inset: Option<f32>,
    pub row_radius: Option<f32>,
    pub cut_opacity: Option<f32>,
    pub drag_opacity: Option<f32>,
    pub hidden_opacity: Option<f32>,
    pub dimmed_opacity: Option<f32>,
    pub file_icon_opacity: Option<f32>,
    pub peek_fill: Option<Color>,
    pub active_path_fill: Option<Color>,
    pub active_parent_fill: Option<Color>,
    pub active_path_unfocused_fill: Option<Color>,
    pub active_path_pulse_fill: Option<Color>,
    pub selected_unfocused_fill: Option<Color>,
}

pub fn row_inset(look: &Look) -> f32 {
    look.slots.collection.row_inset.unwrap_or(5.0)
}

/// The square box holding a collection row's leading icon or thumbnail, scaled from
/// `icon_size.md` and capped to `row_height` so it stays within its row.
pub fn row_icon_box(look: &Look, row_height: f32) -> f32 {
    look.icon_size.md.round().min(row_height).max(1.0)
}

/// A `chosen` row icon size as drawn. It is kept within `look.row_icons` in points at the default
/// text size, and grows with the text like the rest of the row.
fn chosen_icon_points(look: &Look, chosen: f32) -> f32 {
    let scale = look.kit.ty.ui.size / BASE_PX;
    let scale = match scale.is_finite() && scale > 0.0 {
        true => scale,
        false => 1.0,
    };
    let base = chosen.clamp(look.row_icons.min(), look.row_icons.max());
    (base * scale).round().max(1.0)
}

/// The points of a List or Columns row's icon: the `chosen` size, scaled with the text. Without
/// one, `text_scaled` applies, at least [`row_icon_box`] and no taller than the row.
pub fn row_icon_points(
    look: &Look,
    base_row_height: f32,
    text_scaled: f32,
    chosen: Option<f32>,
) -> f32 {
    match chosen {
        Some(px) => chosen_icon_points(look, px),
        None => text_scaled
            .max(row_icon_box(look, base_row_height))
            .min(base_row_height),
    }
}

/// The height of a List or Columns row: `base_row_height`, grown to fit a `chosen` icon size with
/// the content density's padding. Without one the base stands, even if an override made it tight.
pub fn zoomed_row_height(look: &Look, base_row_height: f32, chosen: Option<f32>) -> f32 {
    chosen.map_or(base_row_height, |px| {
        let icon = chosen_icon_points(look, px);
        base_row_height.max((icon + 2.0 * look.content.pad).round())
    })
}

pub fn row_radius(look: &Look) -> f32 {
    look.slots
        .collection
        .row_radius
        .unwrap_or(look.kit.radius.md)
}

pub fn cut_opacity(look: &Look) -> f32 {
    look.slots.collection.cut_opacity.unwrap_or(0.65)
}

pub fn drag_opacity(look: &Look) -> f32 {
    look.slots.collection.drag_opacity.unwrap_or(0.48)
}

pub fn hidden_opacity(look: &Look) -> f32 {
    look.slots.collection.hidden_opacity.unwrap_or(0.65)
}

pub fn dimmed_opacity(look: &Look) -> f32 {
    look.slots.collection.dimmed_opacity.unwrap_or(0.55)
}

pub fn file_icon_opacity(look: &Look) -> f32 {
    look.slots.collection.file_icon_opacity.unwrap_or(0.72)
}

pub fn peek_fill(look: &Look) -> Color {
    look.slots.collection.peek_fill.unwrap_or_else(|| {
        let accent = look.kit.c.bg_accent;
        look.kit.alpha(accent, accent.a * 0.15)
    })
}

pub fn active_path_fill(look: &Look) -> Color {
    look.slots.collection.active_path_fill.unwrap_or_else(|| {
        let accent = look.kit.c.bg_accent;
        look.kit.alpha(accent, accent.a * 0.24)
    })
}

pub fn active_parent_fill(look: &Look) -> Color {
    look.slots.collection.active_parent_fill.unwrap_or_else(|| {
        let accent = look.kit.c.bg_accent;
        look.kit.alpha(accent, accent.a * 0.28)
    })
}

/// Fill for an older open-path ancestor row that is also selected in an unfocused column
/// without an open context menu: `collection.active_path_unfocused.fill`, else the accent at 17 %.
pub fn active_path_unfocused_fill(look: &Look) -> Color {
    look.slots
        .collection
        .active_path_unfocused_fill
        .unwrap_or_else(|| {
            let accent = look.kit.c.bg_accent;
            look.kit.alpha(accent, accent.a * 0.17)
        })
}

/// Peak pulse overlay painted over [`active_parent_fill`] during the 420 ms parent-folder pulse:
/// `collection.active_path_pulse.fill`, else accent at 1/3 alpha so Porter-Duff src-over 28 %
/// reaches 52 % at 0 %.
pub fn active_path_pulse_fill(look: &Look) -> Color {
    look.slots
        .collection
        .active_path_pulse_fill
        .unwrap_or_else(|| {
            let accent = look.kit.c.bg_accent;
            look.kit.alpha(accent, accent.a * (0.24 / 0.72))
        })
}

/// A selected row's fill while its list or column lacks the focus: GTK's 8 % accent.
pub fn selected_unfocused_fill(look: &Look) -> Color {
    look.slots
        .collection
        .selected_unfocused_fill
        .unwrap_or_else(|| {
            let accent = look.kit.c.bg_accent;
            look.kit.alpha(accent, accent.a * 0.08)
        })
}

pub const TOKENS: &[Token] = &[
    Token::length("collection.row.inset", row_inset, |l, v| {
        l.slots.collection.row_inset = Some(v)
    }),
    Token::length("collection.row.radius", row_radius, |l, v| {
        l.slots.collection.row_radius = Some(v)
    }),
    Token::number("collection.cut.opacity", 0.0, 1.0, cut_opacity, |l, v| {
        l.slots.collection.cut_opacity = Some(v)
    }),
    Token::number("collection.drag.opacity", 0.0, 1.0, drag_opacity, |l, v| {
        l.slots.collection.drag_opacity = Some(v)
    }),
    Token::number(
        "collection.hidden.opacity",
        0.0,
        1.0,
        hidden_opacity,
        |l, v| l.slots.collection.hidden_opacity = Some(v),
    ),
    Token::number(
        "collection.dimmed.opacity",
        0.0,
        1.0,
        dimmed_opacity,
        |l, v| l.slots.collection.dimmed_opacity = Some(v),
    ),
    Token::number(
        "collection.file_icon.opacity",
        0.0,
        1.0,
        file_icon_opacity,
        |l, v| l.slots.collection.file_icon_opacity = Some(v),
    ),
    Token::color("collection.peek.fill", peek_fill, |l, v| {
        l.slots.collection.peek_fill = Some(v)
    }),
    Token::color("collection.active_path.fill", active_path_fill, |l, v| {
        l.slots.collection.active_path_fill = Some(v)
    }),
    Token::color(
        "collection.active_parent.fill",
        active_parent_fill,
        |l, v| l.slots.collection.active_parent_fill = Some(v),
    ),
    Token::color(
        "collection.active_path_unfocused.fill",
        active_path_unfocused_fill,
        |l, v| l.slots.collection.active_path_unfocused_fill = Some(v),
    ),
    Token::color(
        "collection.active_path_pulse.fill",
        active_path_pulse_fill,
        |l, v| l.slots.collection.active_path_pulse_fill = Some(v),
    ),
    Token::color(
        "collection.selected_unfocused.fill",
        selected_unfocused_fill,
        |l, v| l.slots.collection.selected_unfocused_fill = Some(v),
    ),
];
