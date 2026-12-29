// SPDX-License-Identifier: MIT

use rune::{Color, El};

use super::card::{Card, card_tokens};
use crate::look::Look;
use crate::tokens::Token;

/// The slot tokens of the window's bottom bar.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct Footer {
    pub card: Card,
}

/// The space added around the bar's contents.
pub fn card_padding(look: &Look) -> f32 {
    look.slots.footer.card.padding.unwrap_or(0.0)
}

pub fn card_fill(look: &Look) -> Color {
    look.slots.footer.card.fill.unwrap_or(look.kit.c.bg_deep)
}

pub fn card_border(look: &Look) -> Color {
    look.slots
        .footer
        .card
        .border
        .unwrap_or_else(|| look.transparency.frosted_border(look.kit.c.border_base))
}

/// The line over the bar. `None` once the card draws its own edge.
pub fn line(look: &Look) -> Option<Color> {
    (!look.slots.footer.card.has_edge()).then(|| card_border(look))
}

/// Paints `bar` as a card and stands it at the bottom of a column.
pub fn frame(look: &Look, bar: El) -> El {
    let card = &look.slots.footer.card;
    let bar = card.paint(bar, card_fill(look), card_border(look));
    card.stack(look, bar)
}

pub const TOKENS: &[Token] = card_tokens!(footer, "footer", card_padding, card_fill, card_border);
