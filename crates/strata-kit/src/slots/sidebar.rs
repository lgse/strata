// SPDX-License-Identifier: MIT

use rune::{Color, El};

use super::card::{Card, card_tokens};
use crate::look::Look;
use crate::tokens::Token;

/// The full sidebar's width, its trailing border included.
pub const DEFAULT_PANE_WIDTH: f32 = 202.0;

pub const ROW_INSET: f32 = 4.0;

pub const ICON_BOX: f32 = 16.0;

/// The default padding around the sidebar's rows.
const LIST_PAD: f32 = 5.0;

/// PlacesSidebar's slot tokens. `None` inherits.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct Sidebar {
    pub card: Card,
    pub row_height: Option<f32>,
    pub row_gap: Option<f32>,
    pub row_radius: Option<f32>,
    pub row_padding: Option<f32>,
    pub selected_fill: Option<Color>,
    pub selected_icon: Option<Color>,
    pub selected_text: Option<Color>,
    pub selected_weight: Option<f32>,
    pub hover_fill: Option<Color>,
    pub divider_color: Option<Color>,
    pub gap_open: Option<f32>,
    pub gap_reach: Option<f32>,
    pub heading_height: Option<f32>,
    pub rail_width: Option<f32>,
    pub rail_padding: Option<f32>,
    pub rail_row_radius: Option<f32>,
    pub pane_width: Option<f32>,
}

/// The space between the sidebar's edge and its rows.
pub fn card_padding(look: &Look) -> f32 {
    look.slots.sidebar.card.padding.unwrap_or(LIST_PAD)
}

pub fn card_fill(look: &Look) -> Color {
    look.slots.sidebar.card.fill.unwrap_or(look.kit.c.bg_deep)
}

/// Paints the sidebar on `el`. Without an edge of its own it has only a line beside the files.
pub fn paint(look: &Look, el: El) -> El {
    let card = &look.slots.sidebar.card;
    let el = card.paint(look, el, card_fill(look));
    if card.has_edge() {
        return el;
    }
    el.border_sides([0.0, 1.0, 0.0, 0.0], look.kit.c.border_base)
}

/// The width the sidebar's margins add beside it.
pub fn margin_x(look: &Look) -> f32 {
    look.slots.sidebar.card.margin_x()
}

/// A sidebar row's height: `sidebar.row.height`, else `row.sidebar`.
pub fn row_height(look: &Look) -> f32 {
    look.slots.sidebar.row_height.unwrap_or(look.row.sidebar)
}

/// The space between two rows, which a pin gap fills: `sidebar.row.gap`, else `space.xxs`.
pub fn row_gap(look: &Look) -> f32 {
    look.slots.sidebar.row_gap.unwrap_or(look.space.xxs)
}

/// A row's or heading's corners: `sidebar.row.radius`, else `radius.md`.
pub fn row_radius(look: &Look) -> f32 {
    look.slots.sidebar.row_radius.unwrap_or(look.kit.radius.md)
}

/// The space added inside both ends of a row or heading.
pub fn row_padding(look: &Look) -> f32 {
    look.slots.sidebar.row_padding.unwrap_or(0.0)
}

/// The current row's fill: `sidebar.selected.fill`, else the accent at 18 %.
pub fn selected_fill(look: &Look) -> Color {
    let k = &look.kit;
    look.slots
        .sidebar
        .selected_fill
        .unwrap_or_else(|| k.alpha(k.c.bg_accent, 0.18))
}

/// The current row's icon colour: `sidebar.selected.icon`, else `kit.c.icon_accent`.
pub fn selected_icon(look: &Look) -> Color {
    look.slots
        .sidebar
        .selected_icon
        .unwrap_or(look.kit.c.icon_accent)
}

pub fn selected_text(look: &Look) -> Color {
    look.slots
        .sidebar
        .selected_text
        .unwrap_or(look.kit.c.text_base)
}

pub fn selected_weight(look: &Look) -> f32 {
    look.slots
        .sidebar
        .selected_weight
        .unwrap_or(look.kit.ty.ui_compact.weight)
}

/// A hovered row's or heading's fill: `sidebar.hover.fill`, else the text colour at 6 %.
pub fn hover_fill(look: &Look) -> Color {
    let k = &look.kit;
    look.slots
        .sidebar
        .hover_fill
        .unwrap_or_else(|| k.alpha(k.c.text_base, 0.06))
}

pub fn divider_color(look: &Look) -> Color {
    let k = &look.kit;
    look.slots
        .sidebar
        .divider_color
        .unwrap_or_else(|| k.alpha(k.c.border_base, 0.24))
}

pub fn gap_open(look: &Look) -> f32 {
    look.slots
        .sidebar
        .gap_open
        .unwrap_or(look.row.sidebar / 2.0)
}

pub fn gap_reach(look: &Look) -> f32 {
    look.slots.sidebar.gap_reach.unwrap_or(look.space.sm)
}

/// A PINNED or DEVICES heading's height: `sidebar.heading.height`, else `frame.control`.
pub fn heading_height(look: &Look) -> f32 {
    look.slots
        .sidebar
        .heading_height
        .unwrap_or(look.frame.control)
}

/// The square box holding a sidebar row's leading icon: the control size, capped to
/// [`row_height`] so the glyph stays within its row.
pub fn icon_box(look: &Look) -> f32 {
    look.frame
        .control
        .round()
        .max(look.icon_size.md.round())
        .min(row_height(look))
        .max(1.0)
}

/// The leading glyph inside [`icon_box`]: 17 px in the 24 px box, scaled with it.
pub fn icon_glyph(look: &Look) -> f32 {
    (icon_box(look) * 17.0 / 24.0).round().max(1.0)
}

pub fn rail_width(look: &Look) -> f32 {
    look.slots
        .sidebar
        .rail_width
        .unwrap_or_else(|| icon_box(look) + 2.0 * (rail_padding(look) + row_padding(look)))
}

/// The space between the rail's edge and its rows: `sidebar.rail.padding`, else the full
/// sidebar's, so a step moves no icon.
pub fn rail_padding(look: &Look) -> f32 {
    look.slots
        .sidebar
        .rail_padding
        .unwrap_or_else(|| card_padding(look))
}

/// The space before a rail row's icon: [`row_padding`], as far as [`rail_width`] has room.
pub fn rail_row_padding(look: &Look) -> f32 {
    let room = (rail_width(look) - icon_box(look)) / 2.0 - rail_padding(look);
    room.clamp(0.0, row_padding(look))
}

/// A rail row's or heading's corners: `sidebar.rail.row_radius`, else the full sidebar's.
pub fn rail_row_radius(look: &Look) -> f32 {
    look.slots
        .sidebar
        .rail_row_radius
        .unwrap_or_else(|| row_radius(look))
}

pub fn pane_width(look: &Look) -> f32 {
    look.slots.sidebar.pane_width.unwrap_or(DEFAULT_PANE_WIDTH)
}

pub const TOKENS: &[Token] = &[
    Token::length("sidebar.row.height", row_height, |l, v| {
        l.slots.sidebar.row_height = Some(v)
    }),
    Token::length("sidebar.row.gap", row_gap, |l, v| {
        l.slots.sidebar.row_gap = Some(v)
    }),
    Token::length("sidebar.row.radius", row_radius, |l, v| {
        l.slots.sidebar.row_radius = Some(v)
    }),
    Token::length("sidebar.row.padding", row_padding, |l, v| {
        l.slots.sidebar.row_padding = Some(v)
    }),
    Token::color("sidebar.selected.fill", selected_fill, |l, v| {
        l.slots.sidebar.selected_fill = Some(v)
    }),
    Token::color("sidebar.selected.icon", selected_icon, |l, v| {
        l.slots.sidebar.selected_icon = Some(v)
    }),
    Token::color("sidebar.selected.text", selected_text, |l, v| {
        l.slots.sidebar.selected_text = Some(v)
    }),
    Token::number(
        "sidebar.selected.weight",
        1.0,
        1000.0,
        selected_weight,
        |l, v| l.slots.sidebar.selected_weight = Some(v),
    ),
    Token::color("sidebar.hover.fill", hover_fill, |l, v| {
        l.slots.sidebar.hover_fill = Some(v)
    }),
    Token::color("sidebar.divider.color", divider_color, |l, v| {
        l.slots.sidebar.divider_color = Some(v)
    }),
    Token::length("sidebar.gap.open", gap_open, |l, v| {
        l.slots.sidebar.gap_open = Some(v)
    }),
    Token::length("sidebar.gap.reach", gap_reach, |l, v| {
        l.slots.sidebar.gap_reach = Some(v)
    }),
    Token::length("sidebar.heading.height", heading_height, |l, v| {
        l.slots.sidebar.heading_height = Some(v)
    }),
    Token::length("sidebar.rail.width", rail_width, |l, v| {
        l.slots.sidebar.rail_width = Some(v)
    }),
    Token::length("sidebar.rail.padding", rail_padding, |l, v| {
        l.slots.sidebar.rail_padding = Some(v)
    }),
    Token::length("sidebar.rail.row_radius", rail_row_radius, |l, v| {
        l.slots.sidebar.rail_row_radius = Some(v)
    }),
    Token::length("sidebar.pane.width", pane_width, |l, v| {
        l.slots.sidebar.pane_width = Some(v)
    }),
];

pub const CARD_TOKENS: &[Token] = card_tokens!(sidebar, "sidebar", card_padding, card_fill);
