// SPDX-License-Identifier: MIT

use rune::{Color, El, col};

use crate::look::Look;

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

    /// The window's background behind a floating card, where nothing else draws it: a translucent
    /// window has no fill of its own.
    pub fn backdrop(&self, look: &Look) -> Option<Color> {
        (self.floats() && look.transparency.enabled).then_some(look.kit.c.bg_base)
    }

    pub fn casts_shadow(&self) -> bool {
        self.elevation() >= 0.5
    }

    pub fn paint(&self, el: El, fill: Color, border: Color) -> El {
        let mut el = el.fill(fill);
        if self.has_edge() {
            // The clip keeps the border over the contents, and them inside the corners.
            el = el.radius(self.radius()).clip_rounded(self.radius());
        }
        if let Some(width) = self.drawn_border() {
            el = el.border(width, border);
        }
        el
    }

    /// Keep the shadow of a top bar above the next child in the window column.
    pub(super) fn top_bar(&self, look: &Look, bar: El, fill: Color, border: Color) -> El {
        self.stack(look, self.paint(bar, fill, border))
            .paint_order(i16::from(self.casts_shadow()))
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

    /// Stands the painted `el` in a column, as wide as the column, with its margin, its shadow and
    /// the window's background around it.
    pub fn stack(&self, look: &Look, el: El) -> El {
        let [top, right, bottom, left] = self.margin();
        col()
            .w_full()
            .pt(top)
            .pr(right)
            .pb(bottom)
            .pl(left)
            .fill(self.backdrop(look).unwrap_or(Color::TRANSPARENT))
            .child(self.lift(look, el))
    }

    fn lift(&self, look: &Look, el: El) -> El {
        if !self.casts_shadow() {
            return el;
        }
        let levels = &look.kit.elevation;
        let layers = match self.elevation() {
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

/// Shared by every palette. Only supply missing slots, leaving user values and
/// density-dependent row heights intact. Unset bar fills inherit the live surface.
pub(crate) fn floating_defaults(look: &mut Look) {
    let k = &look.kit;
    let gap = look.space.md;
    let border = look.transparency.frosted_border(k.c.border_base);
    let edge = k.alpha(border, border.a * if k.dark { 0.45 } else { 0.55 });
    let line = k.alpha(border, border.a * 0.25);
    let bar = look.round(24.0).min(look.frame.bar / 2.0);
    let panel = look.round(26.0);
    let decorate = |card: &mut Card, margin, padding, radius| {
        card.margin.get_or_insert(margin);
        card.padding.get_or_insert(padding);
        card.radius.get_or_insert(radius);
        card.border.get_or_insert(edge);
        card.elevation.get_or_insert(1.0);
    };
    let s = &mut look.slots;
    for card in [&mut s.header.card, &mut s.tabs.card] {
        decorate(card, [gap, gap, 0.0, gap], look.space.xxs, bar);
    }
    decorate(
        &mut s.footer.card,
        [0.0, gap, gap, gap],
        look.space.xxs,
        bar,
    );
    decorate(&mut s.sidebar.card, [gap, 0.0, gap, gap], gap, panel);
    decorate(&mut s.pane.card, [gap; 4], look.space.xs, panel);
    s.pane.card.fill.get_or_insert(k.c.bg_deep);
    for fill in [&mut s.pane.header_fill, &mut s.list.heading_fill] {
        fill.get_or_insert(Color::TRANSPARENT);
    }
    for border in [&mut s.pane.header_border, &mut s.list.heading_border] {
        border.get_or_insert(line);
    }
    s.sidebar.row_padding.get_or_insert(look.space.sm);
    s.sidebar.selected_weight.get_or_insert(600.0);
}

/// A single framed work area. Leave the surrounding bars and sidebar attached.
pub(crate) fn framed_defaults(look: &mut Look) {
    let radius = look.round(20.0);
    let k = &look.kit;
    let s = &mut look.slots;
    let gap = look.space.md;
    let rule = k.alpha(k.c.border_base, k.c.border_base.a * 0.55);
    let page = &mut s.pane.card;
    page.margin.get_or_insert([gap, look.space.lg, gap, gap]);
    page.padding.get_or_insert(gap);
    page.radius.get_or_insert(radius);
    page.border.get_or_insert(rule);
    page.fill.get_or_insert(k.c.bg_deep);
    s.pane.header_fill.get_or_insert(Color::TRANSPARENT);
    s.pane.header_border.get_or_insert(Color::TRANSPARENT);
    s.list
        .heading_fill
        .get_or_insert(k.alpha(k.c.text_base, 0.035));
    s.list.heading_border.get_or_insert(rule);

    // The pane and sidebar already share a backdrop in translucent windows.
    if look.transparency.enabled && page.floats() {
        s.sidebar.card.fill.get_or_insert(Color::TRANSPARENT);
    } else {
        s.sidebar.card.fill.get_or_insert(k.c.bg_base);
    }
    s.sidebar.card.padding.get_or_insert(gap);
    s.sidebar.row_gap.get_or_insert(look.space.sm);
    s.sidebar.row_padding.get_or_insert(gap);
    s.sidebar.selected_weight.get_or_insert(600.0);
    s.tabs.strip_fill.get_or_insert(k.c.bg_base);
    s.header.card.fill.get_or_insert(k.c.bg_base);
    s.footer.card.fill.get_or_insert(k.c.bg_base);
    for card in [
        &mut s.tabs.card,
        &mut s.header.card,
        &mut s.footer.card,
        &mut s.sidebar.card,
    ] {
        if card.border_width.is_none() {
            card.border.get_or_insert(Color::TRANSPARENT);
        }
    }
}

/// The `card` tokens of the slot at `Look::slots.$slot`, whose own `padding`, `fill` and
/// `border` getters give the defaults.
macro_rules! card_tokens {
    ($slot:ident, $id:literal, $padding:path, $fill:path, $border:path) => {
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
            Token::color(concat!($id, ".card.border"), $border, |l, v| {
                l.slots.$slot.card.border = Some(v)
            }),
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
