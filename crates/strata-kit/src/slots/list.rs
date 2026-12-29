// SPDX-License-Identifier: MIT

use rune::Color;

use crate::look::Look;
use crate::tokens::Token;
use crate::typography::gtk_line;

/// GTK's `.list-headings` `min-height`, above its 1 px bottom border.
const HEADING_MIN: f32 = 28.0;
/// GTK's `.list-heading-button` and `.list-metadata-cell` side padding.
const PAD: f32 = 12.0;
/// How far GTK's list rows sat in from the listing's sides (`.file-list-mode row`).
pub const ROW_MARGIN: f32 = 8.0;
/// GTK's `.list-name-cell` padding before the icon.
pub const NAME_PAD: f32 = 4.0;
/// GTK's name cell spacing between the icon and the name.
pub const NAME_GAP: f32 = 12.0;

/// ListTable's slot tokens. `None` inherits.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct List {
    pub row_height: Option<f32>,
    pub heading_height: Option<f32>,
    pub heading_pad: Option<f32>,
    pub heading_fill: Option<Color>,
    pub heading_border: Option<Color>,
    pub cell_pad: Option<f32>,
    pub reorder_width: Option<f32>,
}

/// A ListTable row's height: `list.row.height`, else `row.list`.
pub fn row_height(look: &Look) -> f32 {
    look.slots.list.row_height.unwrap_or(look.row.list)
}

/// The heading strip's height with its bottom border.
pub fn heading_height(look: &Look) -> f32 {
    look.slots
        .list
        .heading_height
        .unwrap_or_else(|| HEADING_MIN.max(gtk_line(look.kit.ty.small_medium.size)) + 1.0)
}

pub fn heading_pad(look: &Look) -> f32 {
    look.slots.list.heading_pad.unwrap_or(PAD)
}

pub fn heading_fill(look: &Look) -> Color {
    look.slots.list.heading_fill.unwrap_or(look.kit.c.bg_deep)
}

pub fn heading_border(look: &Look) -> Color {
    look.slots
        .list
        .heading_border
        .unwrap_or(look.kit.c.border_base)
}

/// The space before a cell's text: `list.cell.pad`, else GTK's 12 px.
pub fn cell_pad(look: &Look) -> f32 {
    look.slots.list.cell_pad.unwrap_or(PAD)
}

/// GTK's 1.384615 rem list file icon: 18 points at 13 point text.
pub fn icon_size(look: &Look) -> f32 {
    (look.kit.ty.ui.size * 18.0 / 13.0).round()
}

pub fn reorder_width(look: &Look) -> f32 {
    look.slots.list.reorder_width.unwrap_or(3.0)
}

pub const TOKENS: &[Token] = &[
    Token::length("list.row.height", row_height, |l, v| {
        l.slots.list.row_height = Some(v)
    }),
    Token::length("list.heading.height", heading_height, |l, v| {
        l.slots.list.heading_height = Some(v)
    }),
    Token::length("list.heading.pad", heading_pad, |l, v| {
        l.slots.list.heading_pad = Some(v)
    }),
    Token::color("list.heading.fill", heading_fill, |l, v| {
        l.slots.list.heading_fill = Some(v)
    }),
    Token::color("list.heading.border", heading_border, |l, v| {
        l.slots.list.heading_border = Some(v)
    }),
    Token::length("list.cell.pad", cell_pad, |l, v| {
        l.slots.list.cell_pad = Some(v)
    }),
    Token::length("list.reorder.width", reorder_width, |l, v| {
        l.slots.list.reorder_width = Some(v)
    }),
];
