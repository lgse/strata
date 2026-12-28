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
}

/// The space between the pane's edge and its contents.
pub fn card_padding(look: &Look) -> f32 {
    look.slots.pane.card.padding.unwrap_or(0.0)
}

/// The pane's fill: `pane.card.fill`, else the window's background.
pub fn card_fill(look: &Look) -> Color {
    look.slots.pane.card.fill.unwrap_or(look.kit.c.bg_base)
}

/// The window's background behind the cards, where nothing else draws it: a translucent window
/// has no fill of its own.
pub fn backdrop(look: &Look) -> Option<Color> {
    let floats = look.slots.pane.card.floats() || look.slots.sidebar.card.floats();
    (floats && look.transparency.enabled).then_some(look.kit.c.bg_base)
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

/// Paints the pane on `el`. `empty` is set while no view is there to paint.
pub fn paint(look: &Look, el: El, empty: bool) -> El {
    let card = &look.slots.pane.card;
    let fill = match card.fill {
        Some(fill) => fill,
        None if backdrop(look).is_some() => Color::TRANSPARENT,
        None if is_backed(look) || empty || !look.transparency.enabled => look.kit.c.bg_base,
        None => Color::TRANSPARENT,
    };
    card.paint(look, el, fill).padding(card_padding(look))
}

/// Stands the painted pane beside the sidebar.
pub fn place(look: &Look, el: El) -> El {
    look.slots.pane.card.place(look, el).grow(1.0)
}

pub const TOKENS: &[Token] = card_tokens!(pane, "pane", card_padding, card_fill);
