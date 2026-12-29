// SPDX-License-Identifier: MIT

use rune::{Color, El};

use super::card::{Card, card_tokens};
use crate::look::Look;
use crate::tokens::Token;

/// The main pane's slot tokens: the files, with the preview beside them.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct Pane {
    pub card: Card,
    pub header_fill: Option<Color>,
    pub header_border: Option<Color>,
}

pub fn card_padding(look: &Look) -> f32 {
    look.slots.pane.card.padding.unwrap_or(0.0)
}

pub fn card_fill(look: &Look) -> Color {
    look.slots.pane.card.fill.unwrap_or(look.kit.c.bg_base)
}

pub fn card_border(look: &Look) -> Color {
    look.slots
        .pane
        .card
        .border
        .unwrap_or(look.kit.c.border_base)
}

/// The fill of the strip over the files in Icons and List.
pub fn header_fill(look: &Look) -> Color {
    look.slots.pane.header_fill.unwrap_or(look.kit.c.bg_deep)
}

pub fn header_border(look: &Look) -> Color {
    look.slots
        .pane
        .header_border
        .unwrap_or_else(|| look.transparency.frosted_border(look.kit.c.border_base))
}

/// The window's background behind the sidebar and the pane, when either floats.
pub fn backdrop(look: &Look) -> Option<Color> {
    let (pane, sidebar) = (&look.slots.pane.card, &look.slots.sidebar.card);
    pane.backdrop(look).or_else(|| sidebar.backdrop(look))
}

/// Whether the pane's container paints its background, rather than each view.
fn is_backed(look: &Look) -> bool {
    let card = &look.slots.pane.card;
    card.has_edge()
        || card.fill.is_some()
        || card_padding(look) > 0.0
        || card.elevation() > 0.0
        || backdrop(look).is_some()
}

/// What a view in the pane paints behind its contents: nothing once the container does, so a
/// translucent fill is never drawn twice.
pub fn view_fill(look: &Look) -> Color {
    if is_backed(look) {
        Color::TRANSPARENT
    } else {
        look.kit.c.bg_base
    }
}

/// `empty`: no view is there to paint the background.
pub fn paint(look: &Look, el: El, empty: bool) -> El {
    let card = &look.slots.pane.card;
    let fill = match card.fill {
        Some(fill) => fill,
        None if backdrop(look).is_some() => Color::TRANSPARENT,
        None if is_backed(look) || empty || !look.transparency.enabled => look.kit.c.bg_base,
        None => Color::TRANSPARENT,
    };
    card.paint(el, fill, card_border(look))
        .padding(card_padding(look))
}

pub fn place(look: &Look, el: El) -> El {
    look.slots.pane.card.place(look, el).grow(1.0)
}

pub const TOKENS: &[Token] = &[
    Token::color("pane.header.fill", header_fill, |l, v| {
        l.slots.pane.header_fill = Some(v)
    }),
    Token::color("pane.header.border", header_border, |l, v| {
        l.slots.pane.header_border = Some(v)
    }),
];

pub const CARD_TOKENS: &[Token] = card_tokens!(pane, "pane", card_padding, card_fill, card_border);
