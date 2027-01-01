// SPDX-License-Identifier: MIT

use std::{rc::Rc, time::Duration};

use crate::model::{Location, SortDirection, SortKey, ViewPreferences};

use super::metadata_fills::{SortFillBatch, SortPass};
use super::{Browser, BrowserEvent, PendingSort, PublicationPlan, PublishTerminal, SortOrigin};

impl Browser {
    pub fn requested_column_preferences(&self, depth: usize) -> Option<ViewPreferences> {
        let mut preferences = self.column_preferences(depth)?;
        // Only a sort still waiting to apply differs from the column; an applied one stays
        // pending while its rows publish.
        let location = self.location_at(depth);
        if let Some(pending) = self.pending_sorts.borrow().get(&depth)
            && !pending.applied
            && let Some((requested, requested_location)) = pending.requested.as_ref()
            && location.as_ref() == Some(requested_location)
        {
            preferences.set_sort_options(requested.sort_options());
        }
        if !self
            .location_at(depth)
            .is_some_and(|location| location.is_recent_root())
        {
            let defaults = self.preferences.get();
            preferences.folders_first = defaults.folders_first;
            preferences.hidden_last = defaults.hidden_last;
        }
        Some(preferences)
    }

    pub fn restore_default_sort(self: &Rc<Self>, depth: usize, options: crate::model::SortOptions) {
        self.apply_column_preferences(depth, SortOrigin::Followed, move |preferences| {
            preferences.set_sort_options(options);
        });
    }

    pub fn set_sort_key(self: &Rc<Self>, depth: usize, sort_key: SortKey) {
        if sort_key == SortKey::Recency
            && !self
                .location_at(depth)
                .is_some_and(|location| location.is_recent_root())
        {
            return;
        }
        if sort_key == SortKey::DeviceOrder {
            let mut state = self.state.borrow_mut();
            if !state
                .columns
                .get(depth)
                .is_some_and(|column| column.location.is_camera_photo_root())
            {
                return;
            }
            let Some(mut preferences) = state.column_preferences(depth) else {
                return;
            };
            preferences.sort_key = SortKey::DeviceOrder;
            state.apply_sort_preferences(depth, preferences);
            drop(state);
            // A previously sorted list no longer carries its enumeration order.
            self.refresh_column(depth);
            return;
        }
        self.apply_column_preferences(depth, SortOrigin::Chosen, move |preferences| {
            preferences.sort_key = sort_key;
        });
    }

    pub fn set_sort(
        self: &Rc<Self>,
        depth: usize,
        sort_key: SortKey,
        sort_direction: SortDirection,
    ) {
        if sort_key == SortKey::Recency
            && !self
                .location_at(depth)
                .is_some_and(|location| location.is_recent_root())
        {
            return;
        }
        if matches!(sort_key, SortKey::DeviceOrder | SortKey::Unsorted) {
            self.set_sort_key(depth, sort_key);
            return;
        }
        self.apply_column_preferences(depth, SortOrigin::Chosen, move |preferences| {
            preferences.sort_key = sort_key;
            preferences.sort_direction = sort_direction;
        });
    }

    fn reload_discovery_order(self: &Rc<Self>, pass: SortPass) {
        self.sort_resync
            .note_attempt(pass.origin, pass.depth, pass.preferences);
        self.state
            .borrow_mut()
            .apply_sort_preferences(pass.depth, pass.preferences);
        if pass.origin == SortOrigin::Chosen {
            self.record_sort(pass.depth);
        }
        if self.clear_pending_sort(pass.depth, pass.generation) {
            self.finish_sorting(pass.depth);
        }
        self.refresh_column(pass.depth);
    }

    pub fn set_name_comparison(
        self: &Rc<Self>,
        depth: usize,
        comparison: crate::model::NameComparison,
    ) {
        if self
            .requested_column_preferences(depth)
            .is_some_and(|prefs| prefs.sort_key == SortKey::Unsorted)
        {
            return;
        }
        self.apply_column_preferences(depth, SortOrigin::Chosen, move |preferences| {
            preferences.name_comparison = comparison;
        });
    }

    pub fn set_sort_direction(self: &Rc<Self>, depth: usize, sort_direction: SortDirection) {
        if self
            .requested_column_preferences(depth)
            .is_some_and(|prefs| prefs.sort_key == SortKey::Unsorted)
        {
            return;
        }
        self.apply_column_preferences(depth, SortOrigin::Chosen, move |preferences| {
            preferences.sort_direction = sort_direction;
        });
    }

    /// Folders-first is application-wide: every column re-sorts, `depth` first.
    pub fn set_folders_first(self: &Rc<Self>, depth: usize, folders_first: bool) {
        if self.preferences.get().folders_first == folders_first {
            return;
        }
        self.update_defaults(|defaults| defaults.folders_first = folders_first);
        self.resync_column_sorts_from(Some(depth));
    }

    /// Recent never lists folders first, whatever its sort. Returns whether the setting changed.
    pub fn toggle_folders_first(self: &Rc<Self>, depth: usize) -> bool {
        if !self.sections_apply(depth) {
            return false;
        }
        self.set_folders_first(depth, !self.preferences.get().folders_first);
        true
    }

    /// Application-wide like folders-first, and unused in Recent for the same reason.
    pub fn toggle_hidden_last(self: &Rc<Self>, depth: usize) {
        if !self.sections_apply(depth) {
            return;
        }
        self.update_defaults(|defaults| defaults.hidden_last = !defaults.hidden_last);
        self.resync_column_sorts_from(Some(depth));
    }

    fn sections_apply(&self, depth: usize) -> bool {
        self.location_at(depth)
            .is_some_and(|location| !location.is_recent_root())
    }

    pub(super) fn update_defaults(&self, change: impl FnOnce(&mut ViewPreferences)) {
        let mut defaults = self.preferences.get();
        change(&mut defaults);
        self.preferences.set(defaults);
        self.state.borrow_mut().set_default_preferences(defaults);
        self.notify_preferences_observers();
    }

    pub fn apply_default_preferences(self: &Rc<Self>, preferences: ViewPreferences) {
        let previous = self.preferences.replace(preferences);
        self.state.borrow_mut().set_default_preferences(preferences);
        if previous.show_hidden != preferences.show_hidden {
            self.close_peek();
            self.state
                .borrow_mut()
                .set_show_hidden(preferences.show_hidden);
            self.emit(BrowserEvent::HiddenToggled {
                show_hidden: preferences.show_hidden,
            });
        }
        if previous != preferences {
            self.notify_preferences_observers();
        }
        if previous.sort_options() != preferences.sort_options()
            || sections_differ(previous, preferences)
        {
            self.resync_column_sorts();
        }
    }

    pub fn toggle_hidden(self: &Rc<Self>) {
        let mut preferences = self.preferences.get();
        preferences.show_hidden = !preferences.show_hidden;
        self.preferences.set(preferences);
        self.notify_preferences_observers();

        self.close_peek();
        self.state
            .borrow_mut()
            .set_show_hidden(preferences.show_hidden);
        self.emit(BrowserEvent::HiddenToggled {
            show_hidden: preferences.show_hidden,
        });
    }

    pub(super) fn apply_column_preferences(
        self: &Rc<Self>,
        depth: usize,
        origin: SortOrigin,
        update: impl FnOnce(&mut ViewPreferences) + 'static,
    ) {
        let Some(location) = self.location_at(depth) else {
            return;
        };
        let Some(mut requested) = self.requested_column_preferences(depth) else {
            return;
        };
        update(&mut requested);
        let generation = self.begin_sort_with_request(depth, Some((requested, location.clone())));
        let weak = Rc::downgrade(self);
        let source = gio::glib::timeout_add_local_once(Duration::from_millis(16), move || {
            if let Some(browser) = weak.upgrade() {
                browser.take_sort_debounce(depth, generation);
                browser.apply_debounced_sort(
                    depth,
                    &location,
                    generation,
                    origin,
                    move |preferences| {
                        preferences.set_sort_options(requested.sort_options());
                        preferences.folders_first = requested.folders_first;
                        preferences.hidden_last = requested.hidden_last;
                    },
                );
            }
        });
        self.attach_sort_debounce(depth, generation, source);
    }

    fn attach_sort_debounce(&self, depth: usize, generation: u64, source: gio::glib::SourceId) {
        let mut pending = self.pending_sorts.borrow_mut();
        if let Some(sort) = pending.get_mut(&depth)
            && sort.generation == generation
        {
            let previous = sort.debounce.replace(source);
            drop(pending);
            if let Some(previous) = previous {
                previous.remove();
            }
            return;
        }
        drop(pending);
        source.remove();
    }

    fn take_sort_debounce(&self, depth: usize, generation: u64) {
        if let Some(sort) = self.pending_sorts.borrow_mut().get_mut(&depth)
            && sort.generation == generation
        {
            sort.debounce.take();
        }
    }

    pub(super) fn begin_sort(&self, depth: usize) -> u64 {
        self.begin_sort_with_request(depth, None)
    }

    fn begin_sort_with_request(
        &self,
        depth: usize,
        requested: Option<(ViewPreferences, Location)>,
    ) -> u64 {
        self.cancel_pending_sort_for(depth);
        let generation = self.sort_generation.get().wrapping_add(1);
        self.sort_generation.set(generation);
        let previous = self.pending_sorts.borrow_mut().insert(
            depth,
            PendingSort {
                generation,
                applied: false,
                requested,
                debounce: None,
            },
        );
        drop(previous);
        self.emit(BrowserEvent::SortingStarted { depth });
        generation
    }

    pub(super) fn is_pending_sort(&self, depth: usize, generation: u64) -> bool {
        self.pending_sorts
            .borrow()
            .get(&depth)
            .is_some_and(|pending| pending.generation == generation)
    }

    pub(super) fn mark_pending_sort_applied(&self, depth: usize, generation: u64) {
        if let Some(pending) = self.pending_sorts.borrow_mut().get_mut(&depth)
            && pending.generation == generation
        {
            pending.applied = true;
            pending.requested = None;
        }
    }

    pub(super) fn clear_pending_sort(&self, depth: usize, generation: u64) -> bool {
        let removed = {
            let mut pending = self.pending_sorts.borrow_mut();
            if pending
                .get(&depth)
                .is_some_and(|sort| sort.generation == generation)
            {
                pending.remove(&depth)
            } else {
                None
            }
        };
        removed.is_some()
    }

    /// Pairs each `SortingStarted`, and lets a queued re-sync sort its next column.
    pub(in crate::app) fn finish_sorting(&self, depth: usize) {
        self.emit(BrowserEvent::SortingFinished { depth });
        self.wake_sort_resync();
    }

    pub(super) fn apply_debounced_sort(
        self: &Rc<Self>,
        depth: usize,
        location: &Location,
        generation: u64,
        origin: SortOrigin,
        update: impl FnOnce(&mut ViewPreferences),
    ) {
        if !self.is_pending_sort(depth, generation) {
            return;
        }
        let result = {
            let mut state = self.state.borrow_mut();
            // The column may now show another folder, which must not take this sort.
            let Some(mut preferences) = state
                .column_preferences(depth)
                .filter(|_| state.location_at(depth).as_ref() == Some(location))
            else {
                drop(state);
                if self.clear_pending_sort(depth, generation) {
                    self.finish_sorting(depth);
                }
                return;
            };
            let previous = preferences;
            update(&mut preferences);
            if preferences.sort_key == SortKey::Unsorted
                && (previous.sort_key != SortKey::Unsorted
                    || sections_differ(previous, preferences))
            {
                drop(state);
                self.reload_discovery_order(SortPass {
                    depth,
                    generation,
                    origin,
                    preferences,
                });
                return;
            }
            // Size/date sorts need the metadata streaming enumeration skipped:
            // fill the whole column first instead of sorting placeholders.
            let request_id = state.request_id_for_depth(depth);
            let batch = SortFillBatch::new(&state, depth, preferences.sort_key, |location| {
                self.sort_resync
                    .is_media_probed(depth, request_id, preferences.sort_key, location)
            });
            if !batch.is_empty() {
                drop(state);
                let pass = SortPass {
                    depth,
                    generation,
                    origin,
                    preferences,
                };
                self.request_sort_fill(pass, batch);
                return;
            }
            self.sort_resync.note_attempt(origin, depth, preferences);
            if preferences.sort_key.uses_media_metadata()
                && let Some(request) = request_id
            {
                let revision = self.sort_resync.media_revision(depth, request);
                self.sort_resync.finish_media_revision(depth, revision);
            }
            let result = state.apply_sort_preferences(depth, preferences);
            self.mark_pending_sort_applied(depth, generation);
            let total = state.columns.get(depth).map(|column| column.entries.len());
            let take_focus = state.take_selection_from_reveal(depth);
            result.and_then(|(focused, positions)| {
                Some(PublicationPlan {
                    request_id: request_id?,
                    total: total?,
                    focused,
                    positions,
                    take_focus,
                    terminal: PublishTerminal::SortingFinished {
                        generation: Some(generation),
                        background: origin != SortOrigin::Chosen,
                    },
                })
            })
        };
        if origin == SortOrigin::Chosen {
            self.record_sort(depth);
        }
        if let Some(plan) = result {
            self.publish_staged(depth, plan);
        } else if self.clear_pending_sort(depth, generation) {
            self.finish_sorting(depth);
        }
    }
}

fn sections_differ(left: ViewPreferences, right: ViewPreferences) -> bool {
    (left.folders_first, left.hidden_last) != (right.folders_first, right.hidden_last)
}
