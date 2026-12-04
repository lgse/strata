// SPDX-License-Identifier: MIT

//! GTK's `.form-check`: a 16 px box and its label, 4 px apart, one text line tall.

use std::rc::Rc;

use rune::{Color, Cursor, El, Tx, el, icon, row, text};
use strata_kit::{icons::IconName, look::Look, typography::hinted};

#[cfg(test)]
mod tests;

const BOX: f32 = 16.0;
const MARK: f32 = 12.0;
const GAP: f32 = 4.0;
const RADIUS: f32 = 4.0;
const DISABLED_OPACITY: f32 = 0.7;
const LINE_EM: f32 = 1.4;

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

    /// The opaque box with a full border that Properties' executable check drew.
    pub fn solid(mut self, solid: bool) -> Self {
        self.solid = solid;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn on_toggle_tx(mut self, f: impl Fn(&mut S, &mut Tx) + 'static) -> Self {
        self.on_toggle = Some(Rc::new(f));
        self
    }

    pub fn build(self, look: &Look) -> El {
        let kit = &look.kit;
        let c = &kit.c;
        let (fill, border, mark) = if self.checked {
            (c.bg_accent, c.bg_accent, c.layer_01)
        } else if self.solid {
            (c.layer_01, c.std_border, Color::TRANSPARENT)
        } else {
            (
                kit.alpha(c.layer_01, c.layer_01.a * 0.72),
                kit.alpha(c.std_border, c.std_border.a * 0.72),
                Color::TRANSPARENT,
            )
        };
        let mut indicator = el()
            .key("control")
            .size(BOX, BOX)
            .center()
            .radius(look.round(RADIUS))
            .fill(fill)
            .border(1.0, border)
            .a11y_hidden()
            .child(icon(look.icon(IconName::Check), MARK).color(mark));
        if !self.disabled && !self.checked {
            indicator = indicator.hover_border(c.border_active);
        }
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
            .h(font.line_height)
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
        if self.disabled {
            return check.layer_opacity(DISABLED_OPACITY);
        }
        check = check.cursor(Cursor::Pointer);
        if let Some(on_toggle) = self.on_toggle {
            check = check.on_press_tx(move |s: &mut S, tx: &mut Tx| on_toggle(s, tx));
        }
        check
    }
}

fn label_font(look: &Look) -> rune::TextStyle {
    let ui = look.kit.ty.ui;
    hinted(ui.lh((ui.size * LINE_EM).round()))
}
