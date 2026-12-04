// SPDX-License-Identifier: MIT

//! GTK's `.form-check`: a 16 px box and its label, 4 px apart, one text line tall, inside a
//! labelled `checkbutton`'s padding (4 px, 2 px on top).

use std::rc::Rc;

use rune::{Color, Cursor, El, Tx, el, icon, row, text};
use strata_kit::{icons::IconName, look::Look, typography::gtk_ui};

#[cfg(test)]
mod tests;

const BOX: f32 = 16.0;
const MARK: f32 = 12.0;
const GAP: f32 = 8.0;
const RADIUS: f32 = 4.0;
const DISABLED_OPACITY: f32 = 0.7;
const PAD: f32 = 4.0;
const PAD_TOP: f32 = 2.0;

type ToggleFn<S> = Rc<dyn Fn(&mut S, &mut Tx)>;

pub struct FormCheck<S> {
    checked: bool,
    label: String,
    accessible_label: Option<String>,
    solid: bool,
    disabled: bool,
    on_toggle: Option<ToggleFn<S>>,
}

impl<S: 'static> FormCheck<S> {
    pub fn new(checked: bool, label: impl Into<String>) -> Self {
        Self {
            checked,
            label: label.into(),
            accessible_label: None,
            solid: false,
            disabled: false,
            on_toggle: None,
        }
    }

    /// The accessible name, when it differs from the shown label.
    pub fn accessible_label(mut self, label: impl Into<String>) -> Self {
        self.accessible_label = Some(label.into());
        self
    }

    /// The opaque box with a full border and no padding that Properties' executable check drew.
    pub fn solid(mut self, solid: bool) -> Self {
        self.solid = solid;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn on_toggle(self, f: impl Fn(&mut S) + 'static) -> Self {
        self.on_toggle_tx(move |s, _| f(s))
    }

    pub fn on_toggle_tx(mut self, f: impl Fn(&mut S, &mut Tx) + 'static) -> Self {
        self.on_toggle = Some(Rc::new(f));
        self
    }

    /// The box and the gap before the label.
    pub fn label_offset() -> f32 {
        BOX + GAP
    }

    /// A padded check's width: the box, the gap and the label, unwrapped.
    pub fn natural_width(look: &Look, label: &str) -> f32 {
        let text_w = rune::text::measure(label, &[], label_font(look), None).0;
        2.0 * PAD + Self::label_offset() + text_w.ceil()
    }

    pub fn build(self, look: &Look) -> El {
        let c = &look.kit.c;
        let indicator = self.indicator(look);
        let font = label_font(look);
        let ink = if self.disabled {
            c.text_muted
        } else {
            c.text_base
        };
        let mut check = row()
            .role("checkbox")
            .checked(self.checked)
            .label(self.accessible_label.unwrap_or_else(|| self.label.clone()))
            .gap(GAP)
            .center_y()
            .focus_ring(2.0, 2.0, c.border_focus)
            .focusable(!self.disabled)
            .disabled(self.disabled)
            .hover_group()
            .child(indicator)
            .child(
                text(self.label)
                    .key("label")
                    .font(font)
                    .color(ink)
                    .truncate()
                    .a11y_hidden(),
            );
        check = if self.solid {
            check.h(font.line_height)
        } else {
            check
                .h(font.line_height + PAD_TOP + PAD)
                .px(PAD)
                .pt(PAD_TOP)
                .pb(PAD)
        };
        if self.disabled {
            return check.layer_opacity(DISABLED_OPACITY);
        }
        check = check.cursor(Cursor::Pointer);
        if let Some(on_toggle) = self.on_toggle {
            check = check.on_press_tx(move |s: &mut S, tx: &mut Tx| on_toggle(s, tx));
        }
        check
    }
    /// The box's fill, border and mark colours.
    fn paint(&self, look: &Look) -> (Color, Color, Color) {
        let kit = &look.kit;
        let c = &kit.c;
        if self.checked {
            let mark = if self.solid { c.layer_01 } else { c.bg_base };
            return (c.bg_accent, c.bg_accent, mark);
        }
        if self.solid {
            return (c.layer_01, c.std_border, Color::TRANSPARENT);
        }
        (
            kit.alpha(c.bg_base, c.bg_base.a * 0.72),
            kit.alpha(c.std_border, c.std_border.a * 0.72),
            Color::TRANSPARENT,
        )
    }

    fn indicator(&self, look: &Look) -> El {
        let (fill, border, mark) = self.paint(look);
        let indicator = el()
            .key("control")
            .size(BOX, BOX)
            .center()
            .radius(look.round(RADIUS))
            .fill(fill)
            .border(1.0, border)
            .a11y_hidden()
            .child(icon(look.icon(IconName::Check), MARK).color(mark));
        if self.disabled || self.checked {
            return indicator;
        }
        // GTK lit the box's border while the pointer was anywhere over the check.
        indicator.child(
            el().absolute(0.0, 0.0)
                .size(BOX, BOX)
                .radius(look.round(RADIUS))
                .border(1.0, look.kit.c.bg_accent)
                .group_opacity(0.0, 1.0),
        )
    }
}

fn label_font(look: &Look) -> rune::TextStyle {
    let ui = look.kit.ty.ui;
    gtk_ui(ui, 1.0, ui.weight)
}
