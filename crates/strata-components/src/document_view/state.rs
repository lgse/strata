// SPDX-License-Identifier: MIT

use std::borrow::Cow;
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use rune::{Drag, Live, Phase, Pixels, TextSelection, Tx};
use rune_kit::SortDir;

use super::caret::{self, DocPos};
use super::copy;
use super::find::{Index, Match};
use super::model::{Document, Unit, UnitKind};
use super::shown::{Insert, Shown, math_inserts};
use super::table::{self, CellRange, TableFonts, TableLayout, TableState};
use crate::preview_drawer::{DocumentView, FindStatus, HostedPreview};
use crate::scroll::position::{Position, PositionSync};
use crate::scroll::{Bar, ScrollFeed};

/// The double-click time until the host sets the desktop's: Rune's fixed 0.5 s on Linux.
pub const DOUBLE_CLICK: f64 = 0.5;

/// How long Copy code shows its check and "Code copied" (Strata's 2 s).
pub const COPIED_FOR: Duration = Duration::from_secs(2);

pub(crate) const BUTTON_ROOM: &str = "\u{2007}\u{2007}\u{2007}\u{2007}\u{2007}";

/// An image, diagram or equation's pixels, as the host has them.
#[derive(Clone, Debug, Default)]
pub enum MediaState {
    /// Still decoding or rendering: a placeholder holds its place.
    #[default]
    Loading,
    Ready(Pixels),
    /// Missing or undecodable: its alt text shows instead.
    Failed,
}

/// A selection or scroll the view asks for, applied by [`DocumentState::flush`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Request {
    Select(DocPos, DocPos),
    Clear,
    Reveal(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ExpectedSelect {
    /// Text unit selection `(unit, start, end)` on `{key}-u{unit}/t`.
    Unit(usize, usize, usize),
    /// Table cell selection `(unit, display_row, col, start, end)` on `{key}-u{unit}/r{dr}c{c}`.
    Cell(usize, usize, usize, usize, usize),
}

static NEXT_CONTENT_GEN: AtomicU64 = AtomicU64::new(1);

#[derive(Debug)]
pub(crate) struct Content {
    pub key: String,
    pub scroll_gen: u64,
    pub doc: Arc<Document>,
    /// What each unit's text element shows, for the units where that isn't the model's text.
    shown: Vec<Option<Shown>>,
    /// Indices of the widest text/code units, measured for unwrapped horizontal scroll width.
    pub widest: Vec<usize>,
    /// Ctrl+A selected the whole document, and nothing has changed the selection since.
    pub all: Cell<bool>,
    /// Active keyboard selection `(lo, hi)` when `lo < hi`.
    pub keyboard_range: Cell<Option<(DocPos, DocPos)>>,
    pub expected_select: Cell<Option<ExpectedSelect>>,
    /// Interactive state for each table unit, keyed by unit index; cleared on `set_document`.
    pub tables: RefCell<HashMap<usize, TableState>>,
}

impl Content {
    fn new(key: String, doc: Arc<Document>) -> Content {
        let shown: Vec<Option<Shown>> = doc.units.iter().map(shown_for).collect();
        let widest = super::render::widest_units(&doc.units, &shown);
        Content {
            shown,
            widest,
            key,
            scroll_gen: NEXT_CONTENT_GEN.fetch_add(1, Ordering::Relaxed),
            doc,
            all: Cell::new(false),
            keyboard_range: Cell::new(None),
            expected_select: Cell::new(None),
            tables: RefCell::new(HashMap::new()),
        }
    }

    fn release_tables(&self) {
        for table in self.tables.borrow().values() {
            table.release_bars();
        }
    }

    fn ensure_table(&self, i: usize) {
        let Some(UnitKind::Table { rows, .. }) = self.doc.units.get(i).map(|u| &u.kind) else {
            return;
        };
        self.tables
            .borrow_mut()
            .entry(i)
            .or_insert_with(|| TableState::new(rows));
    }

    pub(crate) fn is_virtualized_table(&self, i: usize) -> bool {
        let Some(UnitKind::Table { rows, .. }) = self.doc.units.get(i).map(|u| &u.kind) else {
            return false;
        };
        let body = rows
            .len()
            .saturating_sub(usize::from(table::has_header(rows)));
        body > table::VIRTUAL_ROW_THRESHOLD
    }

    pub(crate) fn table_visible_rows(&self, i: usize) -> Option<Range<usize>> {
        self.tables
            .borrow()
            .get(&i)
            .and_then(|t| t.layout.visible_range())
    }

    /// The shown text of unit `i`, and its spans.
    pub fn shown(&self, i: usize) -> (&str, &[super::model::Span]) {
        match &self.shown[i] {
            Some(s) => (&s.text, &s.spans),
            None => (&self.doc.units[i].text, &self.doc.units[i].spans),
        }
    }

    pub fn shown_of(&self, i: usize) -> Option<&Shown> {
        self.shown.get(i).and_then(Option::as_ref)
    }

    /// Copy text for unit `i`, respecting any active sort order on an embedded table.
    pub fn unit_copy_text(&self, i: usize) -> Cow<'_, str> {
        let unit = &self.doc.units[i];
        if let UnitKind::Table { rows, .. } = &unit.kind {
            self.ensure_table(i);
            if let Some(table) = self.tables.borrow().get(&i)
                && table.is_sorted()
            {
                return Cow::Owned(table.copy_text(rows));
            }
        }
        Cow::Borrowed(unit.copy_text.as_str())
    }

    /// Source row indices of displayed body rows for table unit `i`.
    pub fn table_body_rows(&self, i: usize) -> Vec<usize> {
        if !matches!(
            self.doc.units.get(i).map(|u| &u.kind),
            Some(UnitKind::Table { .. })
        ) {
            return Vec::new();
        }
        self.ensure_table(i);
        self.tables
            .borrow()
            .get(&i)
            .map(TableState::body_source_rows)
            .unwrap_or_default()
    }

    /// Every unit's copy text: the whole document as Ctrl+A then Ctrl+C copies it.
    pub fn copy_all(&self) -> String {
        let mut out = String::new();
        for i in 0..self.doc.units.len() {
            out.push_str(&self.unit_copy_text(i));
        }
        out
    }

    pub fn copy(&self, sel: &TextSelection) -> String {
        if self.all.get() && copy::reads_whole(self, sel) {
            return self.copy_all();
        }
        if copy::matches_expected(self, Some(sel))
            && let Some((lo, hi)) = self.keyboard_range.get()
        {
            return copy::copy_range(self, lo, hi);
        }
        copy::copy(self, sel)
    }
}

#[derive(Debug)]
pub struct DocumentState {
    content: Rc<Content>,
    searchable: bool,
    revision: u64,
    source_available: bool,
    wrap: Option<bool>,
    media: HashMap<usize, MediaState>,
    failed_text: HashMap<usize, String>,
    query: String,
    matches: Vec<Match>,
    current: Option<usize>,
    pending: Vec<Request>,
    pub(crate) visible: Range<usize>,
    /// Read-only keyboard caret `(anchor, head)` in document unit coordinates.
    caret: Option<(DocPos, DocPos)>,
    /// The code block (or diagram, equation) whose Copy button was pressed, and when.
    pub(crate) copied: Option<(usize, f64)>,
    pub(crate) position: Position,
    pub(crate) position_sync: PositionSync,
    pub(crate) sideways: Bar,
    colourable: Vec<bool>,
    /// The host's clock at its last poll ([`DocumentState::tick`]).
    now: f64,
    /// The last link opened (its text and number) and when, and the double-click time.
    last_link: Option<(String, f64)>,
    double_click: f64,
    /// The document's searchable text, joined and folded on the first find.
    index: OnceCell<Index>,
}

impl Default for DocumentState {
    fn default() -> Self {
        DocumentState::new(Arc::default())
    }
}

impl DocumentState {
    pub fn new(doc: Arc<Document>) -> Self {
        let mut s = DocumentState {
            content: Rc::new(Content::new("doc".into(), Arc::default())),
            searchable: false,
            revision: 0,
            source_available: false,
            wrap: Some(true),
            media: HashMap::new(),
            failed_text: HashMap::new(),
            query: String::new(),
            matches: Vec::new(),
            current: None,
            pending: Vec::new(),
            visible: 0..0,
            caret: None,
            copied: None,
            position: Position::default(),
            position_sync: PositionSync::default(),
            sideways: Bar::new(),
            colourable: Vec::new(),
            now: 0.0,
            last_link: None,
            double_click: DOUBLE_CLICK,
            index: OnceCell::new(),
        };
        s.set_document(doc);
        s
    }

    pub fn key(mut self, key: impl Into<String>) -> Self {
        self.content = Rc::new(Content::new(key.into(), self.content.doc.clone()));
        self
    }

    pub fn view_key(&self) -> &str {
        &self.content.key
    }

    pub(crate) fn content(&self) -> Rc<Content> {
        self.content.clone()
    }

    pub fn set_document(&mut self, doc: Arc<Document>) {
        self.searchable = doc
            .units
            .iter()
            .any(|u| searchable(&u.kind) && !u.text.is_empty());
        self.colourable = doc
            .units
            .iter()
            .map(|u| {
                u.first
                    && u.last
                    && matches!(
                        &u.kind,
                        UnitKind::Code {
                            language: Some(_),
                            ..
                        }
                    )
            })
            .collect();
        self.content.release_tables();
        self.content = Rc::new(Content::new(self.content.key.clone(), doc));
        self.index = OnceCell::new();
        self.revision += 1;
        self.media.clear();
        self.failed_text.clear();
        self.copied = None;
        self.caret = None;
        self.matches = self.run_find();
        self.current = None;
        self.pending.retain(|r| *r == Request::Clear);
        self.position.reset();
        self.position_sync.reset_content();
        self.sideways.release();
    }

    pub fn document(&self) -> &Arc<Document> {
        &self.content.doc
    }

    /// Bumped by every [`set_document`](Self::set_document).
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Process-unique monotonic identifier of the current document content.
    pub fn content_id(&self) -> u64 {
        self.content.scroll_gen
    }

    pub fn set_source_available(&mut self, on: bool) {
        self.source_available = on;
    }

    pub fn set_wrap(&mut self, wrap: Option<bool>) {
        let was_wrapping = self.wraps();
        self.wrap = wrap;
        if self.wraps() != was_wrapping {
            self.sideways.release();
            self.position.reset();
        }
    }

    pub(crate) fn wraps(&self) -> bool {
        self.wrap.unwrap_or(true)
    }

    pub(crate) fn widest_units(&self) -> &[usize] {
        &self.content.widest
    }

    #[cfg(test)]
    pub(crate) fn sideways_bar(&self) -> &Bar {
        &self.sideways
    }

    /// The pixels for media unit `unit`, as they arrive (or fail).
    pub fn set_media(&mut self, unit: usize, media: MediaState) {
        self.failed_text.remove(&unit);
        self.media.insert(unit, media);
    }

    /// Marks media unit `unit` as failed with an explicit fallback message.
    pub fn set_media_failed(&mut self, unit: usize, message: impl Into<String>) {
        self.media.insert(unit, MediaState::Failed);
        self.failed_text.insert(unit, message.into());
    }

    pub(crate) fn failed_text(&self, unit: usize) -> Option<&str> {
        self.failed_text.get(&unit).map(String::as_str)
    }

    /// Current media state for `unit` (`Loading` until set).
    pub fn media(&self, unit: usize) -> &MediaState {
        const LOADING: MediaState = MediaState::Loading;
        self.media.get(&unit).unwrap_or(&LOADING)
    }

    /// The shown text of unit `i`.
    pub(crate) fn shown(&self, i: usize) -> (&str, &[super::model::Span]) {
        self.content.shown(i)
    }

    pub(crate) fn shown_of(&self, i: usize) -> Option<&Shown> {
        self.content.shown_of(i)
    }

    pub(crate) fn set_visible(&mut self, rows: Range<usize>) -> bool {
        self.position.set_visible(rows.clone());
        let old = std::mem::replace(&mut self.visible, rows.clone());
        let reach = |r: &Range<usize>| (r.len() * 2).max(8);
        let from = old
            .start
            .min(rows.start)
            .saturating_sub(reach(&old).max(reach(&rows)));
        let to = (old.end.max(rows.end) + reach(&old).max(reach(&rows))).min(self.colourable.len());
        (from..to).any(|i| {
            self.colourable[i] && super::render::near(&old, i) != super::render::near(&rows, i)
        })
    }

    pub(crate) fn all_selected(&self) -> bool {
        self.content.all.get()
    }

    pub(crate) fn reads_whole(&self, sel: &TextSelection) -> bool {
        copy::reads_whole(&self.content, sel)
    }

    /// Lets a test copy a Ctrl+A selection through Rune's own collection.
    #[cfg(test)]
    pub(crate) fn select_all_off_for_test(&mut self) {
        self.content.all.set(false);
    }

    pub fn tick(&mut self, now: f64) -> bool {
        self.now = now;
        let Some((_, at)) = self.copied else {
            return false;
        };
        // Within a millisecond counts as due: a wake can land a hair early.
        if COPIED_FOR.as_secs_f64() - (now - at) <= 1e-3 {
            self.copied = None;
            return true;
        }
        false
    }

    pub fn set_double_click_interval(&mut self, secs: f64) {
        self.double_click = secs;
    }

    pub(crate) fn link_pressed(&mut self, id: String) -> bool {
        let again = self
            .last_link
            .as_ref()
            .is_some_and(|(last, at)| *last == id && self.now - at < self.double_click);
        self.last_link = Some((id, self.now));
        !again
    }

    /// A Copy button on `unit` was pressed: it shows its check from the host's last poll.
    pub(crate) fn mark_copied(&mut self, unit: usize) {
        self.on_pointer_press();
        self.copied = Some((unit, self.now));
    }

    pub fn flush(&mut self, tx: &mut Tx) -> bool {
        let pending = std::mem::take(&mut self.pending);
        let mut changed = !pending.is_empty();
        for r in pending {
            match r {
                Request::Select(lo, hi) => self.apply_caret(lo, hi, tx),
                Request::Clear => {
                    self.on_pointer_press();
                    tx.clear_text_selection();
                }
                Request::Reveal(key) => tx.scroll_into_view(key),
            }
        }
        changed |= self.position_sync.poll(&self.position, changed, false, tx);
        changed
    }

    #[cfg(test)]
    pub(crate) fn pending(&self) -> &[Request] {
        &self.pending
    }

    pub(crate) fn row_key(&self, unit: usize) -> String {
        format!("{}-u{unit}", self.content.key)
    }

    pub(crate) fn list_key(&self) -> String {
        format!("{}-rows", self.content.key)
    }

    /// The viewport's latest [`rune::ScrollPos`].
    pub fn scroll_pos(&self) -> rune::ScrollPos {
        self.position.scroll_pos()
    }

    /// The viewport's vertical scroll offset, as Rune last reported it.
    pub fn scroll_offset(&self) -> f32 {
        self.position.offset()
    }

    /// Whether the document has any selectable text (prose or tables).
    pub fn has_text(&self) -> bool {
        copy::has_selectable_text(&self.content)
    }

    /// The currently selected text belonging to this document, if any.
    pub fn selected_text(&self, sel: Option<&TextSelection>) -> Option<String> {
        if let Some(text) = self.copy_table_selection() {
            return Some(text);
        }
        if self.all_selected() && sel.is_some_and(|s| copy::reads_whole(&self.content, s)) {
            let text = self.copy_all();
            return (!text.is_empty()).then_some(text);
        }
        if copy::matches_expected(&self.content, sel)
            && let Some(text) = self.copy_keyboard()
            && !text.is_empty()
        {
            return Some(text);
        }
        let sel = sel?;
        if !copy::has_selection_in(&self.content, sel) {
            return None;
        }
        let text = self.content.copy(sel);
        (!text.is_empty()).then_some(text)
    }

    /// Whether `sel` currently selects the whole document.
    pub fn selects_whole(&self, sel: Option<&TextSelection>) -> bool {
        sel.is_some_and(|s| copy::reads_whole(&self.content, s))
    }

    /// Active keyboard selection range `(lo, hi)`, if any.
    pub fn keyboard_selection(&self) -> Option<(DocPos, DocPos)> {
        self.content.keyboard_range.get()
    }

    /// Active keyboard selection range `(lo, hi)` when `sel` still matches Rune's selection.
    pub fn keyboard_selection_for(&self, sel: Option<&TextSelection>) -> Option<(DocPos, DocPos)> {
        copy::matches_expected(&self.content, sel)
            .then(|| self.content.keyboard_range.get())
            .flatten()
    }

    /// Restores a previously saved keyboard selection range, ignoring invalid endpoints.
    pub fn restore_selection_range(&mut self, lo: DocPos, hi: DocPos, tx: &mut Tx) {
        let Some(lo) = caret::clamp_pos(&self.content, lo) else {
            return;
        };
        let Some(hi) = caret::clamp_pos(&self.content, hi) else {
            return;
        };
        if lo < hi {
            self.apply_caret(lo, hi, tx);
        }
    }

    /// Selects the entire document in Rune and arms model-backed whole-document copying.
    pub fn select_all_text(&mut self, tx: &mut Tx) {
        self.clear_table_selection();
        self.content.all.set(self.has_text());
        self.content.keyboard_range.set(None);
        self.content.expected_select.set(None);
        self.caret = caret::doc_bounds(&self.content);
        tx.select_all_text(self.list_key());
    }

    /// Clears model-backed keyboard, table cell-range, and select-all state on pointer interaction.
    /// Returns `true` when an active highlight was cleared and needs a commit.
    pub(crate) fn on_pointer_press(&mut self) -> bool {
        let had_keyboard = self.content.keyboard_range.get().is_some();
        let had_table = self.clear_table_selection();
        self.content.all.set(false);
        self.content.keyboard_range.set(None);
        self.content.expected_select.set(None);
        self.caret = None;
        had_keyboard || had_table
    }

    /// Reconciles model-backed keyboard and table selections when Rune's selection changes.
    /// Returns `true` when visible selection highlights were cleared and need a commit.
    pub(crate) fn on_selection_change(&mut self, sel: Option<&TextSelection>) -> bool {
        let cleared_table = sel.is_some() && self.clear_table_selection();
        if self.content.keyboard_range.get().is_some() {
            if copy::matches_expected(&self.content, sel) {
                return cleared_table;
            }
            self.clear_stale_keyboard_selection(sel);
            return true;
        }
        if self.content.all.get() && !sel.is_some_and(|s| copy::reads_whole(&self.content, s)) {
            self.content.all.set(false);
            self.caret = sel.and_then(|s| copy::span(&self.content, s));
        }
        cleared_table
    }

    fn clear_stale_keyboard_selection(&mut self, sel: Option<&TextSelection>) {
        self.content.keyboard_range.set(None);
        self.content.expected_select.set(None);
        self.caret = sel.and_then(|s| copy::span(&self.content, s));
    }

    pub(crate) fn sync_caret_from_selection(&mut self, sel: Option<&TextSelection>) {
        if self.content.all.get() {
            if sel.is_some_and(|s| copy::reads_whole(&self.content, s)) {
                return;
            }
            self.content.all.set(false);
            self.caret = sel.and_then(|s| copy::span(&self.content, s));
            return;
        }
        if self.content.keyboard_range.get().is_some() {
            if copy::matches_expected(&self.content, sel) {
                return;
            }
            self.clear_stale_keyboard_selection(sel);
            return;
        }
        if let Some(span) = sel.and_then(|s| copy::span(&self.content, s)) {
            self.caret = Some(span);
        }
    }

    pub(crate) fn caret(&self) -> Option<(DocPos, DocPos)> {
        self.caret
    }

    pub(crate) fn caret_or_selection(
        &self,
        sel: Option<&TextSelection>,
    ) -> Option<(DocPos, DocPos)> {
        if let Some(pair) = self.caret {
            return Some(pair);
        }
        if let Some(span) = sel.and_then(|s| copy::span(&self.content, s)) {
            return Some(span);
        }
        let (start, _) = caret::doc_bounds(&self.content)?;
        Some((start, start))
    }

    /// Returns the active non-empty selection endpoints `(anchor, head)` from keyboard,
    /// select-all, or pointer drag selection.
    pub(crate) fn active_selection(&self, sel: Option<&TextSelection>) -> Option<(DocPos, DocPos)> {
        if let Some((lo, hi)) = self.content.keyboard_range.get()
            && lo < hi
        {
            return Some((lo, hi));
        }
        if let Some((anchor, head)) = self.caret
            && anchor != head
        {
            return Some((anchor, head));
        }
        sel.and_then(|s| copy::span(&self.content, s))
            .filter(|(a, b)| a < b)
    }

    pub(crate) fn apply_caret(&mut self, anchor: DocPos, head: DocPos, tx: &mut Tx) {
        self.clear_table_selection();
        let (Some(anchor), Some(head)) = (
            caret::clamp_pos(&self.content, anchor),
            caret::clamp_pos(&self.content, head),
        ) else {
            self.on_pointer_press();
            tx.clear_text_selection();
            return;
        };
        self.caret = Some((anchor, head));
        self.content.all.set(false);
        let (lo, hi) = if anchor <= head {
            (anchor, head)
        } else {
            (head, anchor)
        };
        if lo < hi {
            self.apply_nonempty_range(lo, hi, tx);
        } else {
            self.content.keyboard_range.set(None);
            self.content.expected_select.set(None);
            tx.clear_text_selection();
        }
    }

    fn apply_nonempty_range(&mut self, lo: DocPos, hi: DocPos, tx: &mut Tx) {
        let prev_expected = self.content.expected_select.get();
        let already_synced = copy::matches_expected(&self.content, tx.text_selection());
        self.content.keyboard_range.set(Some((lo, hi)));
        if let Some((next, selector, range)) = self.first_nonempty_rune_select(lo, hi) {
            self.content.expected_select.set(Some(next));
            if !(already_synced && prev_expected == Some(next)) {
                tx.select_text(selector, range);
            }
        } else {
            self.content.expected_select.set(None);
            if !(already_synced && prev_expected.is_none()) {
                tx.clear_text_selection();
            }
        }
    }

    fn text_selector(&self, unit: usize) -> String {
        format!("{}/t", self.row_key(unit))
    }

    fn cell_selector(&self, unit: usize, dr: usize, col: usize) -> String {
        let row = self.row_key(unit);
        if self.content.is_virtualized_table(unit) {
            format!(
                "{row}/{row}-table/{row}-tscroll-{}/{row}-trows/{row}-tr{dr}/r{dr}c{col}",
                self.content.scroll_gen
            )
        } else {
            format!(
                "{row}/{row}-table/{row}-tscroll-{}/r{dr}c{col}",
                self.content.scroll_gen
            )
        }
    }

    fn first_nonempty_rune_select(
        &self,
        lo: DocPos,
        hi: DocPos,
    ) -> Option<(ExpectedSelect, String, Range<usize>)> {
        let last = hi.unit.min(self.content.doc.units.len().saturating_sub(1));
        for unit in lo.unit..=last {
            if let Some(r) = caret::unit_local_range(&self.content, lo, hi, unit) {
                let expected = ExpectedSelect::Unit(unit, r.start, r.end);
                return Some((expected, self.text_selector(unit), r));
            }
            if caret::is_table_selected(lo, hi, unit)
                && let Some((dr, c, len)) = copy::first_table_cell(&self.content, unit)
            {
                let expected = ExpectedSelect::Cell(unit, dr, c, 0, len);
                return Some((expected, self.cell_selector(unit, dr, c), 0..len));
            }
        }
        None
    }

    pub(crate) fn copy_keyboard(&self) -> Option<String> {
        let (lo, hi) = self.content.keyboard_range.get()?;
        if lo >= hi {
            return None;
        }
        let text = copy::copy_range(&self.content, lo, hi);
        (!text.is_empty()).then_some(text)
    }

    pub(crate) fn copy_keyboard_if_valid(&mut self, sel: Option<&TextSelection>) -> Option<String> {
        self.content.keyboard_range.get()?;
        if copy::matches_expected(&self.content, sel) {
            return self.copy_keyboard();
        }
        self.clear_stale_keyboard_selection(sel);
        None
    }

    /// Paint-only highlight range for text unit `unit` when part of a multi-unit keyboard
    /// selection (omitting the unit that Rune natively highlights to avoid double-blending).
    pub(crate) fn unit_highlight(&self, unit: usize) -> Option<Range<usize>> {
        let (lo, hi) = self.content.keyboard_range.get()?;
        let r = caret::unit_local_range(&self.content, lo, hi, unit)?;
        if self.content.expected_select.get() == Some(ExpectedSelect::Unit(unit, r.start, r.end)) {
            return None;
        }
        Some(r)
    }

    /// Paint-only highlight range for a table body cell when part of a keyboard selection.
    pub(crate) fn cell_highlight(
        &self,
        unit: usize,
        (dr, col): (usize, usize),
        len: usize,
    ) -> Option<Range<usize>> {
        if len == 0 {
            return None;
        }
        let (lo, hi) = self.content.keyboard_range.get()?;
        if !caret::is_table_selected(lo, hi, unit) {
            return None;
        }
        if self.content.expected_select.get() == Some(ExpectedSelect::Cell(unit, dr, col, 0, len)) {
            return None;
        }
        Some(0..len)
    }

    /// Scrolls the document viewport to the top (`end == false`) or bottom (`end == true`).
    pub fn scroll_to_edge(&self, end: bool, tx: &mut Tx) {
        self.position
            .go_step(if end { f64::INFINITY } else { 0.0 }, tx);
    }

    pub fn scroll_key(&self) -> String {
        format!("{}-scroll", self.content.key)
    }

    /// The matches of the open find.
    pub fn matches(&self) -> &[Match] {
        &self.matches
    }

    /// The selected match.
    pub fn current_match(&self) -> Option<Match> {
        self.current.map(|c| self.matches[c])
    }

    fn run_find(&self) -> Vec<Match> {
        if self.query.is_empty() {
            return Vec::new();
        }
        let index = self.index.get_or_init(|| {
            Index::new(
                self.content
                    .doc
                    .units
                    .iter()
                    .enumerate()
                    .filter(|(_, u)| searchable(&u.kind))
                    .map(|(i, u)| (i, self.shown(i).0, u.copy_text.ends_with('\n'))),
            )
        });
        index.find(&self.query)
    }

    fn select_current(&mut self) {
        let Some(m) = self.current.map(|c| self.matches[c]) else {
            return;
        };
        let lo = DocPos::new(m.start.unit, m.start.offset);
        let hi = DocPos::new(m.end.unit, m.end.offset);
        let reveal_unit =
            self.first_nonempty_rune_select(lo, hi)
                .map_or(m.start.unit, |(expected, _, _)| match expected {
                    ExpectedSelect::Unit(u, _, _) | ExpectedSelect::Cell(u, _, _, _, _) => u,
                });
        self.pending
            .push(Request::Reveal(self.row_key(reveal_unit)));
        self.pending.push(Request::Select(lo, hi));
    }

    /// Copying the whole document, as Ctrl+A then Ctrl+C takes it: every unit's copy text.
    pub fn copy_all(&self) -> String {
        self.content.copy_all()
    }

    /// What copying `sel` takes, by Strata's rule.
    pub fn copy_selection(&self, sel: &TextSelection) -> String {
        self.content.copy(sel)
    }

    /// Active sort specification for table unit `unit` (empty when unsorted or not a table).
    pub fn table_sort(&self, unit: usize) -> Vec<(usize, SortDir)> {
        self.content.ensure_table(unit);
        self.content
            .tables
            .borrow()
            .get(&unit)
            .map(|t| t.sort().to_vec())
            .unwrap_or_default()
    }

    /// Active column widths for table unit `unit`, once laid out or resized.
    pub fn table_column_widths(&self, unit: usize) -> Option<Vec<f32>> {
        self.content
            .tables
            .borrow()
            .get(&unit)
            .and_then(TableState::column_widths)
    }

    /// Displayed body row source indices for table unit `unit`.
    pub fn table_row_order(&self, unit: usize) -> Option<Vec<usize>> {
        let UnitKind::Table { .. } = &self.content.doc.units.get(unit)?.kind else {
            return None;
        };
        Some(self.content.table_body_rows(unit))
    }

    pub(crate) fn prepare_table(
        &self,
        unit: usize,
        fonts: TableFonts,
        room: Option<f32>,
    ) -> Option<TableSnapshot> {
        let UnitKind::Table { rows, .. } = &self.content.doc.units.get(unit)?.kind else {
            return None;
        };
        let mut tables = self.content.tables.borrow_mut();
        let table = tables.entry(unit).or_insert_with(|| TableState::new(rows));
        let widths = table.resolve_widths(rows, fonts, room);
        Some(TableSnapshot {
            scroll_gen: self.content.scroll_gen,
            header: table.header,
            virtualized: table.is_virtualized(),
            widths,
            sort: table.sort().to_vec(),
            order: table.order().to_vec(),
            selected: table.selected_range(),
            layout: table.layout.clone(),
            feed: table.feed.clone(),
            bar: table.bar.clone(),
            vbar: table.vbar.clone(),
            strip_x: table.strip_x.clone(),
        })
    }

    pub(crate) fn table_row_snapshot(&self, unit: usize, dr: usize) -> Option<TableRowSnapshot> {
        let tables = self.content.tables.borrow();
        let table = tables.get(&unit)?;
        let &src_offset = table.order().get(dr)?;
        Some(TableRowSnapshot {
            src: usize::from(table.header) + src_offset as usize,
            widths: table.drawn().to_vec(),
            selected: table.selected_range(),
            layout: table.layout.clone(),
        })
    }

    pub(crate) fn click_table_header(&mut self, unit: usize, column: usize, tx: &mut Tx) {
        let Some(UnitKind::Table { rows, .. }) = self.content.doc.units.get(unit).map(|u| &u.kind)
        else {
            return;
        };
        let shift = tx.mods().shift;
        let scroll_reset = {
            let mut tables = self.content.tables.borrow_mut();
            let table = tables.entry(unit).or_insert_with(|| TableState::new(rows));
            table.click_header(rows, column, shift);
            table.is_virtualized().then(|| table.feed.get().offset[0])
        };
        if let Some(x) = scroll_reset {
            let key = format!("{}-tscroll-{}", self.row_key(unit), self.content.scroll_gen);
            tx.scroll_to_instant(key, x, 0.0);
        }
        tx.clear_text_selection();
        self.on_pointer_press();
    }

    pub(crate) fn drag_table_cells(&mut self, unit: usize, d: &Drag, tx: &mut Tx) -> bool {
        if !matches!(
            self.content.doc.units.get(unit).map(|u| &u.kind),
            Some(UnitKind::Table { .. })
        ) {
            return false;
        }
        match d.phase {
            Phase::Down => {
                tx.focus(self.view_key().to_owned(), false);
                tx.clear_text_selection();
                let mut changed = self.clear_non_table_selections();
                changed |= self.clear_other_table_selections(unit);
                self.content.ensure_table(unit);
                if let Some(table) = self.content.tables.borrow_mut().get_mut(&unit) {
                    changed |= table.press_cell(d.x, d.y, tx.mods().shift);
                }
                changed
            }
            Phase::Move => self
                .content
                .tables
                .borrow_mut()
                .get_mut(&unit)
                .is_some_and(|t| t.drag_cell(d.x, d.y)),
            Phase::Up if d.cancelled() => self
                .content
                .tables
                .borrow_mut()
                .get_mut(&unit)
                .is_some_and(TableState::clear_selection),
            Phase::Up => self
                .content
                .tables
                .borrow_mut()
                .get_mut(&unit)
                .is_some_and(|t| t.drag_cell(d.x, d.y)),
        }
    }

    fn clear_non_table_selections(&mut self) -> bool {
        let had_keyboard = self.content.keyboard_range.get().is_some();
        self.content.all.set(false);
        self.content.keyboard_range.set(None);
        self.content.expected_select.set(None);
        self.caret = None;
        had_keyboard
    }

    fn clear_other_table_selections(&mut self, keep: usize) -> bool {
        let mut had_range = false;
        for (&unit, table) in self.content.tables.borrow_mut().iter_mut() {
            if unit != keep {
                had_range |= table.clear_selection();
            }
        }
        had_range
    }

    /// Clears any active cell-range selection across embedded tables.
    /// Returns `true` when a visible cell-range highlight was cleared.
    pub(crate) fn clear_table_selection(&mut self) -> bool {
        let mut had_range = false;
        for table in self.content.tables.borrow_mut().values_mut() {
            had_range |= table.clear_selection();
        }
        had_range
    }

    /// Active rectangular cell-range selection formatted as TSV, if any table holds one.
    pub(crate) fn copy_table_selection(&self) -> Option<String> {
        let tables = self.content.tables.borrow();
        for (&unit, table) in tables.iter() {
            if let Some(UnitKind::Table { rows, .. }) =
                self.content.doc.units.get(unit).map(|u| &u.kind)
                && let Some(text) = table.copy_selected_range(rows)
            {
                return Some(text);
            }
        }
        None
    }

    pub(crate) fn begin_table_resize(&mut self, unit: usize, column: usize) -> f32 {
        self.on_pointer_press();
        let Some(UnitKind::Table { rows, .. }) = self.content.doc.units.get(unit).map(|u| &u.kind)
        else {
            return table::MIN_WIDTH;
        };
        let mut tables = self.content.tables.borrow_mut();
        let table = tables.entry(unit).or_insert_with(|| TableState::new(rows));
        table.begin_resize(column)
    }

    pub(crate) fn cancel_table_resize(&mut self, unit: usize) {
        if let Some(table) = self.content.tables.borrow_mut().get_mut(&unit) {
            table.cancel_resize();
        }
    }

    pub(crate) fn finish_table_resize(&mut self, unit: usize, column: usize, width: f32) {
        let Some(UnitKind::Table { rows, .. }) = self.content.doc.units.get(unit).map(|u| &u.kind)
        else {
            return;
        };
        let mut tables = self.content.tables.borrow_mut();
        let table = tables.entry(unit).or_insert_with(|| TableState::new(rows));
        table.finish_resize(column, width);
    }

    pub(crate) fn set_table_column_width(&mut self, unit: usize, column: usize, width: f32) {
        let Some(UnitKind::Table { rows, .. }) = self.content.doc.units.get(unit).map(|u| &u.kind)
        else {
            return;
        };
        let mut tables = self.content.tables.borrow_mut();
        let table = tables.entry(unit).or_insert_with(|| TableState::new(rows));
        table.set_column_width(column, width);
    }

    pub(crate) fn fit_table_column(&mut self, unit: usize, column: usize) {
        if let Some(table) = self.content.tables.borrow_mut().get_mut(&unit) {
            table.fit_column(column);
        }
    }

    #[cfg(test)]
    pub(crate) fn table_bar(&self, unit: usize) -> Option<Bar> {
        self.content
            .tables
            .borrow()
            .get(&unit)
            .map(|t| t.bar.clone())
    }

    #[cfg(test)]
    pub(crate) fn table_vbar(&self, unit: usize) -> Option<Bar> {
        self.content
            .tables
            .borrow()
            .get(&unit)
            .map(|t| t.vbar.clone())
    }

    #[cfg(test)]
    pub(crate) fn table_selected_range(&self, unit: usize) -> Option<CellRange> {
        self.content
            .tables
            .borrow()
            .get(&unit)
            .and_then(TableState::selected_range)
    }

    #[cfg(test)]
    pub(crate) fn table_is_manually_sized(&self, unit: usize) -> bool {
        self.content
            .tables
            .borrow()
            .get(&unit)
            .is_some_and(TableState::is_manually_sized)
    }
}

/// Resolved per-frame table layout and sort snapshot handed to `table::render`.
pub(crate) struct TableSnapshot {
    pub(crate) scroll_gen: u64,
    pub(crate) header: bool,
    pub(crate) virtualized: bool,
    pub(crate) widths: Vec<f32>,
    pub(crate) sort: Vec<(usize, SortDir)>,
    pub(crate) order: Vec<u32>,
    pub(crate) selected: Option<CellRange>,
    pub(crate) layout: TableLayout,
    pub(crate) feed: ScrollFeed,
    pub(crate) bar: Bar,
    pub(crate) vbar: Bar,
    pub(crate) strip_x: Live<[f32; 2]>,
}

/// Per-row layout snapshot used when a virtualized embedded table mounts a body row on demand.
pub(crate) struct TableRowSnapshot {
    pub(crate) src: usize,
    pub(crate) widths: Vec<f32>,
    pub(crate) selected: Option<CellRange>,
    pub(crate) layout: TableLayout,
}

/// Whether find searches a unit of this kind.
pub(crate) fn searchable(kind: &UnitKind) -> bool {
    matches!(
        kind,
        UnitKind::Heading(_)
            | UnitKind::Paragraph
            | UnitKind::ListItem { .. }
            | UnitKind::ListChild { .. }
            | UnitKind::Quote
            | UnitKind::Code { .. }
    )
}

/// Whether a unit is a code block's first line of its block (where Copy code goes).
pub(crate) fn has_copy_button(u: &Unit) -> bool {
    u.first && matches!(u.kind, UnitKind::Code { .. })
}

fn shown_for(u: &Unit) -> Option<Shown> {
    let mut inserts = math_inserts(&u.text, &u.spans);
    if has_copy_button(u) {
        let at = u.text.find('\n').unwrap_or(u.text.len());
        inserts.push(Insert {
            old: at..at,
            new: BUTTON_ROOM.into(),
            copy: String::new(),
        });
    }
    (!inserts.is_empty()).then(|| Shown::with(&u.text, &u.spans, inserts))
}

impl HostedPreview for DocumentState {
    fn document_view(&self) -> Option<DocumentView> {
        self.source_available.then_some(DocumentView::Rendered)
    }

    fn wrap(&self) -> Option<bool> {
        self.wrap
    }

    fn searchable(&self) -> bool {
        self.searchable
    }

    fn find(&mut self, query: &str) {
        self.query = query.to_owned();
        self.matches = self.run_find();
        self.current = (!self.matches.is_empty()).then_some(0);
        // Each edit to the query clears the selection; the first match then takes it.
        self.pending.clear();
        self.pending.push(Request::Clear);
        self.on_pointer_press();
        self.select_current();
    }

    fn find_step(&mut self, forward: bool) {
        let n = self.matches.len();
        if n == 0 {
            return;
        }
        self.current = Some(match self.current {
            Some(c) if forward => (c + 1) % n,
            Some(c) => (c + n - 1) % n,
            None => 0,
        });
        self.pending.retain(|r| *r == Request::Clear);
        self.on_pointer_press();
        self.select_current();
    }

    fn find_status(&self) -> Option<FindStatus> {
        Some(FindStatus {
            current: self.current.map(|c| c + 1),
            total: self.matches.len(),
        })
    }

    fn find_end(&mut self) {
        // The selected match stays selected for Ctrl+C.
        self.query.clear();
        self.matches.clear();
        self.current = None;
    }
}
