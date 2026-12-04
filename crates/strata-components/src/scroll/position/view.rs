// SPDX-License-Identifier: MIT

use std::rc::Rc;

use rune::{
    Color, Cursor, Cx, El, Key, KeyEvent, Live, Orientation, PointerButton, Spring, Tx, col, el,
};

use super::{Position, PositionKeys};
use crate::dialog::FOCUS_RING_WIDTH;
use crate::scroll::BarLook;
use crate::scroll::bar::TINT;

/// Configuration updated on every build for a view's [`Position`] controller.
pub(crate) struct PositionConfig<'a> {
    pub key: &'a str,
    pub keys: PositionKeys,
    pub rows: usize,
    pub look: BarLook,
}

/// Visual and accessibility parameters for a non-overlaying document-position scrollbar.
pub(crate) struct PositionBarSpec<'a> {
    pub key: &'a str,
    pub scroll_key: &'a str,
    pub label: String,
    pub value: String,
    pub rows: usize,
    pub look: BarLook,
    pub focus: Color,
}

pub(crate) fn configure_position_bar<S: 'static>(
    pos: &Position,
    cx: &mut Cx<S>,
    spec: PositionConfig<'_>,
) {
    if cx
        .layout_with(&format!("{}-position", spec.key), |_| ())
        .is_none()
    {
        pos.end_drag();
    }
    pos.configure(spec.keys, spec.rows, spec.look);
}

/// Reserves the resting track width beside a virtualized document viewport so the pinned
/// [`position_bar`] does not cover content at rest while expanding leftward over the viewport
/// edge on hover.
pub(crate) fn position_slot(look: BarLook) -> El {
    el().w(look.thickness).h_full().a11y_hidden().inert()
}

/// Focusable vertical scrollbar pinned to the right edge of a virtualized document viewport.
/// Pair with [`position_slot`] in the viewport row so resting content never sits under the bar.
pub(crate) fn position_bar<S: 'static>(
    s: &S,
    spec: PositionBarSpec<'_>,
    get_pos: impl Fn(&S) -> Position + 'static,
) -> El {
    let get_pos = Rc::new(get_pos);
    let pos = get_pos(s);
    let max = (spec.rows as f64 - pos.span()).max(0.0).round();
    let said = pos.start().round().min(max);
    pos.said(said, max);
    let look = spec.look;
    let bar_key = format!("{}-position", spec.key);
    let trough = position_trough(&pos, &bar_key, look, spec.focus);
    let (hover, drag, track) = (pos.clone(), pos.clone(), pos.clone());
    let step_pos = get_pos.clone();
    let limit_pos = get_pos.clone();
    let set_pos = get_pos.clone();
    col()
        .key(bar_key)
        .pin(None, Some(0.0), Some(0.0), Some(0.0))
        .w(look.expanded_thickness())
        .instant_changes()
        .role("scrollbar")
        .orientation(Orientation::Vertical)
        .controls(spec.scroll_key)
        .label(spec.label)
        .a11y_value(spec.value)
        .range_value(said, 0.0, max)
        .range_step(1.0)
        .no_focus_ring()
        .cursor(Cursor::Default)
        .wheel_scrolls(spec.scroll_key.to_owned())
        .on_step(move |s: &mut S, d, tx| {
            step_pos(s).step_said(f64::from(d), tx);
        })
        .on_step_limit(move |s: &mut S, end, tx| {
            limit_pos(s).go_step(if end { f64::INFINITY } else { 0.0 }, tx);
        })
        .on_set_value(move |s: &mut S, value, tx| {
            set_pos(s).set_said_value(value, tx);
        })
        .on_key(move |s: &mut S, ev: &KeyEvent, tx: &mut Tx| {
            key_on_position_bar(&get_pos(s), ev, tx)
        })
        .keeps_text_selection()
        .pointer_buttons([PointerButton::Primary])
        .on_secondary_press(|_: &mut S, _, tx: &mut Tx| tx.live_only())
        .on_layout_tx(move |_: &mut S, rect, tx: &mut Tx| {
            tx.live_only();
            track.track(rect[3]);
        })
        .on_hover_change_any(move |inside, tx| {
            tx.live_only();
            hover.hover(inside);
        })
        .on_drag_any(move |d, tx| {
            tx.live_only();
            drag.drag(d.phase, d.y, tx);
        })
        .child(trough)
}

fn position_trough(pos: &Position, bar_key: &str, look: BarLook, focus: Color) -> El {
    let tint = if look.animations { TINT } else { Spring::NONE };
    let expandable = look.expanded_thickness() > look.thickness;
    let bind_rect = |live: &Live<[f32; 4]>| {
        if look.animations && expandable {
            live.smooth(tint)
        } else {
            live.into()
        }
    };
    let thumb = col()
        .key("thumb")
        .absolute(0.0, 0.0)
        .live_rect(bind_rect(pos.thumb_live()))
        .radius(look.thumb_radius)
        .fill(look.thumb);
    col()
        .key("trough")
        .absolute(0.0, 0.0)
        .live_rect(bind_rect(pos.trough_live()))
        .radius(look.trough_radius)
        .live_fill(pos.fill_live().smooth(tint))
        .focus_ring_for(bar_key, FOCUS_RING_WIDTH, 0.0, focus)
        .child(thumb)
}

fn key_on_position_bar(pos: &Position, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let m = ev.mods;
    if m.ctrl || m.cmd || m.alt || m.shift {
        return false;
    }
    let span = pos.span();
    let (line, page) = if span > 0.0 && span < 1.0 {
        ((span * 0.25).max(0.05), span.max(0.1))
    } else {
        (1.0, span.floor().max(1.0))
    };
    let rows = match ev.key {
        Key::Up => -line,
        Key::Down => line,
        Key::PageUp => -page,
        Key::PageDown => page,
        Key::Home => {
            pos.go_step(0.0, tx);
            return true;
        }
        Key::End => {
            pos.go_step(f64::INFINITY, tx);
            return true;
        }
        _ => return false,
    };
    pos.step(rows, tx);
    true
}
