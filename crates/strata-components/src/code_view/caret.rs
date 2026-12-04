// SPDX-License-Identifier: MIT

use rune::{Key, KeyEvent, Tx};
use unicode_segmentation::{GraphemeCursor, UnicodeSegmentation};

use super::state::CodeState;

/// Whether `ev` belongs to caret navigation or selection.
pub(super) fn handles_key(ev: &KeyEvent) -> bool {
    let m = ev.mods;
    if m.alt {
        return false;
    }
    let ctrl = m.ctrl || m.cmd;
    match ev.key {
        Key::Home | Key::End => true,
        Key::Left | Key::Right => m.shift || !ctrl,
        Key::Up | Key::Down => m.shift && !ctrl,
        _ => false,
    }
}

pub(super) fn on_key(st: &mut CodeState, ev: &KeyEvent, tx: &mut Tx) -> Option<bool> {
    let m = ev.mods;
    if m.alt {
        return None;
    }
    let ctrl = m.ctrl || m.cmd;
    match ev.key {
        Key::Home | Key::End => Some(home_or_end(st, ev.key == Key::End, (ctrl, m.shift), tx)),
        Key::Left | Key::Right if m.shift => {
            Some(step_horizontal(st, ev.key == Key::Right, ctrl, tx))
        }
        Key::Left | Key::Right if !ctrl => plain_horizontal(st, ev.key == Key::Right, tx),
        Key::Up | Key::Down if m.shift && !ctrl => Some(step_vertical(st, ev.key == Key::Down, tx)),
        _ => None,
    }
}

fn home_or_end(st: &mut CodeState, to_end: bool, (ctrl, shift): (bool, bool), tx: &mut Tx) -> bool {
    let text = st.text().clone();
    let (anchor, head) = st.caret_or_selection(tx.text_selection());
    let target = if ctrl {
        let p = st.position.clone();
        p.go_step(if to_end { f64::INFINITY } else { 0.0 }, tx);
        if to_end { text.len() } else { 0 }
    } else {
        let (start, end) = line_bounds(&text, head);
        if to_end { end } else { start }
    };
    let next_anchor = if shift { anchor } else { target };
    st.apply_caret(next_anchor, target, tx);
    true
}

fn step_horizontal(st: &mut CodeState, forward: bool, by_word: bool, tx: &mut Tx) -> bool {
    let text = st.text().clone();
    let (anchor, head) = st.caret_or_selection(tx.text_selection());
    let target = match (forward, by_word) {
        (true, false) => next_grapheme(&text, head),
        (false, false) => prev_grapheme(&text, head),
        (true, true) => next_word(&text, head),
        (false, true) => prev_word(&text, head),
    };
    st.apply_caret(anchor, target, tx);
    true
}

fn plain_horizontal(st: &mut CodeState, forward: bool, tx: &mut Tx) -> Option<bool> {
    if let Some((lo, hi)) = st.keyboard_selection() {
        let collapsed = if forward { hi } else { lo };
        st.apply_caret(collapsed, collapsed, tx);
        return Some(true);
    }
    if !forward {
        return None;
    }
    let (_, head) = st.caret()?;
    let next = next_grapheme(st.text(), head);
    st.apply_caret(next, next, tx);
    Some(true)
}

fn step_vertical(st: &mut CodeState, down: bool, tx: &mut Tx) -> bool {
    let text = st.text().clone();
    let (anchor, head) = st.caret_or_selection(tx.text_selection());
    let target = step_line(&text, head, down);
    st.apply_caret(anchor, target, tx);
    true
}

fn clamp_char_boundary(text: &str, at: usize) -> usize {
    let mut i = at.min(text.len());
    while i > 0 && !text.is_char_boundary(i) {
        i -= 1;
    }
    i
}

/// Snaps `at` down to the nearest extended grapheme cluster boundary `<= at`.
pub(crate) fn clamp_grapheme_boundary(text: &str, at: usize) -> usize {
    let clamped = clamp_char_boundary(text, at);
    if clamped == 0 || clamped >= text.len() {
        return clamped;
    }
    let mut cursor = GraphemeCursor::new(clamped, text.len(), true);
    if cursor.is_boundary(text, 0).unwrap_or(false) {
        return clamped;
    }
    cursor.prev_boundary(text, 0).ok().flatten().unwrap_or(0)
}

/// Snaps `at` up to the nearest extended grapheme cluster boundary `>= at`.
fn ceil_grapheme_boundary(text: &str, at: usize) -> usize {
    let capped = at.min(text.len());
    if capped == 0 || capped == text.len() {
        return capped;
    }
    let clamped = clamp_char_boundary(text, capped);
    let mut cursor = GraphemeCursor::new(clamped, text.len(), true);
    if clamped == capped && cursor.is_boundary(text, 0).unwrap_or(false) {
        return clamped;
    }
    cursor
        .next_boundary(text, 0)
        .ok()
        .flatten()
        .unwrap_or(text.len())
}

pub(crate) fn prev_grapheme(text: &str, at: usize) -> usize {
    let capped = at.min(text.len());
    if capped == 0 {
        return 0;
    }
    let floor = clamp_grapheme_boundary(text, capped);
    if floor < capped {
        return floor;
    }
    let mut cursor = GraphemeCursor::new(floor, text.len(), true);
    cursor.prev_boundary(text, 0).ok().flatten().unwrap_or(0)
}

pub(crate) fn next_grapheme(text: &str, at: usize) -> usize {
    let capped = at.min(text.len());
    if capped >= text.len() {
        return text.len();
    }
    let ceil = ceil_grapheme_boundary(text, capped);
    if ceil > capped {
        return ceil;
    }
    let mut cursor = GraphemeCursor::new(ceil, text.len(), true);
    cursor
        .next_boundary(text, 0)
        .ok()
        .flatten()
        .unwrap_or(text.len())
}

fn is_word_grapheme(g: &str) -> bool {
    g.chars().any(|ch| ch.is_alphanumeric() || ch == '_')
}

pub(crate) fn prev_word(text: &str, at: usize) -> usize {
    let mut i = ceil_grapheme_boundary(text, at);
    while i > 0 {
        let prev = prev_grapheme(text, i);
        let is_word = is_word_grapheme(&text[prev..i]);
        i = prev;
        if is_word {
            break;
        }
    }
    while i > 0 {
        let prev = prev_grapheme(text, i);
        if !is_word_grapheme(&text[prev..i]) {
            break;
        }
        i = prev;
    }
    i
}

pub(crate) fn next_word(text: &str, at: usize) -> usize {
    let mut i = clamp_grapheme_boundary(text, at);
    while i < text.len() {
        let next = next_grapheme(text, i);
        let is_word = is_word_grapheme(&text[i..next]);
        i = next;
        if is_word {
            break;
        }
    }
    while i < text.len() {
        let next = next_grapheme(text, i);
        if !is_word_grapheme(&text[i..next]) {
            break;
        }
        i = next;
    }
    i
}

pub(crate) fn line_bounds(text: &str, at: usize) -> (usize, usize) {
    let clamped = clamp_grapheme_boundary(text, at);
    let start = text[..clamped].rfind('\n').map_or(0, |i| i + 1);
    let nl = text[clamped..]
        .find('\n')
        .map_or(text.len(), |i| clamped + i);
    let end = if nl > start && text.as_bytes().get(nl - 1) == Some(&b'\r') {
        nl - 1
    } else {
        nl
    };
    (start, end)
}

pub(crate) fn step_line(text: &str, at: usize, down: bool) -> usize {
    let (start, end) = line_bounds(text, at);
    let clamped = clamp_grapheme_boundary(text, at).min(end);
    let col = text[start..clamped].graphemes(true).count();
    let target_line_start = if down {
        let Some(nl) = text[end..].find('\n') else {
            return text.len();
        };
        end + nl + 1
    } else {
        if start == 0 {
            return 0;
        }
        let prev_pos = start - 1;
        let prev_at = if prev_pos > 0 && text.as_bytes().get(prev_pos - 1) == Some(&b'\r') {
            prev_pos - 1
        } else {
            prev_pos
        };
        line_bounds(text, prev_at).0
    };
    let (_, target_end) = line_bounds(text, target_line_start);
    let slice = &text[target_line_start..target_end];
    slice
        .grapheme_indices(true)
        .nth(col)
        .map_or(target_end, |(idx, _)| target_line_start + idx)
}
