// SPDX-License-Identifier: MIT

//! GTK's `.properties-action` footer buttons: outlined, an accent icon before the label, and all
//! as wide as the widest.

use rune::{Align, Color, El, Tx, icon, row, text};
use rune_kit::{Button, ButtonVariant};
use strata_kit::icons::IconName;
use strata_kit::look::Look;
use strata_kit::typography::hinted;

use super::action::Handler;
use super::text::keep_words_whole;

/// The button's height, its 1 px border included.
pub(super) const HEIGHT: f32 = 32.0;
/// `.action-dialog-actions button` outranks `.properties-action`, so its 11 px padding wins.
const PAD_X: f32 = 11.0;
const BORDER: f32 = 1.0;
const ICON: f32 = 14.0;
const ICON_GAP: f32 = 6.0;
const RADIUS: f32 = 5.0;
const PRESS_SCALE: f32 = 0.97;

/// How wide a tool button labelled `label` draws on its own.
pub fn natural_width(look: &Look, label: &str) -> f32 {
    let text_w = rune::text::measure(&keep_words_whole(label), &[], label_font(look), None)
        .0
        .ceil();
    2.0 * (PAD_X + BORDER) + ICON + ICON_GAP + text_w
}

fn label_font(look: &Look) -> rune::TextStyle {
    hinted(look.kit.ty.ui)
}

pub(super) struct ToolButton<S> {
    pub label: String,
    pub accessible_label: String,
    pub glyph: IconName,
    pub on_press: Option<Handler<S>>,
}

pub(super) fn build<S: 'static>(look: &Look, spec: ToolButton<S>) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let disabled = spec.on_press.is_none();
    let glyph = look.icon(spec.glyph);
    let shown = spec.label;
    let (ink, glyph_ink) = if disabled {
        (c.text_muted, c.text_muted)
    } else {
        (c.text_base, c.icon_accent)
    };
    let accent = c.text_accent;
    let font = label_font(look);
    let mut button = Button::new(spec.accessible_label)
        .variant(ButtonVariant::Ghost)
        .label_with(move |_, _| {
            row()
                .gap(ICON_GAP)
                .center_y()
                .child(icon(glyph, ICON).color(glyph_ink).a11y_hidden())
                .child(
                    text(keep_words_whole(&shown))
                        .key("label")
                        .font(font)
                        .color(ink)
                        .group_color(accent)
                        .align(Align::Center)
                        .truncate(),
                )
        });
    button = match spec.on_press {
        Some(f) => button.on_press_tx(move |s: &mut S, tx: &mut Tx| f(s, tx)),
        None => button.disabled(true),
    };
    let rest_border = kit.alpha(c.std_border, c.std_border.a * 0.42);
    let built = button
        .build(kit)
        .hover(Color::TRANSPARENT)
        .press(Color::TRANSPARENT)
        .h(HEIGHT)
        .px(PAD_X)
        .radius(look.round(RADIUS))
        .fill(Color::TRANSPARENT)
        .border_layout();
    if disabled {
        return built
            .border(BORDER, kit.alpha(c.std_border, c.std_border.a * 0.2))
            .opacity(0.46);
    }
    built
        .border(BORDER, rest_border)
        .hover_group()
        .hover_fill(kit.alpha(c.bg_accent, 0.15))
        .hover_border(c.border_active)
        .press_fill(kit.alpha(c.bg_accent, 0.22))
        .press_border(c.border_active)
        .press_scale(PRESS_SCALE)
}
