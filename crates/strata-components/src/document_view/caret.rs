// SPDX-License-Identifier: MIT

use std::ops::Range;

use rune::{Key, KeyEvent, Tx};
use unicode_segmentation::{GraphemeCursor, UnicodeSegmentation};

use super::model::UnitKind;
use super::state::{Content, DocumentState, searchable};

/// A caret or selection endpoint inside a [`Document`](super::Document).
///
/// For text units (`Heading`, `Paragraph`, `ListItem`, `ListChild`, `Quote`, `Code`),
/// `offset` is a UTF-8 byte offset within the unit's shown text.
/// For table units, `offset` is `0` (before the table) or `1` (after the table).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct DocPos {
    pub unit: usize,
    pub offset: usize,
}

impl DocPos {
    pub const fn new(unit: usize, offset: usize) -> Self {
        Self { unit, offset }
    }
}

/// Whether `ev` belongs to keyboard caret navigation or selection.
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

pub(super) fn on_key(st: &mut DocumentState, ev: &KeyEvent, tx: &mut Tx) -> Option<bool> {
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

pub(crate) fn is_text_unit(content: &Content, unit: usize) -> bool {
    content
        .doc
        .units
        .get(unit)
        .is_some_and(|u| searchable(&u.kind) && !u.text.is_empty())
}

pub(crate) fn is_table_unit(content: &Content, unit: usize) -> bool {
    matches!(
        content.doc.units.get(unit).map(|u| &u.kind),
        Some(UnitKind::Table { .. })
    ) && super::copy::first_table_cell(content, unit).is_some()
}

pub(crate) fn unit_len(content: &Content, unit: usize) -> usize {
    if is_text_unit(content, unit) {
        content.shown(unit).0.len()
    } else if is_table_unit(content, unit) {
        1
    } else {
        0
    }
}

pub(crate) fn doc_bounds(content: &Content) -> Option<(DocPos, DocPos)> {
    let n = content.doc.units.len();
    let first = (0..n).find(|&i| unit_len(content, i) > 0)?;
    let last = (0..n).rev().find(|&i| unit_len(content, i) > 0)?;
    let last_end = skip_hidden_backward(content, last, unit_len(content, last));
    Some((DocPos::new(first, 0), DocPos::new(last, last_end)))
}

pub(crate) fn clamp_pos(content: &Content, pos: DocPos) -> Option<DocPos> {
    if pos.unit >= content.doc.units.len() {
        return None;
    }
    let len = unit_len(content, pos.unit);
    if len == 0 {
        return None;
    }
    let offset = if is_text_unit(content, pos.unit) {
        let clamped = clamp_char_boundary(content.shown(pos.unit).0, pos.offset);
        skip_hidden_backward(content, pos.unit, clamped)
    } else {
        pos.offset.min(1)
    };
    Some(DocPos::new(pos.unit, offset))
}

pub(crate) fn is_table_selected(lo: DocPos, hi: DocPos, unit: usize) -> bool {
    if unit < lo.unit || unit > hi.unit {
        return false;
    }
    let start = if unit == lo.unit { lo.offset } else { 0 };
    let end = if unit == hi.unit { hi.offset } else { 1 };
    start < end
}

pub(crate) fn unit_local_range(
    content: &Content,
    lo: DocPos,
    hi: DocPos,
    unit: usize,
) -> Option<Range<usize>> {
    if unit < lo.unit || unit > hi.unit || !is_text_unit(content, unit) {
        return None;
    }
    let text = content.shown(unit).0;
    let len = skip_hidden_backward(content, unit, text.len());
    let start = if unit == lo.unit {
        skip_hidden_backward(content, unit, clamp_char_boundary(text, lo.offset))
    } else {
        0
    };
    let end = if unit == hi.unit {
        skip_hidden_backward(content, unit, clamp_char_boundary(text, hi.offset))
    } else {
        len
    };
    (start < end).then_some(start..end)
}

fn next_selectable_unit(content: &Content, after: usize) -> Option<usize> {
    (after + 1..content.doc.units.len()).find(|&i| unit_len(content, i) > 0)
}

fn prev_selectable_unit(content: &Content, before: usize) -> Option<usize> {
    (0..before).rev().find(|&i| unit_len(content, i) > 0)
}

fn home_or_end(
    st: &mut DocumentState,
    to_end: bool,
    (ctrl, shift): (bool, bool),
    tx: &mut Tx,
) -> bool {
    if ctrl {
        st.scroll_to_edge(to_end, tx);
    }
    let content = st.content();
    let Some((doc_start, doc_end)) = doc_bounds(&content) else {
        return true;
    };
    let (anchor, head) = st
        .caret_or_selection(tx.text_selection())
        .unwrap_or((doc_start, doc_start));
    let target = if ctrl {
        if to_end { doc_end } else { doc_start }
    } else {
        line_edge(&content, head, to_end)
    };
    let next_anchor = if shift { anchor } else { target };
    st.apply_caret(next_anchor, target, tx);
    if !ctrl {
        reveal_unit(st, target.unit, tx);
    }
    true
}

fn line_edge(content: &Content, pos: DocPos, to_end: bool) -> DocPos {
    if is_table_unit(content, pos.unit) {
        return DocPos::new(pos.unit, usize::from(to_end));
    }
    if !is_text_unit(content, pos.unit) {
        return pos;
    }
    let text = content.shown(pos.unit).0;
    let (start, end) = line_bounds(text, pos.offset);
    let offset = if to_end {
        skip_hidden_backward(content, pos.unit, end)
    } else {
        start
    };
    DocPos::new(pos.unit, offset)
}

fn step_horizontal(st: &mut DocumentState, forward: bool, by_word: bool, tx: &mut Tx) -> bool {
    let content = st.content();
    let Some((anchor, head)) = st.caret_or_selection(tx.text_selection()) else {
        return true;
    };
    let target = if by_word {
        step_word(&content, head, forward)
    } else {
        step_grapheme(&content, head, forward)
    };
    st.apply_caret(anchor, target, tx);
    reveal_unit(st, target.unit, tx);
    true
}

fn plain_horizontal(st: &mut DocumentState, forward: bool, tx: &mut Tx) -> Option<bool> {
    if let Some((anchor, head)) = st.active_selection(tx.text_selection()) {
        let collapsed = if forward {
            anchor.max(head)
        } else {
            anchor.min(head)
        };
        st.apply_caret(collapsed, collapsed, tx);
        reveal_unit(st, collapsed.unit, tx);
        return Some(true);
    }
    if !forward {
        return None;
    }
    let (_, head) = st.caret()?;
    let content = st.content();
    let next = step_grapheme(&content, head, true);
    st.apply_caret(next, next, tx);
    reveal_unit(st, next.unit, tx);
    Some(true)
}

fn step_vertical(st: &mut DocumentState, down: bool, tx: &mut Tx) -> bool {
    let content = st.content();
    let Some((anchor, head)) = st.caret_or_selection(tx.text_selection()) else {
        return true;
    };
    let target = move_line(&content, head, down);
    st.apply_caret(anchor, target, tx);
    reveal_unit(st, target.unit, tx);
    true
}

fn reveal_unit(st: &DocumentState, unit: usize, tx: &mut Tx) {
    tx.scroll_into_view_in(st.scroll_key(), st.row_key(unit));
}

fn step_grapheme(content: &Content, pos: DocPos, forward: bool) -> DocPos {
    if forward {
        step_grapheme_forward(content, pos)
    } else {
        step_grapheme_backward(content, pos)
    }
}

fn step_grapheme_forward(content: &Content, pos: DocPos) -> DocPos {
    if is_table_unit(content, pos.unit) {
        if pos.offset == 0 {
            return DocPos::new(pos.unit, 1);
        }
        return enter_next_unit_forward(content, pos);
    }
    if is_text_unit(content, pos.unit) {
        let text = content.shown(pos.unit).0;
        let at = skip_hidden_forward(content, pos.unit, pos.offset);
        if at < text.len() {
            return DocPos::new(pos.unit, next_grapheme(text, at));
        }
    }
    enter_next_unit_forward(content, pos)
}

fn enter_next_unit_forward(content: &Content, pos: DocPos) -> DocPos {
    let Some(next_u) = next_selectable_unit(content, pos.unit) else {
        return pos;
    };
    if is_table_unit(content, next_u) {
        return DocPos::new(next_u, 1);
    }
    let text = content.shown(next_u).0;
    let at = skip_hidden_forward(content, next_u, 0);
    DocPos::new(next_u, next_grapheme(text, at))
}

fn step_grapheme_backward(content: &Content, pos: DocPos) -> DocPos {
    if is_table_unit(content, pos.unit) {
        if pos.offset > 0 {
            return DocPos::new(pos.unit, 0);
        }
        return enter_prev_unit_backward(content, pos);
    }
    if is_text_unit(content, pos.unit) {
        let text = content.shown(pos.unit).0;
        let at = skip_hidden_backward(content, pos.unit, pos.offset);
        if at > 0 {
            let prev = skip_hidden_backward(content, pos.unit, prev_grapheme(text, at));
            return DocPos::new(pos.unit, prev);
        }
    }
    enter_prev_unit_backward(content, pos)
}

fn enter_prev_unit_backward(content: &Content, pos: DocPos) -> DocPos {
    let Some(prev_u) = prev_selectable_unit(content, pos.unit) else {
        return pos;
    };
    if is_table_unit(content, prev_u) {
        return DocPos::new(prev_u, 0);
    }
    let text = content.shown(prev_u).0;
    let at = skip_hidden_backward(content, prev_u, text.len());
    let prev = skip_hidden_backward(content, prev_u, prev_grapheme(text, at));
    DocPos::new(prev_u, prev)
}

fn step_word(content: &Content, pos: DocPos, forward: bool) -> DocPos {
    if forward {
        step_word_forward(content, pos)
    } else {
        step_word_backward(content, pos)
    }
}

fn step_word_forward(content: &Content, pos: DocPos) -> DocPos {
    if is_table_unit(content, pos.unit) {
        if pos.offset == 0 {
            return DocPos::new(pos.unit, 1);
        }
    } else if is_text_unit(content, pos.unit) {
        let text = content.shown(pos.unit).0;
        let at = skip_hidden_forward(content, pos.unit, pos.offset);
        if at < text.len() {
            let next = skip_hidden_backward(content, pos.unit, next_word_in_text(text, at));
            return DocPos::new(pos.unit, next);
        }
    }
    let Some(next_u) = next_selectable_unit(content, pos.unit) else {
        return pos;
    };
    step_word_forward(content, DocPos::new(next_u, 0))
}

fn step_word_backward(content: &Content, pos: DocPos) -> DocPos {
    if is_table_unit(content, pos.unit) {
        if pos.offset > 0 {
            return DocPos::new(pos.unit, 0);
        }
    } else if is_text_unit(content, pos.unit) {
        let text = content.shown(pos.unit).0;
        let at = skip_hidden_backward(content, pos.unit, pos.offset);
        if at > 0 {
            let prev = skip_hidden_backward(content, pos.unit, prev_word_in_text(text, at));
            return DocPos::new(pos.unit, prev);
        }
    }
    let Some(prev_u) = prev_selectable_unit(content, pos.unit) else {
        return pos;
    };
    let end = unit_len(content, prev_u);
    step_word_backward(content, DocPos::new(prev_u, end))
}

fn move_line(content: &Content, pos: DocPos, down: bool) -> DocPos {
    let mut col = 0usize;
    if is_text_unit(content, pos.unit) {
        let text = content.shown(pos.unit).0;
        let (start, end) = line_bounds(text, pos.offset);
        let visible_end = skip_hidden_backward(content, pos.unit, end);
        let clamped = clamp_char_boundary(text, pos.offset).min(visible_end);
        col = text[start..clamped].graphemes(true).count();
        if let Some((target_start, target_end)) = next_line_bounds(text, (start, end), down) {
            let target_visible_end = skip_hidden_backward(content, pos.unit, target_end);
            let offset = advance_graphemes(text, target_start, target_visible_end, col);
            return DocPos::new(pos.unit, offset);
        }
    }
    let adj = if down {
        next_selectable_unit(content, pos.unit)
    } else {
        prev_selectable_unit(content, pos.unit)
    };
    let Some(adj) = adj else {
        let edge = if down {
            skip_hidden_backward(content, pos.unit, unit_len(content, pos.unit))
        } else {
            0
        };
        return DocPos::new(pos.unit, edge);
    };
    if is_table_unit(content, adj) {
        return DocPos::new(adj, usize::from(down));
    }
    let adj_text = content.shown(adj).0;
    let probe = if down { 0 } else { adj_text.len() };
    let (target_start, target_end) = line_bounds(adj_text, probe);
    let target_visible_end = skip_hidden_backward(content, adj, target_end);
    let offset = advance_graphemes(adj_text, target_start, target_visible_end, col);
    DocPos::new(adj, offset)
}

fn next_line_bounds(
    text: &str,
    (start, end): (usize, usize),
    down: bool,
) -> Option<(usize, usize)> {
    let target_start = if down {
        let nl = text[end..].find('\n')?;
        end + nl + 1
    } else {
        if start == 0 {
            return None;
        }
        let prev_pos = start - 1;
        let prev_at = if prev_pos > 0 && text.as_bytes().get(prev_pos - 1) == Some(&b'\r') {
            prev_pos - 1
        } else {
            prev_pos
        };
        line_bounds(text, prev_at).0
    };
    Some(line_bounds(text, target_start))
}

fn advance_graphemes(text: &str, start: usize, end: usize, col: usize) -> usize {
    text[start..end]
        .grapheme_indices(true)
        .nth(col)
        .map_or(end, |(idx, _)| start + idx)
}

fn skip_hidden_forward(content: &Content, unit: usize, offset: usize) -> usize {
    let Some(shown) = content.shown_of(unit) else {
        return offset;
    };
    let mut at = offset;
    for (run, copy) in &shown.runs {
        if copy.is_empty() && at >= run.start && at < run.end {
            at = run.end;
        }
    }
    at
}

fn skip_hidden_backward(content: &Content, unit: usize, offset: usize) -> usize {
    let Some(shown) = content.shown_of(unit) else {
        return offset;
    };
    let mut at = offset;
    for (run, copy) in shown.runs.iter().rev() {
        if copy.is_empty() && at > run.start && at <= run.end {
            at = run.start;
        }
    }
    at
}

pub(crate) fn clamp_char_boundary(text: &str, at: usize) -> usize {
    let mut i = at.min(text.len());
    while i > 0 && !text.is_char_boundary(i) {
        i -= 1;
    }
    i
}

pub(crate) fn prev_grapheme(text: &str, at: usize) -> usize {
    let clamped = clamp_char_boundary(text, at);
    if clamped == 0 {
        return 0;
    }
    let mut cursor = GraphemeCursor::new(clamped, text.len(), true);
    cursor.prev_boundary(text, 0).ok().flatten().unwrap_or(0)
}

pub(crate) fn next_grapheme(text: &str, at: usize) -> usize {
    let clamped = clamp_char_boundary(text, at);
    if clamped >= text.len() {
        return text.len();
    }
    let mut cursor = GraphemeCursor::new(clamped, text.len(), true);
    cursor
        .next_boundary(text, 0)
        .ok()
        .flatten()
        .unwrap_or(text.len())
}

fn is_word_grapheme(g: &str) -> bool {
    g.chars().any(|ch| ch.is_alphanumeric() || ch == '_')
}

fn prev_word_in_text(text: &str, at: usize) -> usize {
    let mut i = clamp_char_boundary(text, at);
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

fn next_word_in_text(text: &str, at: usize) -> usize {
    let mut i = clamp_char_boundary(text, at);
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
    let clamped = clamp_char_boundary(text, at);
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
