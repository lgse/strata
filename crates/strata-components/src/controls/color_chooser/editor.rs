// SPDX-License-Identifier: MIT

//! The editor page: GTK's sample and hex entry over a vertical hue scale beside the
//! value/saturation plane.

use std::f32::consts::{FRAC_PI_2, PI};

use rune::{Color, Cursor, Drag, El, Key, KeyEvent, Tx, col, el, row};
use strata_kit::look::Look;

use super::super::color_picker::{Hsv, Srgba};
use super::palette::is_light;
use super::state::ColorChooserState;
use super::view::{ColorChooser, pill};
use crate::controls::text_field::text_input;
use crate::dialog::form::{self, EntryState};

const PLANE: f32 = 300.0;
const HUE_W: f32 = 18.0;
const KNOB: f32 = 18.0;
const KNOB_BORDER: f32 = 2.0;
const KNOB_OPACITY: f32 = 0.8;
const GAP: f32 = 12.0;
const SAMPLE: [f32; 2] = [155.0, 36.0];
const SAMPLE_MARGIN: f32 = 3.0;
const ENTRY_W: f32 = 126.0;
/// GTK's crosshair: a 1 px line at 60 % that lands across two pixels.
const LINE: f32 = 2.0;
const LINE_ALPHA: f32 = 0.3;

fn percent(x: f32) -> u32 {
    (x.clamp(0.0, 1.0) * 100.0).round() as u32
}

fn hue_stops() -> [(f32, Color); 7] {
    let at = |i: u8| {
        let c = Hsv {
            h: f32::from(i) * 60.0,
            s: 1.0,
            v: 1.0,
            a: 1.0,
        };
        (f32::from(i) / 6.0, c.to_srgba().to_color())
    };
    [at(0), at(1), at(2), at(3), at(4), at(5), at(6)]
}

impl<S: 'static> ColorChooser<S> {
    pub(super) fn editor(&self, st: &ColorChooserState, look: &Look) -> El {
        let top = row()
            .gap(GAP)
            .child(el().w(HUE_W))
            .child(self.sample(look, st.value()))
            .child(self.hex_entry(st, look));
        let bottom = row()
            .gap(GAP)
            .child(self.hue(st, look))
            .child(self.plane(st, look));
        col()
            .key(self.key.clone())
            .role("group")
            .w_full()
            .items_center()
            .child(col().gap(GAP).child(top).child(bottom))
    }

    fn sample(&self, look: &Look, color: Srgba) -> El {
        el().w(PLANE - GAP - ENTRY_W)
            .padding(SAMPLE_MARGIN)
            .child(pill(look, SAMPLE, color.to_color()).a11y_hidden())
    }

    fn hex_entry(&self, st: &ColorChooserState, look: &Look) -> El {
        let get_mut = self.get_mut;
        let ink = look.kit.c.text_base;
        let input = text_input(&st.edit, form::entry_font(look))
            .single_line()
            .key(self.hex_key())
            .label(self.words.hex.as_ref())
            .color(ink)
            .caret(look.kit.c.bg_accent, look.kit.c.bg_accent)
            .selection_style(form::entry_selection(look))
            .spellcheck(false)
            .grow(1.0)
            .shrink()
            .min_w(0.0)
            .on_edit(move |s: &mut S| &mut get_mut(s).edit)
            .on_input_change(move |s: &mut S, _: &mut Tx| get_mut(s).edited());
        let state = EntryState {
            focused: st.edit.focused,
            ..EntryState::default()
        };
        let frame = form::entry_frame(look, row().items_center().min_w(0.0).child(input), state);
        row().w(ENTRY_W).child(frame)
    }

    fn hue(&self, st: &ColorChooserState, look: &Look) -> El {
        let c = &look.kit.c;
        let hsv = st.hsv();
        let deg = hsv.h.round().clamp(0.0, 360.0) as u32;
        let top = (hsv.h / 360.0).clamp(0.0, 1.0) * (PLANE - KNOB);
        let knob = el()
            .pin(Some(0.0), Some(top), None, None)
            .size(KNOB, KNOB)
            .radius(KNOB / 2.0)
            .fill(c.layer_01)
            .border(KNOB_BORDER, c.bg_accent)
            .opacity(KNOB_OPACITY)
            .a11y_hidden();
        let get_mut = self.get_mut;
        el().key(format!("{}-hue", self.key))
            .role("slider")
            .label(self.words.hue.as_ref())
            .range_value(f64::from(deg), 0.0, 360.0)
            .range_step(1.0)
            .a11y_value((self.words.hue_value)(deg))
            .size(HUE_W, PLANE)
            .radius(HUE_W / 2.0)
            .linear_gradient(PI, hue_stops())
            .focusable(true)
            .focus_ring(2.0, 1.0, c.bg_accent)
            .cursor(Cursor::Pointer)
            .child(knob)
            .on_drag(move |s: &mut S, d: &mut Drag, tx: &mut Tx| {
                tx.instant();
                get_mut(s).hue_at((d.y - KNOB / 2.0) / (PLANE - KNOB));
            })
            .on_step(move |s: &mut S, steps: i32, tx: &mut Tx| {
                tx.instant();
                get_mut(s).hue_step(steps);
            })
    }

    fn plane(&self, st: &ColorChooserState, look: &Look) -> El {
        let hsv = st.hsv();
        let get_mut = self.get_mut;
        let layer = || {
            el().pin(Some(0.0), Some(0.0), None, None)
                .size(PLANE, PLANE)
        };
        el().key(format!("{}-plane", self.key))
            .role("slider")
            .label(self.words.plane.as_ref())
            .a11y_value((self.words.plane_value)(percent(hsv.s), percent(hsv.v)))
            .size(PLANE, PLANE)
            .fill(hsv.pure_hue().to_color())
            .clip_rounded(0.0)
            .child(layer().gradient(Color::WHITE.alpha(0.0), Color::WHITE))
            .child(layer().linear_gradient(
                FRAC_PI_2,
                [(0.0, Color::BLACK), (1.0, Color::BLACK.alpha(0.0))],
            ))
            .children(crosshair(st))
            .focusable(true)
            .focus_ring(2.0, 2.0, look.kit.c.bg_accent)
            .cursor(Cursor::Crosshair)
            .on_drag(move |s: &mut S, d: &mut Drag, tx: &mut Tx| {
                tx.instant();
                get_mut(s).plane_at(d.x / PLANE, d.y / PLANE);
            })
            .on_key(move |s: &mut S, e: &KeyEvent, tx: &mut Tx| plane_key(get_mut(s), e, tx))
    }
}

/// Arrows walk the plane a percent at a time, ten with Alt: value across, saturation up.
fn plane_key(st: &mut ColorChooserState, e: &KeyEvent, tx: &mut Tx) -> bool {
    let mods = e.mods;
    if mods.shift || mods.ctrl || mods.cmd || mods.logo {
        return false;
    }
    let n = if mods.alt { 10 } else { 1 };
    let (dv, ds) = match e.key {
        Key::Left => (-n, 0),
        Key::Right => (n, 0),
        Key::Up => (0, n),
        Key::Down => (0, -n),
        _ => return false,
    };
    tx.instant();
    st.plane_step(dv, ds);
    true
}

fn crosshair(st: &ColorChooserState) -> [El; 2] {
    let hsv = st.hsv();
    let ink = if is_light(st.value()) {
        Color::BLACK
    } else {
        Color::WHITE
    }
    .alpha(LINE_ALPHA);
    let at = |f: f32| ((f.clamp(0.0, 1.0) * PLANE).round() - LINE / 2.0).clamp(0.0, PLANE - LINE);
    let x = at(hsv.v);
    let y = at(1.0 - hsv.s);
    [
        el().pin(Some(x), Some(0.0), None, None)
            .size(LINE, PLANE)
            .fill(ink)
            .a11y_hidden(),
        el().pin(Some(0.0), Some(y), None, None)
            .size(PLANE, LINE)
            .fill(ink)
            .a11y_hidden(),
    ]
}
