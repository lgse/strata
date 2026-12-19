// SPDX-License-Identifier: MIT

use std::rc::Rc;

use rune::{Align, Cursor, El, Key, KeyEvent, PointerPress, Tx, WheelEvent, el, icon, row, text};
use strata_kit::icons::IconName;
use strata_kit::look::Look;

use super::state::NumberFieldState;
use crate::contract::Point;
use crate::controls::slider::takes_wheel;
use crate::controls::text_field::text_input;

type Get<S> = Rc<dyn Fn(&S) -> &NumberFieldState>;
type GetMut<S> = Rc<dyn Fn(&mut S) -> &mut NumberFieldState>;
type Report<S> = Rc<dyn Fn(&mut S, f64, &mut Tx)>;
type Menu<S> = Rc<dyn Fn(&mut S, Point, &mut Tx) -> bool>;
/// Reports a step's or commit's new value, when it moved.
type Tell<S> = Rc<dyn Fn(&mut S, Option<f64>, &mut Tx)>;

pub struct NumberField<S> {
    key: String,
    get: Get<S>,
    get_mut: GetMut<S>,
    label: Option<String>,
    disabled: bool,
    steppers: bool,
    report: Option<Report<S>>,
    menu: Option<Menu<S>>,
}

impl<S: 'static> NumberField<S> {
    pub fn new(
        key: impl Into<String>,
        get: fn(&S) -> &NumberFieldState,
        get_mut: fn(&mut S) -> &mut NumberFieldState,
    ) -> Self {
        Self::new_with(key, get, get_mut)
    }

    /// Creates a number field backed by dynamic capturing state accessors (e.g. keyed map entries).
    pub fn new_with(
        key: impl Into<String>,
        get: impl Fn(&S) -> &NumberFieldState + 'static,
        get_mut: impl Fn(&mut S) -> &mut NumberFieldState + 'static,
    ) -> Self {
        NumberField {
            key: key.into(),
            get: Rc::new(get),
            get_mut: Rc::new(get_mut),
            label: None,
            disabled: false,
            steppers: true,
            report: None,
            menu: None,
        }
    }

    /// The spin button's key.
    pub fn key(&self) -> &str {
        &self.key
    }

    /// The accessible name, of the spin button and its text field.
    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// A field that can't be used now: dimmed, out of the focus order, and deaf to input.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Whether to show the `-` and `+` stepper buttons beside the text input.
    pub fn steppers(mut self, show: bool) -> Self {
        self.steppers = show;
        self
    }

    /// Hears each committed value that differs from the one before.
    pub fn on_change(mut self, f: impl Fn(&mut S, f64, &mut Tx) + 'static) -> Self {
        self.report = Some(Rc::new(f));
        self
    }

    pub fn on_menu(mut self, f: impl Fn(&mut S, Point, &mut Tx) -> bool + 'static) -> Self {
        self.menu = Some(Rc::new(f));
        self
    }

    pub fn poll(&self, s: &mut S, tx: &mut Tx) -> bool {
        let Some(moved) = (self.get_mut)(s).blurred() else {
            return false;
        };
        if let (Some(v), Some(f)) = (moved, &self.report) {
            f(s, v, tx);
        }
        true
    }

    pub fn build(self, s: &S, look: &Look) -> El {
        let st = (self.get)(s);
        let k = &look.kit;
        let c = &k.c;
        let range = st.range();
        let font = k.ty.ui_compact;
        let height = field_height(look);
        let focused = st.edit.focused && !self.disabled;
        let invalid = st.invalid() && !self.disabled;
        let ink = if invalid && k.invalid_text {
            c.danger.fg
        } else {
            c.text_base
        };
        // Wide enough for either end, so the box doesn't change width as the value does.
        let digits = [range.format(range.min()), range.format(range.max())]
            .iter()
            .map(|t| rune::text::advance(t, font))
            .fold(0.0f32, f32::max);
        let get_mut = Rc::clone(&self.get_mut);
        let report = self.report.clone();
        let tell: Tell<S> = Rc::new(move |s: &mut S, moved: Option<f64>, tx: &mut Tx| {
            if let (Some(v), Some(f)) = (moved, &report) {
                f(s, v, tx);
            }
        });

        let mut field = text_input(&st.edit, font)
            .single_line()
            .key(format!("{}-input", self.key))
            .w((digits.ceil() + look.space.xs).max(28.0))
            .align(Align::Center)
            .color(ink)
            .caret(ink, k.selection())
            .spellcheck(false)
            .invalid(invalid);
        if let Some(l) = &self.label {
            field = field.label(l.clone());
        }
        if self.disabled {
            // A field without `on_edit` takes neither the keyboard nor a press.
            field = field.disabled(true);
        } else {
            let t = tell.clone();
            let gm_edit = Rc::clone(&get_mut);
            let gm_change = Rc::clone(&get_mut);
            let gm_key = Rc::clone(&get_mut);
            field = field
                .on_edit(move |s: &mut S| &mut gm_edit(s).edit)
                .on_input_change(move |s: &mut S, _: &mut Tx| gm_change(s).edited())
                .on_input_key(move |s: &mut S, e: &KeyEvent, tx: &mut Tx| {
                    let Some(moved) = key_step(gm_key(s), e) else {
                        return false;
                    };
                    t(s, moved, tx);
                    true
                });
            if let Some(menu) = &self.menu {
                let menu = menu.clone();
                let gm_menu = Rc::clone(&get_mut);
                field = field.on_secondary_press(move |s: &mut S, p: PointerPress, tx: &mut Tx| {
                    if menu(s, Point::new(p.x, p.y), tx) {
                        gm_menu(s).hold(true);
                    }
                });
            }
        }

        let mut value = row()
            .min_w(40.0)
            .px(look.space.sm)
            .gap(look.space.xxs)
            .center()
            .child(field);
        if !st.unit().is_empty() {
            value = value.child(
                text(st.unit().to_owned())
                    .font(font)
                    .color(c.text_muted)
                    .a11y_hidden(),
            );
        }
        let at_min = st.value() <= range.min();
        let at_max = st.value() >= range.max();
        let border_color = if self.disabled {
            c.border_disabled
        } else if invalid {
            c.danger.fg
        } else if focused {
            c.border_focus
        } else {
            c.border_strong
        };
        // The steppers sit inside the text box frame, so a press on one leaves the keyboard
        // in the field (Rune keeps focus for a press inside a `textbox`, probe P2b).
        let mut frame = row()
            .role("textbox")
            .h(height)
            .items_center()
            .children(
                self.steppers
                    .then(|| self.stepper(look, false, at_min, tell.clone())),
            )
            .child(value)
            .children(
                self.steppers
                    .then(|| self.stepper(look, true, at_max, tell.clone())),
            )
            .radius(look.round(8.0))
            .fill(if self.disabled {
                c.surface_disabled
            } else {
                look.fill.muted
            })
            .border(1.0, border_color)
            .token_motion(k.motion.control);
        frame = if self.disabled {
            frame.layer_opacity(0.45)
        } else if invalid {
            frame.outline(2.0, -2.0, c.danger.fg)
        } else if focused {
            frame.outline(2.0, -2.0, c.border_focus)
        } else {
            // GTK lights the whole spin button's border, steppers included.
            frame.hover_border(c.border_active)
        };

        let mut spin = el()
            .key(self.key.clone())
            .role("spinbutton")
            .range_value(st.value(), range.min(), range.max())
            .range_step(range.step())
            .a11y_value(st.value_text())
            .invalid(invalid)
            .child(frame);
        if let Some(l) = &self.label {
            spin = spin.label(l.clone());
        }
        if self.disabled {
            return spin.disabled(true);
        }
        let t = tell.clone();
        let gm_step = Rc::clone(&get_mut);
        spin.on_step(move |s: &mut S, steps: i32, tx: &mut Tx| {
            let moved = gm_step(s).step(steps);
            t(s, moved, tx);
        })
        // `on_step` makes it focusable: the keyboard belongs to the field inside.
        .focusable(false)
        .on_wheel(move |s: &mut S, w: WheelEvent, tx: &mut Tx| {
            if !takes_wheel(&w) {
                return false;
            }
            let moved = get_mut(s).wheel(w.dy, w.precise);
            tell(s, moved, tx);
            true
        })
    }

    fn stepper(&self, look: &Look, up: bool, at_end: bool, tell: Tell<S>) -> El {
        let k = &look.kit;
        let height = field_height(look);
        let width = height.max(32.0);
        let glyph = look.icon(if up { IconName::Plus } else { IconName::Minus });
        let off = self.disabled || at_end;
        let divider = if self.disabled {
            k.c.border_disabled
        } else {
            k.c.border_strong
        };
        let sides = if up {
            [0.0, 0.0, 0.0, 1.0]
        } else {
            [0.0, 1.0, 0.0, 0.0]
        };
        let mut b = el()
            .key(format!(
                "{}-{}",
                self.key,
                if up { "increase" } else { "decrease" }
            ))
            .role("button")
            .w(width)
            .h(height - 2.0)
            .border_sides(sides, divider)
            .center()
            .child(icon(glyph, look.icon_size.md).color(if off {
                k.c.icon_faint
            } else {
                k.c.icon_accent
            }))
            .a11y_hidden();
        if off {
            return b;
        }
        let get_mut = Rc::clone(&self.get_mut);
        b = b
            .cursor(Cursor::Pointer)
            .hit()
            .hover_passes_below()
            .on_press(move |s: &mut S, tx: &mut Tx| {
                let moved = get_mut(s).step(if up { 1 } else { -1 });
                tell(s, moved, tx);
            })
            .focusable(false);
        b
    }
}

fn field_height(look: &Look) -> f32 {
    (look.frame.control + look.space.md).max(32.0)
}

pub(crate) fn key_step(st: &mut NumberFieldState, e: &KeyEvent) -> Option<Option<f64>> {
    let m = e.mods;
    if m.shift || m.alt || m.logo {
        return None;
    }
    let page = st.range().page_steps();
    if m.ctrl {
        return match e.key {
            Key::Home | Key::PageDown => Some(st.jump_to_end(false)),
            Key::End | Key::PageUp => Some(st.jump_to_end(true)),
            _ => None,
        };
    }
    if m.cmd {
        return None;
    }
    match e.key {
        Key::Enter => Some(st.commit_text()),
        Key::Up => Some(st.step(1)),
        Key::Down => Some(st.step(-1)),
        Key::PageUp => Some(st.step(page)),
        Key::PageDown => Some(st.step(-page)),
        _ => None,
    }
}
