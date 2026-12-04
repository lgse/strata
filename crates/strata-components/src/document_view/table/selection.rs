// SPDX-License-Identifier: MIT

use std::cell::{Cell as StdCell, RefCell};
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

use rune::Live;

use super::super::model::Cell;

/// A table cell by its display row index (in current sort order) and column index.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct CellPos {
    pub(crate) row: usize,
    pub(crate) col: usize,
}

impl CellPos {
    pub(crate) fn new(row: usize, col: usize) -> Self {
        Self { row, col }
    }
}

/// Inclusive rectangular range of cells in display coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CellRange {
    pub(crate) top: usize,
    pub(crate) left: usize,
    pub(crate) bottom: usize,
    pub(crate) right: usize,
}

impl CellRange {
    pub(crate) fn spanning(a: CellPos, b: CellPos) -> Self {
        Self {
            top: a.row.min(b.row),
            left: a.col.min(b.col),
            bottom: a.row.max(b.row),
            right: a.col.max(b.col),
        }
    }

    pub(crate) fn contains(&self, row: usize, col: usize) -> bool {
        (self.top..=self.bottom).contains(&row) && (self.left..=self.right).contains(&col)
    }
}

/// Active anchor and cursor for rectangular cell selection inside a table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CellSelection {
    pub(crate) anchor: CellPos,
    pub(crate) cursor: CellPos,
}

impl CellSelection {
    pub(crate) fn at(pos: CellPos) -> Self {
        Self {
            anchor: pos,
            cursor: pos,
        }
    }

    /// Rectangular range when anchor and cursor span more than one cell.
    pub(crate) fn range(&self) -> Option<CellRange> {
        (self.anchor != self.cursor).then(|| CellRange::spanning(self.anchor, self.cursor))
    }
}

struct LayoutInner {
    body_top: StdCell<f32>,
    drawn_body: Live<[f32; 4]>,
    row_bounds: RefCell<HashMap<usize, (f32, f32)>>,
    visible: StdCell<(usize, usize)>,
    row_h: StdCell<f32>,
}

impl Default for LayoutInner {
    fn default() -> Self {
        Self {
            body_top: StdCell::new(0.0),
            drawn_body: Live::new([0.0; 4]),
            row_bounds: RefCell::new(HashMap::new()),
            visible: StdCell::new((0, 0)),
            row_h: StdCell::new(0.0),
        }
    }
}

/// Live per-table body geometry collected from layout/draw passes for variable-height row hit-testing.
#[derive(Clone, Default)]
pub(crate) struct TableLayout(Rc<LayoutInner>);

impl std::fmt::Debug for TableLayout {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TableLayout")
            .field("body_top", &self.0.body_top.get())
            .field("visible", &self.0.visible.get())
            .finish()
    }
}

impl TableLayout {
    pub(crate) fn drawn_body(&self) -> &Live<[f32; 4]> {
        &self.0.drawn_body
    }

    pub(crate) fn set_body_top(&self, top: f32) {
        self.0.body_top.set(top);
    }

    pub(crate) fn set_row(&self, dr: usize, win_top: f32, win_bottom: f32) {
        let origin = self.0.body_top.get();
        self.0
            .row_bounds
            .borrow_mut()
            .insert(dr, (win_top - origin, win_bottom - origin));
    }

    pub(crate) fn set_visible(&self, range: Range<usize>) {
        self.0.visible.set((range.start, range.end));
        if range.end > range.start {
            let keep_start = range.start.saturating_sub(32);
            let keep_end = range.end.saturating_add(32);
            self.0
                .row_bounds
                .borrow_mut()
                .retain(|&dr, _| dr >= keep_start && dr < keep_end);
        }
    }

    pub(crate) fn visible_range(&self) -> Option<Range<usize>> {
        let (start, end) = self.0.visible.get();
        (end > start).then_some(start..end)
    }

    pub(crate) fn set_row_h(&self, h: f32) {
        self.0.row_h.set(h);
    }

    /// Resolves a drag point's local `y` (relative to the drawn body container) to a display row index.
    pub(crate) fn row_at(
        &self,
        local_y: f32,
        body_count: usize,
        virtualized: bool,
    ) -> Option<usize> {
        if body_count == 0 {
            return None;
        }
        // `Drag::y` is relative to the body's drawn rect, while `row_bounds` are stored relative
        // to the body's laid-out top (`virtual_rows` rebases its drawn rect as rows mount/unmount).
        let drawn = self.0.drawn_body.get();
        let content_y = if drawn[3] > 0.0 {
            drawn[1] + local_y - self.0.body_top.get()
        } else {
            local_y
        };
        let window = self.candidate_window(body_count, virtualized);
        let bounds = self.0.row_bounds.borrow();
        let mut first_row: Option<(usize, f32)> = None;
        let mut last_row: Option<(usize, f32)> = None;
        let mut nearest: Option<(usize, f32)> = None;
        for (&dr, &(top, bottom)) in bounds.iter() {
            if !window.contains(&dr) {
                continue;
            }
            if content_y >= top && content_y < bottom {
                return Some(dr);
            }
            if first_row.is_none_or(|(_, t)| top < t) {
                first_row = Some((dr, top));
            }
            if last_row.is_none_or(|(_, b)| bottom > b) {
                last_row = Some((dr, bottom));
            }
            let dist = if content_y < top {
                top - content_y
            } else {
                content_y - bottom
            };
            if nearest.is_none_or(|(_, d)| dist < d) {
                nearest = Some((dr, dist));
            }
        }
        drop(bounds);
        if let Some((dr, top)) = first_row
            && content_y < top
        {
            return Some(if content_y <= 0.0 { 0 } else { dr });
        }
        if let Some((dr, bottom)) = last_row
            && content_y >= bottom
        {
            return Some(dr.min(body_count - 1));
        }
        if let Some((dr, _)) = nearest {
            return Some(dr);
        }
        let est = self.0.row_h.get().max(1.0);
        Some(((content_y / est).max(0.0) as usize).min(body_count - 1))
    }

    fn candidate_window(&self, body_count: usize, virtualized: bool) -> Range<usize> {
        if !virtualized {
            return 0..body_count;
        }
        let (start, end) = self.0.visible.get();
        if end > start {
            start.saturating_sub(4)..(end + 4).min(body_count)
        } else {
            0..body_count
        }
    }
}

/// Resolves a local `x` inside the table body to a clamped column index.
pub(crate) fn column_at(widths: &[f32], local_x: f32) -> Option<usize> {
    if widths.is_empty() {
        return None;
    }
    let mut edge = 0.0;
    for (c, &w) in widths.iter().enumerate() {
        edge += w;
        if local_x < edge {
            return Some(c);
        }
    }
    Some(widths.len() - 1)
}

/// Formats `range` as tab-separated columns and newline-separated rows in current display order.
pub(crate) fn range_text(
    rows: &[Vec<Cell>],
    header: bool,
    order: &[u32],
    range: CellRange,
) -> String {
    if order.is_empty() || range.top >= order.len() {
        return String::new();
    }
    let offset = usize::from(header);
    let bottom = range.bottom.min(order.len() - 1);
    let mut out = String::new();
    for (n, &src) in order[range.top..=bottom].iter().enumerate() {
        if n > 0 {
            out.push('\n');
        }
        let cells = rows
            .get(offset + src as usize)
            .map_or(&[][..], Vec::as_slice);
        for c in range.left..=range.right {
            if c > range.left {
                out.push('\t');
            }
            if let Some(cell) = cells.get(c) {
                out.push_str(&cell.text);
            }
        }
    }
    out
}
