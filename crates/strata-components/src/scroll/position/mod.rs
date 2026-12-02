// SPDX-License-Identifier: MIT

pub(crate) mod view;

#[cfg(test)]
mod tests;

use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

use rune::{Color, Live, ScrollPos, Tx};

use crate::scroll::BarLook;
use crate::scroll::bar::thumb;

pub(crate) use view::{
    PositionBarSpec, PositionConfig, configure_position_bar, position_bar, position_slot,
};

/// Quiet interval after the last scroll step before rebuilding to update `a11y_value`.
const SAID_SETTLE_SECS: f64 = 0.15;

/// Maximum consecutive non-moving polls while waiting for a keyboard/AT step to settle.
const MAX_STEP_IDLE_POLLS: u8 = 3;

/// The geometry the view lays out with, set on every build.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct PositionKeys {
    pub scroll: String,
    pub list: String,
    pub row_prefix: String,
    /// Rows have one fixed height (wrap off): offsets map to rows exactly.
    pub fixed: Option<f32>,
}

struct Inner {
    keys: RefCell<PositionKeys>,
    rows: Cell<usize>,
    visible: Cell<(usize, usize)>,
    /// Where mounted rows are drawn, in window points: `(top, height)`.
    rects: RefCell<HashMap<usize, (f32, f32)>>,
    /// The viewport's top and height in window points.
    viewport: Cell<(f32, f32)>,
    pos: Cell<ScrollPos>,
    /// The last published `(start, progress)`, and the visible rows then.
    published: Cell<Option<(f64, f64)>>,
    span: Cell<f64>,
    /// The track's length: the bar's height.
    track: Cell<f32>,
    look: Cell<Option<BarLook>>,
    trough: Live<[f32; 4]>,
    thumb: Live<[f32; 4]>,
    fill: Live<Color>,
    over: Cell<bool>,
    dragging: Cell<bool>,
    grab: Cell<f32>,
    /// A drag's target, as a row position, waiting for its row to mount.
    pending: Cell<Option<f64>>,
    said: Cell<f64>,
    /// The maximum the bar's accessible range last said.
    said_max: Cell<f64>,
    stepped: Cell<bool>,
}

impl Default for Inner {
    fn default() -> Self {
        Inner {
            keys: RefCell::default(),
            rows: Cell::new(0),
            visible: Cell::new((0, 0)),
            rects: RefCell::default(),
            viewport: Cell::new((0.0, 0.0)),
            pos: Cell::new(ScrollPos::default()),
            published: Cell::new(None),
            span: Cell::new(0.0),
            track: Cell::new(0.0),
            look: Cell::new(None),
            trough: Live::new([0.0; 4]),
            thumb: Live::new([0.0; 4]),
            fill: Live::new(Color::TRANSPARENT),
            over: Cell::new(false),
            dragging: Cell::new(false),
            grab: Cell::new(0.0),
            pending: Cell::new(None),
            said: Cell::new(0.0),
            said_max: Cell::new(0.0),
            stepped: Cell::new(false),
        }
    }
}

/// Shared document-unit scrollbar state; clones share the same inner cell state.
#[derive(Clone, Default)]
pub(crate) struct Position(Rc<Inner>);

impl std::fmt::Debug for Position {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Position")
            .field("start", &self.start())
            .field("progress", &self.progress())
            .finish()
    }
}

impl Position {
    /// New content: forget what the old one measured, and any drag.
    pub fn reset(&self) {
        let i = &self.0;
        i.rects.borrow_mut().clear();
        i.published.set(None);
        i.pending.set(None);
        i.dragging.set(false);
        i.over.set(false);
        i.stepped.set(false);
        if let Some(look) = i.look.get() {
            i.fill.snap(look.trough);
        }
        self.layout();
    }

    /// Takes the view's keys, row count and look on each build.
    pub fn configure(&self, keys: PositionKeys, rows: usize, look: BarLook) {
        let i = &self.0;
        let mut changed = false;
        if *i.keys.borrow() != keys {
            *i.keys.borrow_mut() = keys;
            i.published.set(None);
            changed = true;
        }
        if i.rows.replace(rows) != rows {
            changed = true;
        }
        if i.look.replace(Some(look)) != Some(look) {
            i.fill.snap(if self.held() {
                look.trough_hover
            } else {
                look.trough
            });
            changed = true;
        }
        if changed {
            self.layout();
        }
    }

    /// Updates the visible row range and re-publishes thumb/progress state.
    pub fn set_visible(&self, rows: Range<usize>) {
        self.0.visible.set((rows.start, rows.end));
        // Rows far outside the window aren't mounted: their rects are stale.
        let n = rows.len().max(1);
        let keep = rows.start.saturating_sub(3 * n)..rows.end + 3 * n;
        self.0.rects.borrow_mut().retain(|r, _| keep.contains(r));
        self.publish(Ordering::Equal);
    }

    pub fn follow(&self, p: ScrollPos) {
        let prev = self.0.pos.replace(p);
        let dir = p.offset[1].total_cmp(&prev.offset[1]);
        self.publish(dir);
    }

    pub fn viewport(&self, rect: [f32; 4]) {
        self.0.viewport.set((rect[1], rect[3]));
        self.publish(Ordering::Equal);
    }

    pub fn track(&self, length: f32) {
        if (self.0.track.get() - length).abs() > 0.001 {
            self.0.track.set(length);
            self.layout();
        }
    }

    /// Row `row` is drawn at `rect`. Takes a drag's pending target once its row is mounted.
    pub fn row(&self, row: usize, rect: [f32; 4], tx: &mut Tx) {
        self.0.rects.borrow_mut().insert(row, (rect[1], rect[3]));
        if let Some(at) = self.0.pending.get()
            && at.floor() as usize == row
        {
            self.0.pending.set(None);
            self.place(at, tx);
        }
        if self.publish(Ordering::Equal) && self.0.stepped.get() {
            tx.wake_after(std::time::Duration::ZERO);
        }
    }

    pub fn is_stepped(&self) -> bool {
        self.0.stepped.get()
    }

    pub fn has_pending(&self) -> bool {
        self.0.pending.get().is_some()
    }

    pub fn clear_stepped(&self) {
        self.0.stepped.set(false);
        self.0.pending.set(None);
    }

    pub fn take_stepped(&self, progress_changed: bool) -> bool {
        let i = &self.0;
        if i.stepped.get() && (progress_changed || self.start().round() != i.said.get()) {
            i.stepped.set(false);
            return true;
        }
        false
    }

    /// The viewport's latest [`ScrollPos`].
    pub fn scroll_pos(&self) -> ScrollPos {
        self.0.pos.get()
    }

    /// The viewport's `(top, height)` in window points, as last laid out.
    pub fn viewport_bounds(&self) -> (f32, f32) {
        self.0.viewport.get()
    }

    pub fn hit_row(&self, y: f32) -> Option<usize> {
        let i = &self.0;
        let n = i.rows.get();
        if n == 0 {
            return None;
        }
        if let Some(h) = i.keys.borrow().fixed {
            let (vp_top, _) = i.viewport.get();
            let content_y = i.pos.get().offset[1] + (y - vp_top);
            if content_y < 0.0 {
                return None;
            }
            let r = (content_y / h.max(1.0)).floor() as usize;
            return (r < n).then_some(r);
        }
        self.mounted_row_hit(y, n)
    }

    pub fn drag_row(&self, y: f32) -> Option<usize> {
        let i = &self.0;
        let n = i.rows.get();
        if n == 0 {
            return None;
        }
        let (vp_top, vp_h) = i.viewport.get();
        let p = i.pos.get();
        if y <= vp_top && p.offset[1] <= 0.5 {
            return Some(0);
        }
        if vp_h > 0.0 && y >= vp_top + vp_h && p.offset[1] >= p.max[1] - 0.5 {
            return Some(n - 1);
        }
        let clamped_y = if vp_h > 0.0 {
            let lo = vp_top + 0.5;
            let hi = (vp_top + vp_h - 0.5).max(lo);
            y.clamp(lo, hi)
        } else {
            y
        };
        if let Some(h) = i.keys.borrow().fixed {
            let content_y = (p.offset[1] + clamped_y - vp_top).max(0.0);
            return Some(((content_y / h.max(1.0)).floor() as usize).min(n - 1));
        }
        self.mounted_row_nearest(clamped_y, n)
    }

    fn visible_row_window(&self, n: usize) -> Range<usize> {
        let (a, b) = self.0.visible.get();
        if a < b {
            a.saturating_sub(2)..(b + 2).min(n)
        } else {
            0..n.min(64)
        }
    }

    fn mounted_row_hit(&self, y: f32, n: usize) -> Option<usize> {
        let rects = self.0.rects.borrow();
        let window = self.visible_row_window(n);
        window.into_iter().find(|&r| {
            rects
                .get(&r)
                .is_some_and(|&(top, h)| y >= top && y < top + h)
        })
    }

    fn mounted_row_nearest(&self, y: f32, n: usize) -> Option<usize> {
        let rects = self.0.rects.borrow();
        let mut best: Option<(usize, f32)> = None;
        for r in self.visible_row_window(n) {
            let Some(&(top, h)) = rects.get(&r) else {
                continue;
            };
            if y >= top && y < top + h {
                return Some(r);
            }
            let dist = if y < top { top - y } else { y - (top + h) };
            if best.is_none_or(|(_, d)| dist < d) {
                best = Some((r, dist));
            }
        }
        best.map(|(r, _)| r).or_else(|| {
            let (a, b) = self.0.visible.get();
            let (vp_top, vp_h) = self.0.viewport.get();
            let row = if vp_h > 0.0 && y >= vp_top + vp_h * 0.5 && b > a {
                b - 1
            } else {
                a
            };
            Some(row.min(n - 1))
        })
    }

    /// The viewport's vertical offset, as last reported.
    pub fn offset(&self) -> f32 {
        self.0.pos.get().offset[1]
    }

    /// Whether the content overflows, so the bar shows.
    pub fn overflows(&self) -> bool {
        self.0.pos.get().max[1] > 0.5
    }

    pub fn progress(&self) -> f64 {
        self.0.published.get().map_or(0.0, |p| p.1)
    }

    /// The row position at the viewport's top.
    pub fn start(&self) -> f64 {
        self.0.published.get().map_or(0.0, |p| p.0)
    }

    /// How many rows the viewport shows.
    pub fn span(&self) -> f64 {
        self.0.span.get()
    }

    pub fn trough_live(&self) -> &Live<[f32; 4]> {
        &self.0.trough
    }

    pub fn thumb_live(&self) -> &Live<[f32; 4]> {
        &self.0.thumb
    }

    pub fn fill_live(&self) -> &Live<Color> {
        &self.0.fill
    }

    pub fn dragging(&self) -> bool {
        self.0.dragging.get()
    }

    fn held(&self) -> bool {
        self.0.over.get() || self.0.dragging.get()
    }

    /// The row position drawn at window `y`, from a mounted row's rect.
    fn at(&self, y: f32) -> Option<f64> {
        let i = &self.0;
        if let Some(h) = i.keys.borrow().fixed {
            let (top, _) = i.viewport.get();
            let off = i.pos.get().offset[1];
            return Some(f64::from((off + y - top) / h.max(1.0)));
        }
        let (a, b) = i.visible.get();
        let rects = i.rects.borrow();
        let lo = a.saturating_sub(1);
        (lo..b + 1).find_map(|r| {
            let &(top, h) = rects.get(&r)?;
            (y >= top && y < top + h).then(|| r as f64 + f64::from((y - top) / h.max(1.0)))
        })
    }

    /// Works out the position from the drawn rows and lays the thumb out.
    /// Returns whether the published `(start, progress)` changed.
    fn publish(&self, dir: Ordering) -> bool {
        let i = &self.0;
        let n = i.rows.get() as f64;
        let p = i.pos.get();
        let (top, height) = i.viewport.get();
        if n == 0.0 || height <= 0.0 {
            return false;
        }
        let at_top = p.offset[1] <= 0.5;
        let at_end = p.offset[1] >= p.max[1] - 0.5;
        let start = if at_top { Some(0.0) } else { self.at(top) };
        let end = if at_end {
            Some(n)
        } else {
            self.at(top + height - 0.01)
        };
        let (Some(start), Some(end)) = (start, end) else {
            return false;
        };
        let start = start.clamp(0.0, n);
        let end = end.clamp(start, n);
        let visible = end - start;
        let range = n - visible;
        let mut progress = if range > 0.0 { start / range } else { 0.0 };
        if at_top || start == 0.0 {
            progress = 0.0;
        } else if at_end || end >= n {
            progress = 1.0;
        } else if let Some((prev_start, prev)) = i.published.get() {
            let dir = match dir {
                Ordering::Equal => start.total_cmp(&prev_start),
                d => d,
            };
            progress = match dir {
                Ordering::Greater => progress.max(prev),
                Ordering::Less => progress.min(prev),
                Ordering::Equal => prev,
            };
        }
        let next = Some((start, progress.clamp(0.0, 1.0)));
        let changed = i.published.replace(next) != next;
        let span_changed = i.span.replace(visible) != visible;
        if changed || span_changed {
            self.layout();
        }
        changed
    }

    /// The thumb's start and length on the track.
    fn thumb_at(&self) -> Option<(f32, f32, f32)> {
        let i = &self.0;
        let look = i.look.get()?;
        let track = i.track.get() - 2.0 * look.ends;
        let n = i.rows.get() as f32;
        if track <= 0.0 || n <= 0.0 {
            return None;
        }
        let shown = self.span() as f32;
        let (_, len) = thumb(0.0, (n - shown).max(0.0), shown, track, look.min_length);
        let start = (track - len) * self.progress() as f32;
        Some((start + look.ends, len, track))
    }

    fn rects(&self, look: BarLook) -> ([f32; 4], [f32; 4]) {
        let i = &self.0;
        let hit_thickness = look.expanded_thickness();
        let (vis_thickness, vis_thumb_width) = look.active_widths(self.held());
        let vis_offset = hit_thickness - vis_thickness;
        let track_h = i.track.get().max(0.0);
        let trough = [vis_offset, 0.0, vis_thickness, track_h];
        let thumb = match self.thumb_at() {
            Some((start, len, _)) => {
                let inset = (vis_thickness - vis_thumb_width) / 2.0;
                [inset, start, vis_thumb_width, len]
            }
            None => [0.0; 4],
        };
        (trough, thumb)
    }

    fn layout(&self) {
        let i = &self.0;
        let Some(look) = i.look.get() else { return };
        let (trough, thumb) = self.rects(look);
        i.trough.snap(trough);
        i.thumb.snap(thumb);
    }

    /// Smoothly expands or contracts the bar across its thickness axis when hover/drag flips.
    fn layout_resize(&self) {
        let i = &self.0;
        let Some(look) = i.look.get() else { return };
        if look.expanded_thickness() <= look.thickness {
            return;
        }
        let (trough, thumb) = self.rects(look);
        if look.animations {
            i.trough.set(trough);
            i.thumb.set(thumb);
        } else {
            i.trough.snap(trough);
            i.thumb.snap(thumb);
        }
    }

    pub fn end_drag(&self) {
        let i = &self.0;
        if i.dragging.replace(false) | i.over.replace(false) {
            i.pending.set(None);
            if let Some(look) = i.look.get() {
                i.fill.snap(look.trough);
            }
            self.layout();
        }
    }

    fn finish_hold_change(&self, was_held: bool) {
        self.tint();
        if self.held() != was_held {
            self.layout_resize();
        }
    }

    pub fn hover(&self, inside: bool) {
        let was_held = self.held();
        self.0.over.set(inside);
        self.finish_hold_change(was_held);
    }

    fn tint(&self) {
        if let Some(look) = self.0.look.get() {
            self.0.fill.set(if self.held() {
                look.trough_hover
            } else {
                look.trough
            });
        }
    }

    pub fn drag(&self, phase: rune::Phase, y: f32, tx: &mut Tx) {
        let i = &self.0;
        if phase == rune::Phase::Up {
            let was_held = self.held();
            i.dragging.set(false);
            self.finish_hold_change(was_held);
            return;
        }
        let Some((start, len, track)) = self.thumb_at() else {
            return;
        };
        if !self.overflows() {
            return;
        }
        if phase == rune::Phase::Down {
            i.stepped.set(false);
            let was_held = self.held();
            i.dragging.set(true);
            self.finish_hold_change(was_held);
            let on_thumb = (start..=start + len).contains(&y);
            i.grab.set(if on_thumb { y - start } else { len / 2.0 });
            if on_thumb {
                return;
            }
        }
        let ends = i.look.get().map_or(0.0, |l| l.ends);
        let travel = (track - len).max(1.0);
        let progress = f64::from(((y - i.grab.get() - ends) / travel).clamp(0.0, 1.0));
        let range = (i.rows.get() as f64 - self.span()).max(0.0);
        self.go(progress * range, tx);
    }

    pub fn go(&self, at: f64, tx: &mut Tx) {
        let i = &self.0;
        let range = (i.rows.get() as f64 - self.span()).max(0.0);
        let keys = i.keys.borrow().clone();
        if at <= 0.0 {
            i.pending.set(None);
            tx.scroll_to_y(keys.scroll, 0.0);
        } else if at >= range - 1e-6 {
            i.pending.set(None);
            tx.scroll_to_bottom_instant(keys.scroll);
        } else if let Some(h) = keys.fixed {
            // Fixed rows: the offset is exact.
            i.pending.set(None);
            let x = i.pos.get().offset[0];
            tx.scroll_to_instant(keys.scroll, x, (at as f32) * h);
        } else {
            let r = at.floor() as usize;
            let (a, b) = i.visible.get();
            let span = (b - a).max(1);
            if r + 2 * span >= a && r <= b + 2 * span {
                i.pending.set(None);
                self.place(at, tx);
            } else {
                tx.scroll_into_view_in(keys.scroll, format!("{}{r}", keys.row_prefix));
                i.pending.set(Some(at));
            }
        }
    }

    /// Puts row position `at`'s row at the viewport's top, `at`'s fraction of it above.
    fn place(&self, at: f64, tx: &mut Tx) {
        let i = &self.0;
        let keys = i.keys.borrow();
        let r = at.floor() as usize;
        let h = i.rects.borrow().get(&r).map_or(0.0, |&(_, h)| h);
        let above = (at - r as f64) as f32 * h;
        tx.scroll_key_to(format!("{}/{}{r}", keys.list, keys.row_prefix), -above);
    }

    /// The value the bar's last build gave assistive technology.
    pub fn said(&self, value: f64, max: f64) {
        self.0.said.set(value);
        self.0.said_max.set(max);
    }

    pub fn step_said(&self, delta: f64, tx: &mut Tx) {
        self.0.stepped.set(true);
        tx.wake_after(std::time::Duration::ZERO);
        let range = (self.0.rows.get() as f64 - self.span()).max(0.0);
        let at = self.0.said.get() + delta;
        let end = at >= range || (at >= self.0.said_max.get() - 0.5 && self.0.said_max.get() > 0.0);
        self.go(if end { f64::INFINITY } else { at.max(0.0) }, tx);
    }

    pub fn set_said_value(&self, value: f64, tx: &mut Tx) {
        if value.is_nan() {
            return;
        }
        let range = (self.0.rows.get() as f64 - self.span()).max(0.0);
        let said_max = self.0.said_max.get();
        let at = if said_max > 0.0 && value >= said_max - 1e-6 {
            f64::INFINITY
        } else {
            value.clamp(0.0, range)
        };
        self.go_step(at, tx);
    }

    pub fn go_step(&self, at: f64, tx: &mut Tx) {
        self.0.stepped.set(true);
        tx.wake_after(std::time::Duration::ZERO);
        self.go(at, tx);
    }

    /// A step from the keyboard: `delta` rows, clamped.
    pub fn step(&self, delta: f64, tx: &mut Tx) {
        self.0.stepped.set(true);
        tx.wake_after(std::time::Duration::ZERO);
        let range = (self.0.rows.get() as f64 - self.span()).max(0.0);
        let base = if delta.abs() < 1.0 {
            self.start()
        } else {
            self.start().round()
        };
        let at = (base + delta).clamp(0.0, range);
        self.go(at, tx);
    }
}

/// Tracks overflow visibility and deferred accessibility-value commits for a [`Position`] bar.
#[derive(Debug)]
pub(crate) struct PositionSync {
    overflow: bool,
    /// The position the bar's accessible value last said, in steps of a two-hundredth.
    said: u32,
    last_scroll_offset: f32,
    /// Clock deadline after scrolling pauses when `said` should commit its updated value.
    scroll_settled_at: Option<f64>,
    /// Consecutive non-moving polls while an armed keyboard/AT step is still pending.
    step_idle_polls: u8,
}

impl Default for PositionSync {
    fn default() -> Self {
        Self {
            overflow: false,
            said: u32::MAX,
            last_scroll_offset: 0.0,
            scroll_settled_at: None,
            step_idle_polls: 0,
        }
    }
}

impl PositionSync {
    pub fn overflow(&self) -> bool {
        self.overflow
    }

    pub fn reset_content(&mut self) {
        self.said = u32::MAX;
        self.last_scroll_offset = 0.0;
        self.scroll_settled_at = None;
        self.step_idle_polls = 0;
    }

    pub fn poll(
        &mut self,
        position: &Position,
        already_changed: bool,
        active_interaction: bool,
        tx: &mut Tx,
    ) -> bool {
        let mut changed = false;
        let overflow = position.overflows();
        if overflow != self.overflow {
            self.overflow = overflow;
            changed = true;
        }
        let said = (position.progress() * 200.0).round() as u32;
        let offset = position.offset();
        let moved = (offset - self.last_scroll_offset).abs() > 0.5;
        self.last_scroll_offset = offset;

        if self.said == u32::MAX || already_changed || changed {
            self.said = said;
            self.scroll_settled_at = None;
            if !moved && !position.has_pending() {
                self.step_idle_polls = 0;
                position.clear_stepped();
            }
            return changed;
        }
        if position.is_stepped() {
            return self.poll_stepped(position, said, moved, tx);
        }
        self.step_idle_polls = 0;
        if said == self.said {
            self.scroll_settled_at = None;
            return false;
        }
        let now = tx.clock();
        let active = moved || position.dragging() || active_interaction;
        if !active && self.scroll_settled_at.is_some_and(|d| now >= d - 1e-3) {
            self.said = said;
            self.scroll_settled_at = None;
            return true;
        }
        let due = self
            .scroll_settled_at
            .filter(|_| !active)
            .unwrap_or(now + SAID_SETTLE_SECS);
        self.scroll_settled_at = Some(due);
        tx.wake_at(due);
        false
    }

    fn poll_stepped(&mut self, position: &Position, said: u32, moved: bool, tx: &mut Tx) -> bool {
        self.scroll_settled_at = None;
        if moved {
            self.step_idle_polls = 0;
            tx.wake_after(std::time::Duration::ZERO);
            return false;
        }
        if !position.has_pending() && position.take_stepped(said != self.said) {
            self.step_idle_polls = 0;
            self.said = said;
            return true;
        }
        self.step_idle_polls = self.step_idle_polls.saturating_add(1);
        if self.step_idle_polls < MAX_STEP_IDLE_POLLS {
            tx.wake_after(std::time::Duration::ZERO);
            return false;
        }
        self.step_idle_polls = 0;
        position.clear_stepped();
        if said != self.said {
            self.said = said;
            return true;
        }
        false
    }
}
