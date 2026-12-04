// SPDX-License-Identifier: MIT

//! GTK's `.action-dialog-cancel` and `.action-dialog-confirm` footer buttons: outlined, 32 px
//! tall, the confirm washed and inked in the accent (or the danger colour).

use rune::{Align, Color, El, Tx, text};
use rune_kit::{Button, ButtonVariant};
use strata_kit::look::Look;
use strata_kit::typography::hinted;

use super::action::Handler;
use super::text::keep_words_whole;

pub(super) const HEIGHT: f32 = 32.0;
const PAD_X: f32 = 11.0;
const BORDER: f32 = 1.0;
const RADIUS: f32 = 5.0;
const PRESS_SCALE: f32 = 0.97;
const MAX_LINES: usize = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Cancel,
    Confirm,
    Danger,
}

impl Kind {
    pub(super) fn of(variant: ButtonVariant) -> Self {
        match variant {
            ButtonVariant::Submit => Kind::Confirm,
            ButtonVariant::Danger => Kind::Danger,
            _ => Kind::Cancel,
        }
    }
}

pub(super) fn natural_width(look: &Look, label: &str) -> f32 {
    let text_w = rune::text::measure(&keep_words_whole(label), &[], hinted(look.kit.ty.ui), None)
        .0
        .ceil();
    text_w + 2.0 * (PAD_X + BORDER)
}

pub(super) struct FooterButton<S> {
    pub kind: Kind,
    pub label: String,
    pub accessible_label: String,
    pub on_press: Option<Handler<S>>,
}

pub(super) fn build<S: 'static>(look: &Look, spec: FooterButton<S>) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let disabled = spec.on_press.is_none();
    let tint = match spec.kind {
        Kind::Danger => c.danger.fg,
        _ => c.bg_accent,
    };
    let ink = match (disabled, spec.kind) {
        (true, _) => c.text_muted,
        (false, Kind::Cancel) => c.text_base,
        (false, Kind::Confirm) => c.text_accent,
        (false, Kind::Danger) => c.danger.fg,
    };
    let font = hinted(kit.ty.ui);
    let shown = spec.label;
    let mut button = Button::new(spec.accessible_label)
        .variant(ButtonVariant::Ghost)
        .label_with(move |_, _| {
            text(keep_words_whole(&shown))
                .key("label")
                .font(font)
                .color(ink)
                .align(Align::Center)
                .wrap_anywhere()
                .max_lines(MAX_LINES)
                .shrink()
        });
    button = match spec.on_press {
        Some(f) => button.on_press_tx(move |s: &mut S, tx: &mut Tx| f(s, tx)),
        None => button.disabled(true),
    };
    let built = button
        .build(kit)
        .hover(Color::TRANSPARENT)
        .press(Color::TRANSPARENT)
        .h_fit()
        .min_h(HEIGHT)
        .px(PAD_X)
        .py(2.0)
        .radius(look.round(RADIUS))
        .border_layout();
    if disabled {
        let muted = look.fill.muted;
        return built
            .fill(kit.alpha(muted, muted.a * 0.3))
            .border(BORDER, kit.alpha(c.std_border, c.std_border.a * 0.38))
            .opacity(0.7);
    }
    if spec.kind == Kind::Cancel {
        return built
            .fill(Color::TRANSPARENT)
            .border(BORDER, kit.alpha(c.std_border, c.std_border.a * 0.54))
            .hover_fill(kit.alpha(tint, 0.15))
            .hover_border(c.text_base)
            .press_fill(kit.alpha(tint, 0.22))
            .press_border(tint)
            .press_color(c.text_accent)
            .press_scale(PRESS_SCALE);
    }
    built
        .fill(kit.alpha(tint, 0.1))
        .border(BORDER, tint)
        .hover_fill(kit.alpha(tint, 0.18))
        .hover_border(tint)
        .press_fill(kit.alpha(tint, 0.28))
        .press_border(tint)
        .press_scale(PRESS_SCALE)
}

/// GTK's focus look: a 3 px halo around a confirm, a 2 px outline 1 px off a cancel.
pub(super) fn focus_ring(kind: Kind, look: &Look) -> (f32, f32, Color) {
    let c = &look.kit.c;
    match kind {
        Kind::Cancel => (2.0, 1.0, c.bg_accent.alpha(0.5)),
        Kind::Confirm => (3.0, 0.0, c.bg_accent.alpha(0.28)),
        Kind::Danger => (3.0, 0.0, c.danger.fg.alpha(0.28)),
    }
}
