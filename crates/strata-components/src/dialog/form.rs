// SPDX-License-Identifier: MIT

//! GTK's dialog form controls: `.action-dialog-field-label`, `entry.form-control` and
//! `.segmented-control`, so every dialog body is built from the same parts.

use std::rc::Rc;

use rune::{Color, El, SelectionStyle, Shadow, TextStyle, Tx, col, row, text};
use rune_kit::{Button, ButtonVariant};
use strata_kit::look::Look;
use strata_kit::typography::gtk_ui;

use super::text::keep_words_whole;

/// The gap GTK's dialog body left between its children.
pub const BODY_GAP: f32 = 12.0;
/// The gap inside a labelled group GTK boxed on its own (a label over its control).
pub const GROUP_GAP: f32 = 6.0;
/// An entry's height: 34 px of content, 3 px padding and a 1 px border on each side.
pub const ENTRY_HEIGHT: f32 = 42.0;
/// An entry's side padding inside its border.
pub const ENTRY_PAD_X: f32 = 9.0;
const ENTRY_RADIUS: f32 = 5.0;
const MESSAGE_PAD_X: f32 = 9.0;
const MESSAGE_PAD_Y: f32 = 7.0;
const SEGMENT_HEIGHT: f32 = 30.0;
const SEGMENT_PAD_X: f32 = 10.0;
const SEGMENT_RADIUS: f32 = 4.0;
const TROUGH_PAD: f32 = 2.0;
const TROUGH_RADIUS: f32 = 6.0;

/// The interface font at `em`, hinted and one GTK line tall.
pub fn font(look: &Look, em: f32) -> TextStyle {
    gtk_ui(look.kit.ty.ui, em, look.kit.ty.ui.weight)
}

/// A field's label: the interface font at 0.82em in the dim ink.
pub fn field_label(look: &Look, label: impl Into<String>) -> El {
    let label = label.into();
    text(keep_words_whole(&label))
        .label(label)
        .font(font(look, 0.82))
        .color(look.kit.c.text_muted)
        .wrap()
}

/// The gap GTK's `field_block` and `FormTextField` left between a label, its entry and its count.
pub const FIELD_GAP: f32 = 4.0;

/// A label over its control, as GTK's `field_block` stacked them.
pub fn field_block(look: &Look, label: impl Into<String>, field: El) -> El {
    col()
        .w_full()
        .gap(FIELD_GAP)
        .child(field_label(look, label))
        .child(field)
}

/// The count under a limited entry, at its end: `FormTextField`'s "N chars remaining".
pub fn field_counter(look: &Look, count: impl Into<String>, name: impl Into<String>) -> El {
    let count = count.into();
    text(count.clone())
        .label(name.into())
        .a11y_value(count)
        .font(font(look, 0.82))
        .color(look.kit.c.text_muted)
        .self_end()
}

/// The error line under a field (`.form-field-error`).
pub fn field_error(look: &Look, message: impl Into<String>) -> El {
    let message = message.into();
    text(keep_words_whole(&message))
        .label(message)
        .font(font(look, 0.82))
        .color(look.kit.c.danger.fg)
        .wrap()
}

/// GTK's `.form-message.error`: a small danger-tinted box around a wrapped message.
pub fn error_message(look: &Look, message: impl Into<String>) -> El {
    let kit = &look.kit;
    let danger = kit.c.danger.fg;
    let message = message.into();
    row()
        .w_full()
        .px(MESSAGE_PAD_X)
        .py(MESSAGE_PAD_Y)
        .radius(look.round(ENTRY_RADIUS))
        .fill(kit.alpha(danger, 0.1))
        .border(1.0, kit.alpha(danger, 0.5))
        .border_layout()
        .child(
            text(keep_words_whole(&message))
                .label(message)
                .font(font(look, 0.82))
                .color(danger)
                .wrap()
                .grow(1.0)
                .min_w(0.0),
        )
}

/// The accent selection GTK drew in entries, the text turned to the background colour.
pub fn entry_selection(look: &Look) -> SelectionStyle {
    let c = &look.kit.c;
    SelectionStyle::new(c.bg_accent)
        .ink(c.bg_base)
        .inactive(c.bg_accent, Some(c.bg_base))
}

/// What an entry frame shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EntryState {
    pub focused: bool,
    pub invalid: bool,
    pub disabled: bool,
}

/// Frames `inner` (a row holding the text field and any buttons) as GTK's form entry.
pub fn entry_frame(look: &Look, inner: El, state: EntryState) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let framed = inner
        .role("textbox")
        .w_full()
        .h(ENTRY_HEIGHT)
        .px(ENTRY_PAD_X)
        .radius(look.round(ENTRY_RADIUS))
        .border_layout();
    if state.disabled {
        let muted = look.fill.muted;
        return framed
            .fill(kit.alpha(muted, muted.a * 0.3))
            .border(1.0, kit.alpha(c.std_border, c.std_border.a * 0.38));
    }
    let framed = framed.fill(kit.alpha(c.bg_base, c.bg_base.a * 0.72));
    let ring = if state.invalid {
        Some(c.danger.fg)
    } else if state.focused {
        Some(c.bg_accent)
    } else {
        None
    };
    match ring {
        Some(ink) => framed
            .border(1.0, ink)
            .outline(2.0, -2.0, ink)
            .box_shadow(Shadow {
                spread: 1.0,
                color: kit.alpha(ink, 0.42),
                ..Shadow::default()
            }),
        None => framed
            .border(1.0, kit.alpha(c.std_border, c.std_border.a * 0.54))
            .hover_border(kit.alpha(c.bg_accent, 0.68)),
    }
}

/// The text style GTK's entries set their text in.
pub fn entry_font(look: &Look) -> TextStyle {
    font(look, 1.0)
}

type Press<S> = Rc<dyn Fn(&mut S, &mut Tx)>;

/// One option of a [`segmented`] control.
pub struct Segment<S> {
    pub key: String,
    pub label: String,
    pub active: bool,
    pub disabled: bool,
    pub on_press: Press<S>,
}

impl<S: 'static> Segment<S> {
    pub fn new(
        key: impl Into<String>,
        label: impl Into<String>,
        active: bool,
        on_press: impl Fn(&mut S, &mut Tx) + 'static,
    ) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            active,
            disabled: false,
            on_press: Rc::new(on_press),
        }
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

/// GTK's segmented control: equal options in a faint bordered trough, the chosen one washed
/// in the accent.
pub fn segmented<S: 'static>(look: &Look, key: impl Into<String>, segments: Vec<Segment<S>>) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    row()
        .key(key.into())
        .w_full()
        .padding(TROUGH_PAD)
        .radius(look.round(TROUGH_RADIUS))
        .fill(kit.alpha(c.bg_base, c.bg_base.a * 0.25))
        .border(1.0, kit.alpha(c.std_border, c.std_border.a * 0.4))
        .border_layout()
        .children(segments.into_iter().map(|s| segment(look, s)))
}

fn segment<S: 'static>(look: &Look, spec: Segment<S>) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let ink = if spec.active {
        c.text_accent
    } else {
        c.text_muted
    };
    let hover_ink = if spec.active {
        c.text_accent
    } else {
        c.text_base
    };
    let font = font(look, 1.0);
    let shown = spec.label.clone();
    let press = spec.on_press;
    let mut button = Button::new(spec.label)
        .variant(ButtonVariant::Ghost)
        .label_with(move |_, _| {
            text(keep_words_whole(&shown))
                .key("label")
                .font(font)
                .color(ink)
                .group_color(hover_ink)
                .wrap()
                .align(rune::Align::Center)
        })
        .on_press_tx(move |s: &mut S, tx: &mut Tx| press(s, tx));
    if spec.disabled {
        button = button.disabled(true);
    }
    let fill = if spec.active {
        kit.alpha(c.bg_accent, 0.22)
    } else {
        Color::TRANSPARENT
    };
    let built = button
        .build(kit)
        .key(spec.key)
        .checked(spec.active)
        .hover(Color::TRANSPARENT)
        .press(Color::TRANSPARENT)
        .grow(1.0)
        .min_w(0.0)
        .h_fit()
        .min_h(SEGMENT_HEIGHT)
        .px(SEGMENT_PAD_X)
        .radius(look.round(SEGMENT_RADIUS))
        .fill(fill)
        .focus_ring(2.0, -2.0, c.bg_accent);
    if spec.disabled {
        return built.opacity(0.4);
    }
    built.hover_group().press_fill(kit.alpha(c.bg_accent, 0.28))
}
