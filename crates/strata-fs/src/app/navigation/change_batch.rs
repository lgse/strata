// SPDX-License-Identifier: MIT

//! Applies many monitor changes to a column in one pass over its entries.

use std::{cmp::Ordering, collections::HashMap, sync::Arc};

use crate::{
    model::{FileEntry, Location},
    services::DirectoryChange,
};

use super::{
    ColumnState, EntrySplice, EntrySpliceApplication, NavigationState, compare_entries,
    merge_entries,
    monitored::{inherit_loaded_details, same_file_moved},
};

impl NavigationState {
    /// Leaves the listing as `changes` would one at a time, but costs one pass however many
    /// there are.
    ///
    /// Two results may differ: which neighbour takes over from a removed cursor entry, as every
    /// removal is known by then, and where a changed entry lands among those it now ties with.
    pub fn apply_changes_batch(
        &mut self,
        depth: usize,
        changes: Vec<DirectoryChange>,
    ) -> EntrySpliceApplication {
        if changes.is_empty() {
            return None;
        }
        let preserve_fill = self.preserve_fill_on_removal;
        let column = self.columns.get_mut(depth)?;
        let mut batch = ChangeBatch::new(column, &changes);
        for change in changes {
            match change {
                DirectoryChange::Upsert(entry) => batch.upsert(entry),
                DirectoryChange::Remove(location) => {
                    let replace_selection = !self.selectionless_removals.remove(&location);
                    batch.remove(&location, replace_selection);
                }
                DirectoryChange::Move { from, entry } => batch.relocate(&from, entry),
                DirectoryChange::Rescan => {}
            }
        }
        batch.finish(preserve_fill)
    }
}

/// One location the batch names: what the column listed there, and what it lists afterwards.
#[derive(Default)]
struct Touched {
    original: Option<(usize, Arc<FileEntry>)>,
    /// Later rows of the same location, which a provider may repeat.
    repeats: Vec<usize>,
    /// A removal takes the repeats too; other changes concern the first row alone.
    drops_repeats: bool,
    current: Option<Arc<FileEntry>>,
    /// When the entry was last added anew, so ties keep the order the changes came in.
    added: Option<usize>,
}

/// What becomes of an entry the column already lists.
enum Fate {
    Removed,
    Replaced(Arc<FileEntry>),
}

#[derive(Clone)]
enum Cursor {
    None,
    On(Location),
    /// Its entry left the listing, so the nearest remaining one takes over.
    Replaced,
}

struct ChangeBatch<'a> {
    column: &'a mut ColumnState,
    touched: HashMap<Location, Touched>,
    added: usize,
    cursor: Cursor,
}

impl<'a> ChangeBatch<'a> {
    fn new(column: &'a mut ColumnState, changes: &[DirectoryChange]) -> Self {
        let mut touched = HashMap::<Location, Touched>::with_capacity(changes.len());
        for change in changes {
            match change {
                DirectoryChange::Upsert(entry) => {
                    touched.entry(entry.location.clone()).or_default();
                }
                DirectoryChange::Remove(location) => {
                    touched.entry(location.clone()).or_default();
                }
                DirectoryChange::Move { from, entry } => {
                    touched.entry(from.clone()).or_default();
                    touched.entry(entry.location.clone()).or_default();
                }
                DirectoryChange::Rescan => {}
            }
        }
        for (position, entry) in column.entries.iter().enumerate() {
            let Some(touched) = touched.get_mut(&entry.location) else {
                continue;
            };
            if touched.original.is_some() {
                touched.repeats.push(position);
            } else {
                touched.original = Some((position, entry.clone()));
                touched.current = Some(entry.clone());
            }
        }
        Self {
            cursor: column.cursor_location().map_or(Cursor::None, Cursor::On),
            column,
            touched,
            added: 0,
        }
    }

    fn list(&mut self, entry: FileEntry) {
        let touched = self.touched.entry(entry.location.clone()).or_default();
        if touched.current.is_none() {
            self.added += 1;
            touched.added = Some(self.added);
        }
        touched.current = Some(Arc::new(entry));
    }

    fn listed(&self, location: &Location) -> Option<&Arc<FileEntry>> {
        self.touched.get(location)?.current.as_ref()
    }

    fn unlist(&mut self, location: &Location) {
        if let Some(touched) = self.touched.get_mut(location) {
            touched.current = None;
        }
    }

    fn cursor_on(&self, location: &Location) -> bool {
        matches!(&self.cursor, Cursor::On(cursor) if cursor == location)
    }

    fn upsert(&mut self, entry: FileEntry) {
        match self.listed(&entry.location) {
            Some(current) if **current == entry => return,
            Some(_) => {}
            None => self
                .column
                .selected_locations
                .excludes_new(entry.location.clone()),
        }
        self.list(entry);
    }

    fn remove(&mut self, location: &Location, replace_selection: bool) {
        if let Some(touched) = self.touched.get_mut(location) {
            touched.drops_repeats = true;
        }
        if self.listed(location).is_none() {
            // Listed again later in the batch, it is a new entry to a full selection.
            self.column
                .selected_locations
                .excludes_new(location.clone());
            return;
        }
        self.unlist(location);
        self.column.selected_locations.remove(location);
        // Otherwise the cursor waits for the entry, which the batch may list again.
        if replace_selection && self.cursor_on(location) {
            self.cursor = Cursor::Replaced;
        }
    }

    fn relocate(&mut self, from: &Location, mut entry: FileEntry) {
        if let Some(previous) = self.listed(from)
            && same_file_moved(previous, &entry)
        {
            inherit_loaded_details(&mut entry, previous);
        }
        // A hidden destination leaves the filtered view, so the cursor moves as on removal.
        let hides = entry.is_hidden && !self.column.preferences.show_hidden;
        let follow = (!hides).then(|| entry.location.clone());
        self.column.follow_moved_selection(from, follow.as_ref());
        self.unlist(from);
        if self.cursor_on(from) {
            self.cursor = follow.map_or(Cursor::Replaced, Cursor::On);
        }
        self.list(entry);
    }

    /// The fates of listed entries by position, and the entries to merge in.
    fn settle(
        touched: HashMap<Location, Touched>,
        column: &ColumnState,
    ) -> (Vec<(usize, Fate)>, Vec<Arc<FileEntry>>) {
        let mut fates = Vec::new();
        let mut incoming = Vec::new();
        for touched in touched.into_values() {
            if touched.drops_repeats {
                let repeats = touched.repeats.into_iter();
                fates.extend(repeats.map(|position| (position, Fate::Removed)));
            }
            let added = touched.added;
            match (touched.original, touched.current) {
                (Some((position, original)), Some(current)) => {
                    let stays = added.is_none()
                        && compare_entries(&original, &current, column.preferences)
                            == Ordering::Equal;
                    if !stays {
                        fates.push((position, Fate::Removed));
                        incoming.push((added, current));
                    } else if original != current {
                        fates.push((position, Fate::Replaced(current)));
                    }
                }
                (Some((position, _)), None) => fates.push((position, Fate::Removed)),
                (None, Some(current)) => incoming.push((added, current)),
                (None, None) => {}
            }
        }
        fates.sort_unstable_by_key(|&(position, _)| position);
        incoming.sort_unstable_by_key(|&(added, _)| added);
        let incoming = incoming.into_iter().map(|(_, entry)| entry).collect();
        (fates, incoming)
    }

    fn finish(self, preserve_fill: bool) -> EntrySpliceApplication {
        let Self {
            column,
            touched,
            cursor,
            ..
        } = self;
        let (fates, incoming) = Self::settle(touched, column);
        if fates.is_empty() && incoming.is_empty() {
            return None;
        }
        let mut kept = KeptEntries::split(
            std::mem::take(&mut column.entries),
            fates,
            column.selected.unwrap_or_default(),
        );
        column.entries = kept.entries;
        let cursor = match cursor {
            Cursor::None => None,
            Cursor::On(location) => Some(location),
            Cursor::Replaced => column
                .neighbour_after_removal(kept.before_cursor, preserve_fill)
                .map(|position| column.entries[position].location.clone()),
        };
        if !incoming.is_empty() {
            let entries = std::mem::take(&mut column.entries);
            let (merged, insertions) = merge_entries(entries, incoming, column.preferences);
            column.entries = merged;
            kept.splices
                .extend(insertions.into_iter().map(|insertion| EntrySplice {
                    position: insertion.position,
                    removed: 0,
                    entries: insertion.entries,
                }));
        }
        column.selected = cursor.and_then(|location| column.scan_position(&location));
        column.invalidate_spliced_entry_indexes();
        column.retain_selected_locations(false);
        column.settle_listed_state();
        Some((kept.splices, column.selected))
    }
}

/// The listed entries a batch leaves in place, and the splices that lead to them.
struct KeptEntries {
    entries: Vec<Arc<FileEntry>>,
    splices: Vec<EntrySplice>,
    before_cursor: usize,
}

impl KeptEntries {
    fn split(
        entries: Vec<Arc<FileEntry>>,
        fates: Vec<(usize, Fate)>,
        cursor_position: usize,
    ) -> Self {
        let mut kept = Self {
            entries: Vec::with_capacity(entries.len()),
            splices: Vec::new(),
            before_cursor: 0,
        };
        let mut fates = fates.into_iter().peekable();
        for (position, entry) in entries.into_iter().enumerate() {
            if position == cursor_position {
                kept.before_cursor = kept.entries.len();
            }
            match fates.next_if(|&(touched, _)| touched == position) {
                None => kept.entries.push(entry),
                Some((_, Fate::Removed)) => kept.splice(None),
                Some((_, Fate::Replaced(entry))) => kept.splice(Some(entry)),
            }
        }
        kept
    }

    /// Takes the next listed entry out, putting `replacement` in its place.
    fn splice(&mut self, replacement: Option<Arc<FileEntry>>) {
        let position = self.entries.len();
        let splice = match self
            .splices
            .last_mut()
            .filter(|splice| splice.position + splice.entries.len() == position)
        {
            Some(splice) => splice,
            None => {
                self.splices.push(EntrySplice {
                    position,
                    removed: 0,
                    entries: Vec::new(),
                });
                self.splices.last_mut().expect("pushed above")
            }
        };
        splice.removed += 1;
        splice.entries.extend(replacement.clone());
        self.entries.extend(replacement);
    }
}
