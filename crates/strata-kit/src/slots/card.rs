// SPDX-License-Identifier: MIT

use rune::{Color, El, col};

use crate::look::Look;
use crate::tokens::Token;

pub const MAX_ELEVATION: f32 = 3.0;

/// A container's card tokens. `None` keeps what the container draws without a card.
#[derive(Clone, Copy, Debug, Default)]
#[non_exhaustive]
pub struct Card {
    /// Top, right, bottom and left.
    pub margin: Option<[f32; 4]>,
    pub padding: Option<f32>,
    pub radius: Option<f32>,
    pub fill: Option<Color>,
    pub border: Option<Color>,
    pub border_width: Option<f32>,
    pub elevation: Option<f32>,
}

impl Card {
    pub fn margin(&self) -> [f32; 4] {
        self.margin.unwrap_or_default()
    }

    pub fn margin_x(&self) -> f32 {
        let [_, right, _, left] = self.margin();
        left + right
    }

    pub fn radius(&self) -> f32 {
        self.radius.unwrap_or(0.0)
    }

    pub fn border_color(&self, look: &Look) -> Color {
        self.border.unwrap_or(look.kit.c.border_base)
    }

    pub fn border_width(&self) -> f32 {
        self.border_width.unwrap_or(1.0)
    }

    /// Setting either border token turns the border on, on every side.
    fn drawn_border(&self) -> Option<f32> {
        (self.border.is_some() || self.border_width.is_some()).then(|| self.border_width())
    }

    pub fn elevation(&self) -> f32 {
        self.elevation.unwrap_or(0.0)
    }

    /// Whether the window's background shows around the card or at its corners.
    pub fn floats(&self) -> bool {
        self.radius() > 0.0 || self.margin().iter().any(|&side| side > 0.0)
    }

    /// Whether the card draws its own edge, in place of the container's divider.
    pub fn has_edge(&self) -> bool {
        self.floats() || self.drawn_border().is_some()
    }

    pub fn paint(&self, look: &Look, el: El, fill: Color) -> El {
        let mut el = el.fill(fill);
        if self.has_edge() {
            // The clip keeps the border over the contents, and them inside the corners.
            el = el.radius(self.radius()).clip_rounded(self.radius());
        }
        if let Some(width) = self.drawn_border() {
            el = el.border(width, self.border_color(look));
        }
        el
    }

    /// Stands the painted `el` in a row, as tall as the row, with its margin and shadow around it.
    pub fn place(&self, look: &Look, el: El) -> El {
        let [top, right, bottom, left] = self.margin();
        let el = self.lift(look, el);
        if self.margin() == [0.0; 4] {
            return el.h_full();
        }
        el.self_stretch().mt(top).mr(right).mb(bottom).ml(left)
    }

    /// [`Self::place`] without the margin, for a card collapsed to no width.
    pub fn place_hidden(&self, look: &Look, el: El) -> El {
        self.lift(look, el).h_full()
    }

    fn lift(&self, look: &Look, el: El) -> El {
        let levels = &look.kit.elevation;
        let layers = match self.elevation() {
            x if x < 0.5 => return el,
            x if x < 1.5 => &levels.raised,
            x if x < 2.5 => &levels.floating,
            _ => &levels.overlay,
        };
        // The card's clip would cut off a shadow of its own. A layer without blur is a ring,
        // which the border tokens draw instead.
        let holder = col().radius(self.radius()).min_w(0.0).min_h(0.0);
        look.kit
            .shadow_layers(layers)
            .filter(|shadow| shadow.blur > 0.0)
            .fold(holder, El::box_shadow)
            .shadow_outside()
            .child(el.grow(1.0))
    }
}

/// The `card` tokens of the slot at `Look::slots.$slot`, whose own `padding` and `fill` getters
/// give the defaults.
macro_rules! card_tokens {
    ($slot:ident, $id:literal, $padding:expr, $fill:expr) => {
        &[
            Token::insets(
                concat!($id, ".card.margin"),
                |l| l.slots.$slot.card.margin(),
                |l, v| l.slots.$slot.card.margin = Some(v),
            ),
            Token::length(concat!($id, ".card.padding"), $padding, |l, v| {
                l.slots.$slot.card.padding = Some(v)
            }),
            Token::length(
                concat!($id, ".card.radius"),
                |l| l.slots.$slot.card.radius(),
                |l, v| l.slots.$slot.card.radius = Some(v),
            ),
            Token::color(concat!($id, ".card.fill"), $fill, |l, v| {
                l.slots.$slot.card.fill = Some(v)
            }),
            Token::color(
                concat!($id, ".card.border"),
                |l| l.slots.$slot.card.border_color(l),
                |l, v| l.slots.$slot.card.border = Some(v),
            ),
            Token::length(
                concat!($id, ".card.border_width"),
                |l| l.slots.$slot.card.border_width(),
                |l, v| l.slots.$slot.card.border_width = Some(v),
            ),
            Token::number(
                concat!($id, ".card.elevation"),
                0.0,
                $crate::slots::card::MAX_ELEVATION,
                |l| l.slots.$slot.card.elevation(),
                |l, v| l.slots.$slot.card.elevation = Some(v),
            ),
        ]
    };
}

pub(super) use card_tokens;

/// A horizontal window bar keeps its normal control insets inside the card.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct Bar {
    pub card: Card,
}

impl Bar {
    pub fn padding(&self) -> f32 {
        self.card.padding.unwrap_or_default()
    }

    fn fill(&self, look: &Look) -> Color {
        self.card.fill.unwrap_or(look.kit.c.bg_deep)
    }

    pub fn paint(&self, look: &Look, row: El, divider: [f32; 4]) -> El {
        let card = &self.card;
        let mut row = card.paint(look, row, self.fill(look));
        if !card.has_edge() {
            row = row.border_sides(
                divider,
                look.transparency.frosted_border(look.kit.c.border_base),
            );
        }
        let bar = card.lift(look, row).w_full();
        if !card.floats() {
            return bar;
        }
        let [top, right, bottom, left] = card.margin();
        let mut holder = col().w_full().pt(top).pr(right).pb(bottom).pl(left);
        if look.transparency.enabled {
            holder = holder.fill(look.kit.c.bg_base);
        }
        holder.child(bar)
    }
}

pub const HEADER: &[Token] = card_tokens!(header, "header", |l| l.slots.header.padding(), |l| l
    .slots
    .header
    .fill(l));
pub const FOOTER: &[Token] = card_tokens!(footer, "footer", |l| l.slots.footer.padding(), |l| l
    .slots
    .footer
    .fill(l));
