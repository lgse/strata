// SPDX-License-Identifier: MIT

use std::collections::BTreeMap;
use std::ops::Range;

use rune::{SelectedText, TextSelection};

use super::caret::{DocPos, clamp_char_boundary, is_table_selected, is_text_unit};
use super::model::UnitKind;
use super::state::{Content, ExpectedSelect};

/// Which text of a unit a selected text is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Part {
    /// The unit's text element, keyed `t`.
    Text,
    /// A table cell, keyed `r{row}c{column}`.
    Cell(usize, usize),
}

/// The unit and part of a selected text, from its path (`…/{key}-u{unit}/…/t`).
pub(crate) fn locate(key: &str, path: &str) -> Option<(usize, Part)> {
    let mut unit = None;
    let mut last = "";
    for seg in path.split('/') {
        if let Some(n) = seg
            .strip_prefix(key)
            .and_then(|rest| rest.strip_prefix("-u"))
            .and_then(|n| n.parse().ok())
        {
            unit = Some(n);
        }
        last = seg;
    }
    let part = if last == "t" {
        Part::Text
    } else {
        let (r, c) = last.strip_prefix('r')?.split_once('c')?;
        Part::Cell(r.parse().ok()?, c.parse().ok()?)
    };
    Some((unit?, part))
}

struct Piece<'a> {
    part: Part,
    range: Range<usize>,
    whole: bool,
    text: &'a SelectedText,
}

pub(crate) fn copy(state: &Content, sel: &TextSelection) -> String {
    let key = state.key.as_str();
    let units = &state.doc.units;
    let mut by_unit: BTreeMap<usize, Vec<Piece<'_>>> = BTreeMap::new();
    for t in sel.texts().iter().filter(|t| t.is_selected()) {
        if let Some((unit, part)) = locate(key, t.path())
            && unit < units.len()
        {
            by_unit.entry(unit).or_default().push(Piece {
                part,
                range: t.range(),
                whole: t.is_whole(),
                text: t,
            });
        }
    }
    let (Some(&first), Some(&last)) = (by_unit.keys().next(), by_unit.keys().next_back()) else {
        // Nothing of the document's: what Rune would copy.
        return sel.text().to_owned();
    };
    let mut out = String::new();
    for (i, unit) in units.iter().enumerate().take(last + 1).skip(first) {
        let Some(pieces) = by_unit.get(&i).filter(|_| i == first || i == last) else {
            out.push_str(&state.unit_copy_text(i));
            continue;
        };
        match &unit.kind {
            UnitKind::Table { rows, .. } => {
                let body = state.table_body_rows(i);
                let selectable_cells: usize = body
                    .iter()
                    .filter_map(|&r| rows.get(r))
                    .flat_map(|row| row.iter())
                    .filter(|c| !c.text.is_empty())
                    .count();
                if i > first
                    && selectable_cells > 0
                    && pieces.len() == selectable_cells
                    && pieces.iter().all(|p| p.whole)
                {
                    out.push_str(&state.unit_copy_text(i));
                } else {
                    table_part(&mut out, pieces);
                    if i < last {
                        out.push('\n');
                    }
                }
            }
            _ => {
                let Some(p) = pieces.iter().find(|p| p.part == Part::Text) else {
                    continue;
                };
                let len = state.shown(i).0.len();
                if p.range.start == 0 && p.range.end >= len {
                    out.push_str(&unit.copy_text);
                    continue;
                }
                match state.shown_of(i) {
                    Some(shown) => out.push_str(&shown.copy(p.range.clone())),
                    None => out.push_str(&unit.text[p.range.clone()]),
                }
                if p.range.end >= len && i < last && unit.copy_text.ends_with('\n') {
                    out.push('\n');
                }
            }
        }
    }
    out
}

/// The selected cells of a table, a tab between cells of a row and a newline between rows.
fn table_part(out: &mut String, pieces: &[Piece<'_>]) {
    let mut row = None;
    for p in pieces {
        let Part::Cell(r, _) = p.part else { continue };
        match row {
            Some(prev) if prev == r => out.push('\t'),
            Some(_) => out.push('\n'),
            None => {}
        }
        row = Some(r);
        out.push_str(p.text.text());
    }
}

/// Whether the document has any selectable prose or table text.
pub(crate) fn has_selectable_text(state: &Content) -> bool {
    ends(state).is_some()
}

/// Whether `sel` selects any text belonging to this document.
pub(crate) fn has_selection_in(state: &Content, sel: &TextSelection) -> bool {
    let key = state.key.as_str();
    let len = state.doc.units.len();
    sel.texts()
        .iter()
        .filter(|t| t.is_selected())
        .any(|t| locate(key, t.path()).is_some_and(|(unit, _)| unit < len))
}

fn ends(state: &Content) -> Option<((usize, Part), (usize, Part))> {
    let units = &state.doc.units;
    let part = |i: usize, last: bool| -> Option<(usize, Part)> {
        let u = &units[i];
        match &u.kind {
            UnitKind::Table { rows, .. } => {
                let body = state.table_body_rows(i);
                let mut cells = body.into_iter().enumerate().flat_map(|(dr, src)| {
                    rows.get(src).into_iter().flat_map(move |row| {
                        row.iter()
                            .enumerate()
                            .filter(|(_, c)| !c.text.is_empty())
                            .map(move |(c, _)| Part::Cell(dr, c))
                    })
                });
                let p = if last { cells.last() } else { cells.next() };
                p.map(|p| (i, p))
            }
            UnitKind::Media { .. } => None,
            kind => (super::state::searchable(kind) && !state.shown(i).0.is_empty())
                .then_some((i, Part::Text)),
        }
    };
    let first = (0..units.len()).find_map(|i| part(i, false))?;
    let last = (0..units.len()).rev().find_map(|i| part(i, true))?;
    Some((first, last))
}

pub(crate) fn reads_whole(state: &Content, sel: &TextSelection) -> bool {
    let key = state.key.as_str();
    let Some((doc_first, doc_last)) = ends(state) else {
        return false;
    };
    let mut first = None;
    let mut last = None;
    for t in sel.texts().iter().filter(|t| t.is_selected()) {
        if !t.is_whole() {
            return false;
        }
        let loc = locate(key, t.path());
        if first.is_none() {
            first = Some(loc);
        }
        last = Some(loc);
    }
    if doc_first != doc_last && !sel.truncated() && first == last {
        return false;
    }
    if !matches_virtual_edge(state, first, doc_first, false) {
        return false;
    }
    matches_virtual_edge(state, last, doc_last, true) || sel.truncated()
}

fn matches_virtual_edge(
    state: &Content,
    found: Option<Option<(usize, Part)>>,
    target: (usize, Part),
    is_end: bool,
) -> bool {
    if found == Some(Some(target)) {
        return true;
    }
    let (Some(Some((u, Part::Cell(dr, _)))), (tu, Part::Cell(_, _))) = (found, target) else {
        return false;
    };
    if u != tu || !state.is_virtualized_table(tu) {
        return false;
    }
    match state.table_visible_rows(tu) {
        Some(vis) if is_end => dr + 1 >= vis.end,
        Some(vis) => dr <= vis.start,
        None => true,
    }
}

/// The first non-empty displayed body cell of table unit `unit`: `(display_row, col, text_len)`.
pub(crate) fn first_table_cell(state: &Content, unit: usize) -> Option<(usize, usize, usize)> {
    let UnitKind::Table { rows, .. } = &state.doc.units.get(unit)?.kind else {
        return None;
    };
    let body = state.table_body_rows(unit);
    for (dr, src) in body.into_iter().enumerate() {
        let Some(row) = rows.get(src) else { continue };
        for (c, cell) in row.iter().enumerate() {
            if !cell.text.is_empty() {
                return Some((dr, c, cell.text.len()));
            }
        }
    }
    None
}

fn part_bounds(state: &Content, t: &SelectedText) -> Option<(DocPos, DocPos)> {
    if !t.is_selected() {
        return None;
    }
    let (unit, part) = locate(&state.key, t.path())?;
    if unit >= state.doc.units.len() {
        return None;
    }
    match part {
        Part::Text if is_text_unit(state, unit) => {
            let text = state.shown(unit).0;
            let r = t.range();
            Some((
                DocPos::new(unit, clamp_char_boundary(text, r.start)),
                DocPos::new(unit, clamp_char_boundary(text, r.end)),
            ))
        }
        Part::Cell(_, _) => Some((DocPos::new(unit, 0), DocPos::new(unit, 1))),
        _ => None,
    }
}

pub(crate) fn span(state: &Content, sel: &TextSelection) -> Option<(DocPos, DocPos)> {
    let mut bounds: Option<(DocPos, DocPos)> = None;
    for t in sel.texts() {
        let Some((a, b)) = part_bounds(state, t) else {
            continue;
        };
        bounds = Some(match bounds {
            Some((lo, hi)) => (lo.min(a), hi.max(b)),
            None => (a, b),
        });
    }
    bounds
}

fn single_selected(sel: Option<&TextSelection>) -> Option<&SelectedText> {
    let mut selected = sel?.texts().iter().filter(|t| t.is_selected());
    let first = selected.next()?;
    selected.next().is_none().then_some(first)
}

pub(crate) fn matches_expected(state: &Content, sel: Option<&TextSelection>) -> bool {
    if state.keyboard_range.get().is_none() {
        return false;
    }
    match state.expected_select.get() {
        None => sel.is_none_or(|s| span(state, s).is_none()),
        Some(ExpectedSelect::Unit(unit, a, b)) => single_selected(sel).is_some_and(|first| {
            locate(&state.key, first.path()) == Some((unit, Part::Text)) && first.range() == (a..b)
        }),
        Some(ExpectedSelect::Cell(unit, dr, col, a, b)) => {
            single_selected(sel).is_some_and(|first| {
                locate(&state.key, first.path()) == Some((unit, Part::Cell(dr, col)))
                    && first.range() == (a..b)
            })
        }
    }
}

/// Copies the document text between normalized positions `lo` and `hi`.
pub(crate) fn copy_range(state: &Content, lo: DocPos, hi: DocPos) -> String {
    let units = &state.doc.units;
    if lo >= hi || lo.unit >= units.len() {
        return String::new();
    }
    let last = hi.unit.min(units.len() - 1);
    let mut out = String::new();
    for (i, unit) in units.iter().enumerate().take(last + 1).skip(lo.unit) {
        if i > lo.unit && i < last {
            out.push_str(&state.unit_copy_text(i));
            continue;
        }
        match &unit.kind {
            UnitKind::Table { .. } => {
                if is_table_selected(lo, hi, i) {
                    out.push_str(&state.unit_copy_text(i));
                }
            }
            _ if is_text_unit(state, i) => {
                copy_text_slice(state, i, (lo, DocPos::new(last, hi.offset)), &mut out);
            }
            _ => {}
        }
    }
    out
}

fn copy_text_slice(state: &Content, i: usize, (lo, hi): (DocPos, DocPos), out: &mut String) {
    let unit = &state.doc.units[i];
    let shown_text = state.shown(i).0;
    let len = shown_text.len();
    let from = if i == lo.unit {
        clamp_char_boundary(shown_text, lo.offset)
    } else {
        0
    };
    let to = if i == hi.unit {
        clamp_char_boundary(shown_text, hi.offset)
    } else {
        len
    };
    if from >= to {
        return;
    }
    if from == 0 && to >= len {
        out.push_str(&unit.copy_text);
        return;
    }
    match state.shown_of(i) {
        Some(shown) => out.push_str(&shown.copy(from..to)),
        None => out.push_str(&unit.text[from..to]),
    }
    if to >= len && i < hi.unit && unit.copy_text.ends_with('\n') {
        out.push('\n');
    }
}
