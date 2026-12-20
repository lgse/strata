// SPDX-License-Identifier: MIT

use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    rc::Rc,
};

use crate::{
    app::navigation::{EntrySpliceApplication, NavigationPath},
    model::Location,
    services::{DirectoryChange, LoadHandle, LocationValidationError},
};

use super::{Browser, BrowserEvent, StagingLoad, loading::OpenLoad};

impl StagingLoad {
    fn record_change(&mut self, watched: &Location, change: DirectoryChange) {
        match &change {
            DirectoryChange::Remove(location) => {
                self.removed.insert(location.clone());
            }
            DirectoryChange::Upsert(entry) => {
                self.removed.remove(&entry.location);
            }
            DirectoryChange::Move { from, entry } => {
                self.removed.insert(from.clone());
                self.removed.remove(&entry.location);
            }
            DirectoryChange::Rescan => {}
        }
        self.deltas.push((watched.clone(), change));
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum DepartureEvidence {
    RemovalReport,
    FailedLoad,
    DeeperRemovalReport,
}

pub(super) struct DepartureProbe {
    generation: u64,
    answered: Rc<Cell<bool>>,
    _probe: LoadHandle,
}

/// A chooser refuses folders outside its boundary, which includes missing ones.
fn departure_confirmed(error: &LocationValidationError) -> bool {
    matches!(
        error,
        LocationValidationError::Missing
            | LocationValidationError::NotDirectory
            | LocationValidationError::Refused(_)
    )
}

/// The folder whose rename took `departed` to `found`: itself, or the ancestor it moved with.
fn renamed_folder(departed: &Location, found: &Location) -> (Location, Location) {
    let (mut from, mut to) = (departed.clone(), found.clone());
    while from.file_name() == to.file_name()
        && let (Some(from_parent), Some(to_parent)) = (from.parent(), to.parent())
        && from_parent != to_parent
    {
        (from, to) = (from_parent, to_parent);
    }
    (from, to)
}

pub(super) fn removed_location(change: &DirectoryChange) -> Option<&Location> {
    match change {
        DirectoryChange::Remove(location) | DirectoryChange::Move { from: location, .. } => {
            Some(location)
        }
        DirectoryChange::Upsert(_) | DirectoryChange::Rescan => None,
    }
}

fn external_removal(watched: &Location, change: &DirectoryChange) -> Option<Location> {
    (!watched.is_recent_root())
        .then(|| removed_location(change).cloned())
        .flatten()
}

impl Browser {
    pub(super) fn handle_directory_change(
        self: &Rc<Self>,
        depth: usize,
        watched: &Location,
        change: DirectoryChange,
    ) {
        self.process_directory_change(depth, watched, change, true);
    }

    /// Re-runs a deferred change whose removal was already announced when it was queued.
    pub(super) fn replay_directory_change(
        self: &Rc<Self>,
        depth: usize,
        watched: &Location,
        change: DirectoryChange,
    ) {
        self.process_directory_change(depth, watched, change, false);
    }

    fn process_directory_change(
        self: &Rc<Self>,
        depth: usize,
        watched: &Location,
        change: DirectoryChange,
        notify_removal: bool,
    ) {
        if let Some(change) = self.accept_directory_change(depth, watched, change, notify_removal) {
            self.apply_or_queue_change(depth, watched, change, notify_removal);
        }
    }

    /// A monitor's changes can arrive in bursts, which are batched.
    pub(super) fn handle_monitored_change(
        self: &Rc<Self>,
        depth: usize,
        watched: &Location,
        change: DirectoryChange,
    ) {
        if let Some(change) = self.accept_directory_change(depth, watched, change, true) {
            self.spend_live_change_budget(depth);
            self.apply_or_queue_change(depth, watched, change, true);
        }
    }

    /// Returns a change to the entries of the column at `depth`; every other report is
    /// handled here.
    fn accept_directory_change(
        self: &Rc<Self>,
        depth: usize,
        watched: &Location,
        change: DirectoryChange,
        notify_removal: bool,
    ) -> Option<DirectoryChange> {
        if self.location_at(depth).as_ref() != Some(watched) {
            return None;
        }
        if removed_location(&change) == Some(watched) {
            self.handle_own_departure(depth, watched, change);
            return None;
        }
        let rescan = matches!(&change, DirectoryChange::Rescan);
        // A rescan reloads the column, which refreshes the indexes itself.
        if !rescan {
            Self::refresh_search_indexes_for(watched, Some(&change));
        }
        if self.file_operation_defers_changes() {
            let removed = notify_removal
                .then(|| external_removal(watched, &change))
                .flatten();
            // Defer before notifying so an observer cannot finish the operation before queuing it.
            self.defer_directory_change(depth, watched.clone(), change);
            self.notify_external_removal(removed);
            return None;
        }
        if rescan {
            // The batch path would hold a queued rescan until an operation ends.
            self.publish_queued_live_changes();
            self.refresh_column(depth);
            return None;
        }
        Some(change)
    }

    fn handle_own_departure(
        self: &Rc<Self>,
        depth: usize,
        watched: &Location,
        change: DirectoryChange,
    ) {
        if self.parent_column_watches(depth, watched) {
            self.check_watching_columns_remain(depth);
        } else {
            self.handle_root_departure(depth, watched, change);
        }
    }

    fn notify_external_removal(self: &Rc<Self>, removed: Option<Location>) {
        if let Some(removed) = removed {
            self.retire_recent_target(&removed);
            self.emit(BrowserEvent::ExternalItemRemoved { location: removed });
        }
    }

    fn apply_or_queue_change(
        self: &Rc<Self>,
        depth: usize,
        watched: &Location,
        change: DirectoryChange,
        notify_removal: bool,
    ) {
        let removed = notify_removal
            .then(|| external_removal(watched, &change))
            .flatten();
        if self.queues_live_change() {
            self.defer_directory_change(depth, watched.clone(), change);
        } else {
            let relocation = self.visible_move(&change);
            if let Some(change) = self.queue_loading_change(depth, watched, change) {
                self.apply_live_directory_change(depth, watched, change);
            } else if let Some((from, to)) = relocation {
                self.relocate_open_columns(&from, &to);
            }
        }
        self.notify_external_removal(removed);
    }

    pub(super) fn file_operation_defers_changes(&self) -> bool {
        self.deletion_operation.get()
            || self.restoration_operation.get()
            || self.transfer_operation.get().is_some()
    }

    fn parent_column_watches(&self, depth: usize, watched: &Location) -> bool {
        depth.checked_sub(1).is_some_and(|parent| {
            self.column_has_monitor(parent) && self.location_at(parent) == watched.parent()
        })
    }

    fn check_watching_columns_remain(self: &Rc<Self>, depth: usize) {
        if self.file_operation_defers_changes() {
            return;
        }
        let first = (1..=depth)
            .rev()
            .take_while(|&depth| {
                self.location_at(depth)
                    .is_some_and(|location| self.parent_column_watches(depth, &location))
            })
            .last()
            .map_or(depth, |watched| watched - 1);
        if self.departure_check_pending_at(first) {
            return;
        }
        if let Some(location) = self.location_at(first) {
            self.check_departed_directory(first, location, DepartureEvidence::DeeperRemovalReport);
        }
    }

    /// After `depth` finishes loading, verify an open child column absent from its listing.
    /// A monitor rescan or manual refresh drops per-entry removal reports, so a removed child
    /// would otherwise stay open beside the refreshed parent.
    pub(super) fn check_unlisted_open_child(self: &Rc<Self>, depth: usize) {
        if self.file_operation_defers_changes() {
            return;
        }
        let child = {
            let state = self.state.borrow();
            let Some(parent) = state.location_at(depth) else {
                return;
            };
            let Some(child) = state
                .location_at(depth + 1)
                .filter(|child| child.parent().as_ref() == Some(&parent))
            else {
                return;
            };
            if state.location_position(depth, &child).is_some() {
                return;
            }
            child
        };
        if self.departure_check_pending_at(depth + 1) {
            return;
        }
        self.check_departed_directory(depth + 1, child, DepartureEvidence::DeeperRemovalReport);
    }

    pub(super) fn handle_root_departure(
        self: &Rc<Self>,
        depth: usize,
        watched: &Location,
        change: DirectoryChange,
    ) {
        if self.location_at(depth).as_ref() != Some(watched)
            || removed_location(&change) != Some(watched)
        {
            return;
        }
        if self.file_operation_defers_changes() {
            self.deferred_file_operation_changes
                .borrow_mut()
                .entry(depth)
                .or_default()
                .push((watched.clone(), change));
            return;
        }
        self.check_departed_directory(depth, watched.clone(), DepartureEvidence::RemovalReport);
    }

    /// Only a folder known to have existed can have departed.
    pub(super) fn check_failed_root_load(self: &Rc<Self>, depth: usize) {
        let Some(location) = self.location_at(depth).filter(|_| depth == 0) else {
            return;
        };
        if self
            .root_identity
            .borrow()
            .as_ref()
            .is_some_and(|(known, _)| *known == location)
        {
            self.check_departed_directory(0, location, DepartureEvidence::FailedLoad);
        }
    }

    pub(super) fn check_departed_directory(
        self: &Rc<Self>,
        depth: usize,
        departed: Location,
        evidence: DepartureEvidence,
    ) {
        let generation = self.navigation_generation();
        let weak = Rc::downgrade(self);
        let probed = departed.clone();
        let answered = Rc::new(Cell::new(false));
        let answer = answered.clone();
        let emit = Rc::new(move |result: Result<(), LocationValidationError>| {
            answer.set(true);
            let Some(browser) = weak.upgrade() else {
                return;
            };
            if !browser.departure_check_is_current(generation, depth, &probed) {
                return;
            }
            match result {
                Ok(()) if evidence == DepartureEvidence::RemovalReport => {
                    browser.restore_columns(depth + 1)
                }
                Ok(()) => {}
                Err(error) if departure_confirmed(&error) => {
                    browser.find_renamed_directory(generation, depth, probed.clone(), evidence)
                }
                // An unreachable folder (network drop, unmount, permissions) may come back:
                // keeping the listing beats leaving or reloading over a transient error.
                Err(_) => {}
            }
        });
        let probe = self.source.validate_location_async(departed, emit);
        self.keep_departure_probe(depth, generation, &answered, probe);
    }

    pub(super) fn departure_check_pending_at(&self, depth: usize) -> bool {
        self.departure_probes
            .borrow()
            .get(&depth)
            .is_some_and(|probe| {
                !probe.answered.get() && probe.generation == self.navigation_generation()
            })
    }

    fn departure_check_is_current(
        &self,
        generation: u64,
        depth: usize,
        departed: &Location,
    ) -> bool {
        self.navigation_generation() == generation
            && self.location_at(depth).as_ref() == Some(departed)
    }

    /// A step that already answered may have started the next one, which must stay.
    fn keep_departure_probe(
        &self,
        depth: usize,
        generation: u64,
        answered: &Rc<Cell<bool>>,
        probe: LoadHandle,
    ) {
        if !answered.get() && self.navigation_generation() == generation {
            let mut probes = self.departure_probes.borrow_mut();
            probes.retain(|_, existing| {
                !existing.answered.get() && existing.generation == generation
            });
            probes.insert(
                depth,
                DepartureProbe {
                    generation,
                    answered: answered.clone(),
                    _probe: probe,
                },
            );
        }
    }

    fn restore_columns(self: &Rc<Self>, len: usize) {
        let path = (0..len)
            .map_while(|depth| self.location_at(depth))
            .collect();
        self.restore_path(NavigationPath::from_locations(path));
    }

    fn find_renamed_directory(
        self: &Rc<Self>,
        generation: u64,
        depth: usize,
        departed: Location,
        evidence: DepartureEvidence,
    ) {
        let identity = (depth == 0)
            .then(|| self.root_identity.borrow().clone())
            .flatten()
            .filter(|(location, _)| *location == departed)
            .map(|(_, identity)| identity);
        let Some(identity) = identity else {
            self.leave_departed_directory(generation, depth, departed, evidence);
            return;
        };
        let weak = Rc::downgrade(self);
        let probed = departed.clone();
        let answered = Rc::new(Cell::new(false));
        let answer = answered.clone();
        let emit = Rc::new(move |found: Option<Location>| {
            answer.set(true);
            let Some(browser) = weak.upgrade() else {
                return;
            };
            if !browser.departure_check_is_current(generation, depth, &probed) {
                return;
            }
            match found.filter(|found| *found != probed && browser.source.allows_navigation(found))
            {
                Some(found) => {
                    let (from, to) = renamed_folder(&probed, &found);
                    browser.follow_renamed_location(&from, &to)
                }
                None => {
                    browser.leave_departed_directory(generation, depth, probed.clone(), evidence)
                }
            }
        });
        let probe = self.source.find_by_identity(departed, identity, emit);
        self.keep_departure_probe(depth, generation, &answered, probe);
    }

    fn leave_departed_directory(
        self: &Rc<Self>,
        generation: u64,
        depth: usize,
        departed: Location,
        evidence: DepartureEvidence,
    ) {
        if depth > 0 {
            self.restore_columns(depth);
            return;
        }
        let ancestors = std::iter::successors(departed.parent(), Location::parent)
            .filter(|ancestor| self.source.allows_navigation(ancestor))
            .collect();
        self.probe_departure_ancestors(generation, departed, ancestors, evidence);
    }

    fn probe_departure_ancestors(
        self: &Rc<Self>,
        generation: u64,
        departed: Location,
        mut ancestors: VecDeque<Location>,
        evidence: DepartureEvidence,
    ) {
        let Some(ancestor) = ancestors.pop_front() else {
            // Nothing the source allows exists above it: show the folder's read error.
            if evidence != DepartureEvidence::FailedLoad {
                self.refresh_column(0);
            }
            return;
        };
        let weak = Rc::downgrade(self);
        let probed = ancestor.clone();
        let remaining = RefCell::new(Some(ancestors));
        let answered = Rc::new(Cell::new(false));
        let answer = answered.clone();
        let emit = Rc::new(move |result: Result<(), LocationValidationError>| {
            answer.set(true);
            let Some(browser) = weak.upgrade() else {
                return;
            };
            if !browser.departure_check_is_current(generation, 0, &departed) {
                return;
            }
            let Some(ancestors) = remaining.borrow_mut().take() else {
                return;
            };
            match result {
                Ok(()) => {
                    browser.restore_path(NavigationPath::from_locations(vec![probed.clone()]))
                }
                Err(error) if departure_confirmed(&error) => browser.probe_departure_ancestors(
                    generation,
                    departed.clone(),
                    ancestors,
                    evidence,
                ),
                Err(_) => {}
            }
        });
        let probe = self.source.validate_location_async(ancestor, emit);
        self.keep_departure_probe(0, generation, &answered, probe);
    }

    pub(super) fn refresh_search_indexes_for(watched: &Location, change: Option<&DirectoryChange>) {
        if watched.is_recent_root() {
            return;
        }
        let Some(directory) = watched.native_path() else {
            return;
        };
        if let Some(DirectoryChange::Move { from, entry }) = change
            && let (Some(from), Some(to)) = (from.native_path(), entry.location.native_path())
        {
            crate::services::rebase_search_indexes(from, to, crate::services::RenameScope::Moved);
        }
        crate::services::refresh_search_indexes_for_directory(directory);
    }

    pub(super) fn retire_recent_target(self: &Rc<Self>, removed: &Location) {
        let recent = (0..)
            .map_while(|depth| self.location_at(depth).map(|location| (depth, location)))
            .filter(|(_, location)| location.is_recent_root())
            .collect::<Vec<_>>();
        for (depth, watched) in recent {
            let change = DirectoryChange::Remove(removed.clone());
            if let Some(change) = self.queue_loading_change(depth, &watched, change) {
                self.drain_publish(depth);
                let application = self
                    .state
                    .borrow_mut()
                    .apply_directory_change(depth, &watched, change);
                self.publish_external_change(|| {
                    self.publish_live_change(depth, application, false);
                });
            }
        }
    }

    /// Splicing before the first batch would mark the column ready, and the rest of its
    /// enumeration would then be ignored.
    fn stage_unanswered_load(&self, depth: usize) {
        let Some(request_id) = self.state.borrow().request_id_for_depth(depth) else {
            return;
        };
        let sorting = self
            .sorting
            .borrow()
            .get(&depth)
            .is_some_and(|sorting| sorting.request_id == request_id);
        if !sorting && matches!(self.open_load_target(request_id), Some(OpenLoad::Native(_))) {
            self.stage_batch(request_id, depth, Vec::new());
        }
    }

    pub(super) fn queue_loading_change(
        &self,
        depth: usize,
        watched: &Location,
        change: DirectoryChange,
    ) -> Option<DirectoryChange> {
        self.stage_unanswered_load(depth);
        if let Some(staging) = self.staging.borrow_mut().get_mut(&depth) {
            staging.record_change(watched, change);
            return None;
        }
        if let Some(sorting) = self.sorting.borrow_mut().get_mut(&depth) {
            sorting.deltas.push((watched.clone(), change));
            return None;
        }
        Some(change)
    }

    /// Returns the changes that a column at `depth` is ready to apply now.
    pub(super) fn queue_loading_changes(
        &self,
        depth: usize,
        changes: Vec<(Location, DirectoryChange)>,
    ) -> Vec<(Location, DirectoryChange)> {
        changes
            .into_iter()
            .filter_map(|(watched, change)| {
                self.queue_loading_change(depth, &watched, change)
                    .map(|change| (watched, change))
            })
            .collect()
    }

    fn visible_move(&self, change: &DirectoryChange) -> Option<(Location, Location)> {
        match change {
            DirectoryChange::Move { from, entry }
                if !entry.is_hidden || self.preferences.get().show_hidden =>
            {
                Some((from.clone(), entry.location.clone()))
            }
            _ => None,
        }
    }

    fn apply_live_directory_change(
        self: &Rc<Self>,
        depth: usize,
        watched: &Location,
        change: DirectoryChange,
    ) {
        // Finish staged tails before emitting splices into their positions.
        self.drain_publish(depth);
        let path_update = self
            .state
            .borrow()
            .path_after_external_change(depth, &change);
        let relocation = self.visible_move(&change);
        let hidden_move = relocation.is_none() && matches!(&change, DirectoryChange::Move { .. });
        if let Some(path) = path_update {
            if !matches!(&change, DirectoryChange::Move { .. }) {
                self.restore_path(path);
                return;
            }
            if hidden_move {
                self.truncate_columns(depth + 1, false);
            }
        }
        let gone = match &change {
            DirectoryChange::Remove(location) => Some(location),
            DirectoryChange::Move { from, .. } if hidden_move => Some(from),
            _ => None,
        };
        let focused_was_removed = gone.is_some_and(|location| {
            self.focused_item()
                .is_some_and(|(focused_depth, _, entry)| {
                    focused_depth == depth && entry.location == *location
                })
        });
        let application = self
            .state
            .borrow_mut()
            .apply_directory_change(depth, watched, change);
        self.publish_external_change(|| {
            self.publish_live_change(depth, application, focused_was_removed);
        });
        if let Some((from, to)) = relocation {
            self.relocate_open_columns(&from, &to);
        }
    }

    /// Marks the `FocusChanged` that `publish` emits as following an outside change.
    pub(super) fn publish_external_change(&self, publish: impl FnOnce()) {
        let was = self.external_change_focus.replace(true);
        publish();
        self.external_change_focus.set(was);
    }

    pub(super) fn publish_live_change(
        self: &Rc<Self>,
        depth: usize,
        application: EntrySpliceApplication,
        focused_was_removed: bool,
    ) {
        let Some((splices, selected)) = application else {
            return;
        };
        self.invalidate_spliced_viewport_details(depth, &splices);
        self.note_media_sort_changes(depth, &splices);
        self.emit(BrowserEvent::EntriesSpliced { depth, splices });
        if self.active_depth() == Some(depth) && (selected.is_none() || focused_was_removed) {
            self.emit(BrowserEvent::FocusChanged {
                depth,
                position: selected,
                triggered_by_removal: focused_was_removed,
            });
        }
    }
}
