// SPDX-License-Identifier: MIT

//! GTK's `.action-dialog-cancel` and `.action-dialog-confirm` footer buttons: outlined, 32 px
//! tall, the confirm washed and inked in the accent (or the danger colour).

use std::rc::Rc;

use rune::{Align, Color, El, Icon, TextStyle, Tx, icon, row, text};
use rune_kit::{Button, ButtonVariant};
use strata_kit::icons::IconName;
use strata_kit::look::Look;
use strata_kit::typography::hinted;

use super::action::Handler;
use super::text::keep_words_whole;

pub(super) const HEIGHT: f32 = 32.0;
/// Short labels such as No and Yes share this width where the footer has room for it.
pub(super) const MIN_WIDTH: f32 = 72.0;
const PAD_X: f32 = 11.0;
const BORDER: f32 = 1.0;
const RADIUS: f32 = 5.0;
const PRESS_SCALE: f32 = 0.97;
const MAX_LINES: usize = 2;
/// An icon-only footer button's width, as GTK's back button drew it.
pub const ICON_BUTTON_WIDTH: f32 = 48.0;
const ICON_GLYPH: f32 = 14.0;
const ICON_GAP: f32 = 6.0;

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
    /// Drawn before the label, as `.properties-action` drew its icon.
    pub glyph: Option<IconName>,
    pub on_press: Option<Handler<S>>,
}

impl<S> FooterButton<S> {
    fn named(kind: Kind, label: String, on_press: Option<Handler<S>>) -> Self {
        Self {
            kind,
            accessible_label: label.clone(),
            label,
            glyph: None,
            on_press,
        }
    }
}

/// GTK's icon-only `.action-dialog-cancel`, such as Custom Color's Back, with `label` as its
/// accessible name and tooltip.
pub fn icon_button<S: 'static>(
    look: &Look,
    glyph: IconName,
    label: impl Into<String>,
    on_press: impl Fn(&mut S, &mut Tx) + 'static,
) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let label = label.into();
    let art = look.icon(glyph);
    let ink = c.icon_accent;
    Button::new(label.clone())
        .variant(ButtonVariant::Ghost)
        .label_with(move |_, _| icon(art, ICON_GLYPH).key("icon").color(ink))
        .on_press(on_press)
        .build(kit)
        .help(label)
        .hover(Color::TRANSPARENT)
        .press(Color::TRANSPARENT)
        .w(ICON_BUTTON_WIDTH)
        .h(HEIGHT)
        .radius(look.round(RADIUS))
        .border_layout()
        .fill(Color::TRANSPARENT)
        .border(BORDER, kit.alpha(c.std_border, c.std_border.a * 0.54))
        .hover_fill(kit.alpha(c.bg_accent, 0.15))
        .hover_border(c.text_base)
        .press_fill(kit.alpha(c.bg_accent, 0.22))
        .press_border(c.bg_accent)
        .press_scale(PRESS_SCALE)
        .focus_ring(2.0, 1.0, c.bg_accent.alpha(0.5))
}

/// GTK's `.retry-button`: the outlined cancel look outside a dialog, at its natural width.
pub fn outline_button<S: 'static>(
    look: &Look,
    label: impl Into<String>,
    on_press: impl Fn(&mut S, &mut Tx) + 'static,
) -> El {
    let spec = FooterButton::named(Kind::Cancel, label.into(), Some(Rc::new(on_press)));
    standalone(look, spec)
}

/// [`outline_button`] with `glyph` before its label.
pub fn outline_button_with_icon<S: 'static>(
    look: &Look,
    glyph: IconName,
    label: impl Into<String>,
    on_press: impl Fn(&mut S, &mut Tx) + 'static,
) -> El {
    let spec = FooterButton {
        glyph: Some(glyph),
        ..FooterButton::named(Kind::Cancel, label.into(), Some(Rc::new(on_press)))
    };
    standalone(look, spec)
}

/// GTK's `.action-dialog-confirm` outside a dialog, at its natural width; disabled without
/// `on_press`.
pub fn confirm_button<S: 'static>(
    look: &Look,
    label: impl Into<String>,
    on_press: Option<impl Fn(&mut S, &mut Tx) + 'static>,
) -> El {
    let on_press = on_press.map(|f| Rc::new(f) as Handler<S>);
    standalone(
        look,
        FooterButton::named(Kind::Confirm, label.into(), on_press),
    )
}

fn standalone<S: 'static>(look: &Look, spec: FooterButton<S>) -> El {
    let (width, offset, ring) = focus_ring(spec.kind, look);
    build(look, spec).focus_ring(width, offset, ring)
}

fn face(shown: &str, font: TextStyle, ink: Color, glyph: Option<(&'static Icon, Color)>) -> El {
    let label = text(keep_words_whole(shown))
        .key("label")
        .font(font)
        .color(ink)
        .align(Align::Center)
        .wrap_anywhere()
        .max_lines(MAX_LINES)
        .shrink();
    match glyph {
        Some((art, glyph_ink)) => row()
            .gap(ICON_GAP)
            .center_y()
            .child(icon(art, ICON_GLYPH).color(glyph_ink).a11y_hidden())
            .child(label),
        None => label,
    }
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
    let glyph_ink = if disabled {
        c.text_muted
    } else {
        c.icon_accent
    };
    let glyph = spec.glyph.map(|glyph| (look.icon(glyph), glyph_ink));
    let font = hinted(kit.ty.ui);
    let shown = spec.label;
    let mut button = Button::new(spec.accessible_label)
        .variant(ButtonVariant::Ghost)
        .label_with(move |_, _| face(&shown, font, ink, glyph));
    button = match spec.on_press {
        Some(f) => button.on_press(move |s: &mut S, tx: &mut Tx| f(s, tx)),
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
