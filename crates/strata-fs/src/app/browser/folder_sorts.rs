// SPDX-License-Identifier: MIT

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    rc::Rc,
};

use gio::glib;

use crate::{
    app::navigation::{EntrySplice, FolderSortResolver, sort_metadata_missing},
    model::{FolderSort, Location, MetadataValue, SortKey, ViewPreferences},
    services::{MetadataUpdate, RequestId},
};

use super::{Browser, BrowserEvent};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum SortOrigin {
    Chosen,
    /// Follows a saved sort, the default, or a column load; saves nothing.
    Followed,
}

struct MediaProbed {
    directory: RequestId,
    key: SortKey,
    locations: HashSet<Location>,
}

pub(super) struct MediaSortBatch {
    fill_request: RequestId,
    locations: Vec<Location>,
    seen_updates: HashSet<Location>,
    resolved_any: bool,
}

impl MediaSortBatch {
    pub(super) fn resolved_any(&self) -> bool {
        self.resolved_any
    }
}

fn update_resolves_media_sort_key(key: SortKey, update: &MetadataUpdate) -> bool {
    match key {
        SortKey::Duration => matches!(update.duration_seconds, MetadataValue::Known(_)),
        SortKey::Dimensions => matches!(update.image_dimensions, MetadataValue::Known(_)),
        _ => false,
    }
}

/// Phase-1 stat-only updates leave media fields `Unknown`; only settled media
/// probes or failed stat queries (`unknown_update`) count as probed on truncation.
fn update_probed_media_sort_key(key: SortKey, update: &MetadataUpdate) -> bool {
    let media_settled = match key {
        SortKey::Duration => update.duration_seconds != MetadataValue::Unknown,
        SortKey::Dimensions => update.image_dimensions != MetadataValue::Unknown,
        _ => false,
    };
    let stat_failed = update.size == MetadataValue::Unknown
        && update.modified_unix_seconds == MetadataValue::Unknown
        && update.mode == MetadataValue::Unknown;
    media_settled || stat_failed
}

#[derive(Default)]
pub(super) struct SortResync {
    pending: Cell<bool>,
    first: Cell<Option<usize>>,
    scheduled: Cell<bool>,
    attempted: RefCell<Vec<(usize, ViewPreferences)>>,
    media_changes: RefCell<HashMap<usize, (RequestId, RequestId)>>,
    media_probed: RefCell<HashMap<usize, MediaProbed>>,
    media_batches: RefCell<HashMap<usize, MediaSortBatch>>,
}

impl SortResync {
    pub(super) fn media_revision(&self, depth: usize, directory: RequestId) -> Option<RequestId> {
        self.media_changes
            .borrow()
            .get(&depth)
            .and_then(|&(request, revision)| (request == directory).then_some(revision))
    }

    pub(super) fn finish_media_revision(&self, depth: usize, revision: Option<RequestId>) {
        if let Some(revision) = revision {
            let mut changes = self.media_changes.borrow_mut();
            if changes
                .get(&depth)
                .is_some_and(|&(_, pending)| pending == revision)
            {
                changes.remove(&depth);
            }
        }
    }

    pub(super) fn is_media_probed(
        &self,
        depth: usize,
        directory: Option<RequestId>,
        key: SortKey,
        location: &Location,
    ) -> bool {
        if !key.uses_media_metadata() {
            return false;
        }
        let Some(directory) = directory else {
            return false;
        };
        self.media_probed
            .borrow()
            .get(&depth)
            .is_some_and(|probed| {
                probed.directory == directory
                    && probed.key == key
                    && probed.locations.contains(location)
            })
    }

    pub(super) fn clear_probed_media<'a>(
        &self,
        depth: usize,
        locations: impl IntoIterator<Item = &'a Location>,
    ) {
        if let Some(probed) = self.media_probed.borrow_mut().get_mut(&depth) {
            for location in locations {
                probed.locations.remove(location);
            }
        }
    }

    pub(super) fn begin_media_batch(
        &self,
        depth: usize,
        fill_request: RequestId,
        locations: Vec<Location>,
    ) {
        self.media_batches.borrow_mut().insert(
            depth,
            MediaSortBatch {
                fill_request,
                locations,
                seen_updates: HashSet::new(),
                resolved_any: false,
            },
        );
    }

    pub(super) fn note_media_batch_updates(
        &self,
        depth: usize,
        fill_request: RequestId,
        key: SortKey,
        updates: &[MetadataUpdate],
    ) {
        let mut batches = self.media_batches.borrow_mut();
        let Some(batch) = batches
            .get_mut(&depth)
            .filter(|batch| batch.fill_request == fill_request)
        else {
            return;
        };
        for update in updates {
            if update_probed_media_sort_key(key, update) {
                batch.seen_updates.insert(update.location.clone());
            }
            if update_resolves_media_sort_key(key, update) {
                batch.resolved_any = true;
            }
        }
    }

    pub(super) fn take_media_batch(
        &self,
        depth: usize,
        fill_request: RequestId,
    ) -> Option<MediaSortBatch> {
        let mut batches = self.media_batches.borrow_mut();
        if batches
            .get(&depth)
            .is_some_and(|batch| batch.fill_request == fill_request)
        {
            batches.remove(&depth)
        } else {
            None
        }
    }

    pub(super) fn drop_media_batch(&self, depth: usize) {
        self.media_batches.borrow_mut().remove(&depth);
    }

    pub(super) fn record_probed_media(
        &self,
        depth: usize,
        directory: RequestId,
        key: SortKey,
        batch: MediaSortBatch,
        truncated: bool,
    ) -> usize {
        let mut map = self.media_probed.borrow_mut();
        let entry = map.entry(depth).or_insert_with(|| MediaProbed {
            directory,
            key,
            locations: HashSet::new(),
        });
        if entry.directory != directory || entry.key != key {
            entry.directory = directory;
            entry.key = key;
            entry.locations.clear();
        }
        let mut newly_probed = 0;
        if truncated {
            for location in batch.seen_updates {
                newly_probed += usize::from(entry.locations.insert(location));
            }
        } else {
            for location in batch.locations {
                newly_probed += usize::from(entry.locations.insert(location));
            }
        }
        newly_probed
    }

    pub(super) fn note_attempt(
        &self,
        origin: SortOrigin,
        depth: usize,
        preferences: ViewPreferences,
    ) {
        if origin == SortOrigin::Followed && self.pending.get() {
            self.attempted.borrow_mut().push((depth, preferences));
        }
    }

    pub(super) fn retain_depths(&self, len: usize) {
        self.media_changes
            .borrow_mut()
            .retain(|depth, _| *depth < len);
        self.media_probed
            .borrow_mut()
            .retain(|depth, _| *depth < len);
        self.media_batches
            .borrow_mut()
            .retain(|depth, _| *depth < len);
        self.attempted
            .borrow_mut()
            .retain(|(depth, _)| *depth < len);
        if self.first.get().is_some_and(|depth| depth >= len) {
            self.first.set(None);
        }
    }
}

enum ResyncStep {
    Ready(usize, ViewPreferences),
    Waiting,
    Done,
}

impl Browser {
    pub fn set_folder_sorts(self: &Rc<Self>, resolver: Option<FolderSortResolver>) {
        self.state.borrow_mut().set_folder_sorts(resolver);
        self.resync_column_sorts();
    }

    pub fn folder_sort_at(&self, depth: usize) -> FolderSort {
        let state = self.state.borrow();
        state
            .columns
            .get(depth)
            .map_or(FolderSort::Unremembered, |column| {
                state.folder_sort(&column.location)
            })
    }

    pub fn resync_column_sorts(self: &Rc<Self>) {
        self.resync_column_sorts_from(None);
    }

    pub(super) fn note_media_sort_changes(self: &Rc<Self>, depth: usize, splices: &[EntrySplice]) {
        self.sort_resync.clear_probed_media(
            depth,
            splices
                .iter()
                .flat_map(|splice| &splice.entries)
                .map(|entry| &entry.location),
        );
        let Some(key) = self
            .requested_column_preferences(depth)
            .map(|prefs| prefs.sort_key)
        else {
            return;
        };
        if !key.uses_media_metadata()
            || !splices
                .iter()
                .flat_map(|splice| &splice.entries)
                .any(|entry| sort_metadata_missing(key, entry))
        {
            return;
        }
        self.schedule_media_sort(depth);
    }

    pub(super) fn schedule_media_sort(self: &Rc<Self>, depth: usize) {
        let request = self.state.borrow().request_id_for_depth(depth);
        if let Some(request) = request {
            self.sort_resync
                .media_changes
                .borrow_mut()
                .insert(depth, (request, self.new_request_id()));
            self.sort_resync.pending.set(true);
            if !self.column_sort_in_flight(depth) {
                self.schedule_sort_resync();
            }
        }
    }

    pub(super) fn resync_column_sorts_from(self: &Rc<Self>, first: Option<usize>) {
        if first.is_some() {
            self.sort_resync.first.set(first);
        }
        self.sort_resync.attempted.borrow_mut().clear();
        match self.next_resync_column() {
            ResyncStep::Done => {}
            ResyncStep::Waiting => self.sort_resync.pending.set(true),
            ResyncStep::Ready(_, _) => {
                self.sort_resync.pending.set(true);
                self.schedule_sort_resync();
            }
        }
    }

    pub(super) fn wake_sort_resync(&self) {
        if self.sort_resync.pending.get()
            && let Some(browser) = self.self_weak.upgrade()
        {
            browser.schedule_sort_resync();
        }
    }

    #[cfg(test)]
    pub(super) fn sort_resync_settled(&self) -> bool {
        !self.sort_resync.pending.get() && !self.sort_resync.scheduled.get()
    }

    fn schedule_sort_resync(self: &Rc<Self>) {
        if self.sort_resync.scheduled.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::idle_add_local_once(move || {
            if let Some(browser) = weak.upgrade() {
                browser.sort_resync.scheduled.set(false);
                browser.drain_sort_resync();
            }
        });
    }

    pub(super) fn column_sort_in_flight(&self, depth: usize) -> bool {
        self.pending_sorts
            .borrow()
            .get(&depth)
            .is_some_and(|pending| !pending.applied)
            || self.publishing_sort(depth)
    }

    /// A sort still in flight wakes this again when it finishes.
    fn drain_sort_resync(self: &Rc<Self>) {
        if !self.sort_resync.pending.get() {
            return;
        }
        let (depth, target) = match self.next_resync_column() {
            ResyncStep::Ready(depth, target) => (depth, target),
            ResyncStep::Waiting => return,
            ResyncStep::Done => {
                self.sort_resync.pending.set(false);
                self.sort_resync.first.set(None);
                self.sort_resync.attempted.borrow_mut().clear();
                self.sort_resync.media_changes.borrow_mut().clear();
                return;
            }
        };
        self.apply_column_preferences(depth, SortOrigin::Followed, move |preferences| {
            preferences.folders_first = target.folders_first;
            preferences.hidden_last = target.hidden_last;
            preferences.set_sort_options(target.sort_options());
        });
    }

    fn next_resync_column(&self) -> ResyncStep {
        let mut state = self.state.borrow_mut();
        let first = self
            .sort_resync
            .first
            .get()
            .filter(|depth| *depth < state.columns.len());
        let depths = first
            .into_iter()
            .chain((0..state.columns.len()).filter(|depth| Some(*depth) != first));
        let mut waiting = false;
        for depth in depths.collect::<Vec<_>>() {
            let Some(target) = state.synchronized_preferences(depth) else {
                continue;
            };
            let media_changed = target.sort_key.uses_media_metadata()
                && state.request_id_for_depth(depth).is_some_and(|request| {
                    self.sort_resync.media_revision(depth, request).is_some()
                });
            if state.column_preferences(depth) == Some(target) && !media_changed {
                continue;
            }
            if state.set_loading_column_preferences(depth, target) {
                continue;
            }
            if !media_changed
                && self
                    .sort_resync
                    .attempted
                    .borrow()
                    .contains(&(depth, target))
            {
                continue;
            }
            if self.column_sort_in_flight(depth) {
                waiting = true;
                continue;
            }
            return ResyncStep::Ready(depth, target);
        }
        if waiting {
            ResyncStep::Waiting
        } else {
            ResyncStep::Done
        }
    }

    pub(super) fn record_sort(&self, depth: usize) {
        let (location, sorted, remembered) = {
            let state = self.state.borrow();
            let Some(column) = state.columns.get(depth) else {
                return;
            };
            if column.location.is_recent_root() {
                return;
            }
            let location = column.location.clone();
            let Some(sorted) = state.column_preferences(depth) else {
                return;
            };
            if !state.remembers_folder_sorts() {
                drop(state);
                self.update_defaults(|defaults| {
                    if sorted.sort_key != SortKey::DeviceOrder {
                        defaults.set_sort_options(sorted.sort_options());
                    }
                });
                return;
            }
            let remembered = state.folder_sort(&location) != FolderSort::Unremembered;
            (location, sorted, remembered)
        };
        if !remembered || matches!(sorted.sort_key, SortKey::DeviceOrder | SortKey::Recency) {
            return;
        }
        self.emit(BrowserEvent::FolderSortChosen {
            location,
            sort_key: sorted.sort_key,
            sort_direction: sorted.sort_direction,
            name_comparison: sorted.name_comparison,
        });
    }
}
