// SPDX-License-Identifier: MIT

use std::collections::HashSet;

use crate::collection::element::CollectionState;
use crate::collection::selection::{CursorGone, SyncRule};
use crate::contract::{EntryId, EntrySource, ListEntry, ListSource};
use crate::scroll::{Bar, ScrollFeed};
use crate::viewers::archive::controllers;

/// One staged item as the panel lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct BasketRow {
    pub entry: ListEntry,
    /// Where the item is, as the row's second line shows it.
    pub origin: String,
    /// Its size or item count, at the row's trailing edge; empty while unknown.
    pub detail: String,
    /// What assistive technology reads after the row's name; empty for nothing.
    pub described: String,
}

/// A row's text beside its name.
#[derive(Debug)]
struct RowText {
    origin: String,
    detail: String,
    described: String,
}

/// The panel's state: whether it shows, its rows, and their selection.
#[derive(Debug)]
pub struct BasketState {
    open: bool,
    source: ListSource,
    texts: Vec<RowText>,
    pub coll: CollectionState,
    version: u64,
    bar: Bar,
    feed: ScrollFeed,
    drop_hover: bool,
    focus_within: bool,
}

impl Default for BasketState {
    fn default() -> Self {
        Self::new()
    }
}

impl BasketState {
    pub fn new() -> Self {
        let mut coll = CollectionState::new();
        coll.controllers.pointer = Some(Box::new(controllers::ArchivePointer::default()));
        coll.controllers.keyboard = Some(Box::<controllers::ArchiveKeys>::default());
        BasketState {
            open: false,
            source: ListSource::default(),
            texts: Vec::new(),
            coll,
            version: 0,
            bar: Bar::new(),
            feed: ScrollFeed::new(),
            drop_hover: false,
            focus_within: false,
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn set_open(&mut self, open: bool) {
        self.open = open;
        if !open {
            self.drop_hover = false;
            self.focus_within = false;
            self.coll.end_gestures();
        }
    }

    pub fn len(&self) -> usize {
        self.source.len()
    }

    pub fn is_empty(&self) -> bool {
        self.source.is_empty()
    }

    /// Lists `rows`. A selected row that stayed keeps its selection; the cursor of a row that
    /// left goes to its neighbour.
    pub fn set_rows(&mut self, rows: Vec<BasketRow>) {
        let kept: HashSet<EntryId> = rows.iter().map(|row| row.entry.id).collect();
        self.coll
            .before_removal(&self.source, |id| !kept.contains(&id));
        let (entries, texts) = rows
            .into_iter()
            .map(|row| {
                let text = RowText {
                    origin: row.origin,
                    detail: row.detail,
                    described: row.described,
                };
                (row.entry, text)
            })
            .unzip();
        self.source.replace(entries);
        self.texts = texts;
        self.version = self.version.wrapping_add(1);
        self.coll
            .selection
            .sync(&self.source, SyncRule::complete(CursorGone::Neighbor));
        self.coll.note_selection(&self.source);
    }

    /// Puts the cursor on the first row when no row has it: the keyboard arriving.
    pub fn enter(&mut self) {
        if self.source.is_empty() || self.cursor().is_some() {
            return;
        }
        self.coll.selection.select_only(&self.source, 0);
        self.coll.keyboard_moved();
        self.coll.note_selection(&self.source);
    }

    /// The row the cursor is on.
    pub fn cursor(&self) -> Option<EntryId> {
        let index = self.coll.selection.cursor_index(&self.source)?;
        Some(self.source.id_at(index))
    }

    /// The selected rows, in the order listed.
    pub fn selected(&self) -> Vec<EntryId> {
        self.coll.selection.selected_ids(&self.source)
    }

    /// What a command on the list acts on: the selected rows, else the cursor's.
    pub fn targets(&self) -> Vec<EntryId> {
        let selected = self.selected();
        if selected.is_empty() {
            self.cursor().into_iter().collect()
        } else {
            selected
        }
    }

    /// Narrows a selection of several rows to the cursor's row. `false` when there was no such
    /// selection to narrow.
    pub fn collapse_selection(&mut self) -> bool {
        if self.coll.selection.len() < 2 {
            return false;
        }
        let keep = self.coll.selection.cursor_index(&self.source).unwrap_or(0);
        self.coll.selection.select_only(&self.source, keep);
        self.coll.note_selection(&self.source);
        true
    }

    /// Whether a drag the panel accepts is over it.
    pub fn drop_hovered(&self) -> bool {
        self.drop_hover
    }

    pub(super) fn set_drop_hover(&mut self, on: bool) {
        self.drop_hover = on;
    }

    /// Whether the keyboard is in the panel.
    pub fn focus_within(&self) -> bool {
        self.focus_within
    }

    pub(super) fn set_focus_within(&mut self, on: bool) {
        self.focus_within = on;
    }

    pub(super) fn source(&self) -> &ListSource {
        &self.source
    }

    pub(super) fn parts_mut(&mut self) -> (&ListSource, &mut CollectionState) {
        (&self.source, &mut self.coll)
    }

    pub(super) fn version(&self) -> u64 {
        self.version
    }

    pub(super) fn bar(&self) -> &Bar {
        &self.bar
    }

    pub(super) fn feed(&self) -> &ScrollFeed {
        &self.feed
    }

    pub(super) fn row_text(&self, index: usize) -> (&str, &str) {
        self.texts
            .get(index)
            .map_or(("", ""), |text| (&text.origin, &text.detail))
    }

    pub(super) fn described(&self, index: usize) -> Option<String> {
        self.texts
            .get(index)
            .map(|text| text.described.clone())
            .filter(|described| !described.is_empty())
    }
}
