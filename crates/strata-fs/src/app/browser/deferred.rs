// SPDX-License-Identifier: MIT

use std::rc::Rc;

use crate::services::MetadataOutcome;

use super::Browser;

impl Browser {
    pub(super) fn schedule_metadata_fill(self: &Rc<Self>) {
        if self.metadata_idle.borrow().is_some() {
            return;
        }
        let weak = Rc::downgrade(self);
        let source = gio::glib::idle_add_local_once(move || {
            if let Some(browser) = weak.upgrade() {
                browser.flush_metadata_fills();
            }
        });
        *self.metadata_idle.borrow_mut() = Some(source);
    }

    fn cancel_metadata_idle(&self) {
        if let Some(source) = self.metadata_idle.borrow_mut().take() {
            source.remove();
        }
    }

    pub(super) fn truncate_deferred_from(self: &Rc<Self>, len: usize) {
        self.retain_metadata_work(len);
        self.retain_sort_work(len);
        self.retain_load_buffers(len);
    }

    fn retain_metadata_work(self: &Rc<Self>, len: usize) {
        self.cancel_metadata_idle();
        self.metadata_pending
            .borrow_mut()
            .retain(|depth, _| *depth < len);
        if !self.metadata_pending.borrow().is_empty() {
            self.schedule_metadata_fill();
        }
        self.metadata_loads
            .borrow_mut()
            .retain(|depth, _| *depth < len);
        // This borrow must end before retain_sort_work notifies observers.
        let state = self.state.borrow();
        self.folder_counts_after_load
            .borrow_mut()
            .retain(|depth, request| {
                *depth < len && state.request_id_for_depth(*depth) == Some(*request)
            });
        self.fill_tokens.borrow_mut().retain(|_, fill| {
            fill.depth < len
                && state.request_id_for_depth(fill.depth) == Some(fill.directory_request)
        });
    }

    fn retain_sort_work(&self, len: usize) {
        self.sort_resync.retain_depths(len);
        let mut removed: Vec<usize> = self
            .sort_awaiting_fill
            .borrow()
            .keys()
            .chain(self.pending_sorts.borrow().keys())
            .copied()
            .filter(|depth| *depth >= len)
            .collect();
        removed.sort_unstable();
        removed.dedup();
        for depth in removed {
            self.cancel_pending_sort_for(depth);
        }
        self.sort_loads.borrow_mut().retain(|depth, _| *depth < len);
    }

    fn retain_load_buffers(&self, len: usize) {
        self.remote.borrow_mut().retain_depths(len);
        self.last_batch_selection
            .borrow_mut()
            .retain(|depth, _| *depth < len);
        self.staging.borrow_mut().retain(|depth, _| *depth < len);
        self.sorting.borrow_mut().retain(|depth, _| *depth < len);
        let removed: Vec<usize> = self
            .staged_publishes
            .borrow()
            .keys()
            .copied()
            .filter(|depth| *depth >= len)
            .collect();
        for depth in removed {
            self.drop_staged_publish(depth);
        }
        if self.staged_publishes.borrow().is_empty()
            && let Some(source) = self.publish_timer.borrow_mut().take()
        {
            source.remove();
        }
    }

    /// Discard work only when its load/data source is being replaced wholesale.
    pub(super) fn cancel_deferred_work(&self) {
        self.cancel_metadata_idle();
        self.metadata_pending.borrow_mut().clear();
        self.folder_counts_after_load.borrow_mut().clear();
        self.metadata_loads.borrow_mut().clear();
        self.fill_tokens.borrow_mut().clear();
        self.cancel_sort_work();
        self.remote.borrow_mut().clear();
        self.last_batch_selection.borrow_mut().clear();
        self.staging.borrow_mut().clear();
        self.sorting.borrow_mut().clear();
        let mut staged_depths: Vec<usize> =
            self.staged_publishes.borrow().keys().copied().collect();
        staged_depths.sort_unstable();
        for depth in staged_depths {
            self.drop_staged_publish(depth);
        }
        if let Some(source) = self.publish_timer.borrow_mut().take() {
            source.remove();
        }
        self.cancel_remote_timer();
    }

    fn cancel_sort_work(&self) {
        self.sort_resync.retain_depths(0);
        let mut awaiting: Vec<_> = self.sort_awaiting_fill.borrow().values().copied().collect();
        awaiting.sort_by_key(|fill| fill.depth);
        for fill in awaiting {
            self.abandon_awaited_sort(fill.depth, fill.generation, MetadataOutcome::Cancelled);
        }
        self.sort_loads.borrow_mut().clear();
        let mut pending: Vec<_> = self.pending_sorts.borrow_mut().drain().collect();
        pending.sort_by_key(|(depth, _)| *depth);
        // Applied sorts still publishing are finished by `drop_staged_publish`.
        for (depth, sort) in pending {
            let unapplied = !sort.applied;
            drop(sort);
            if unapplied {
                self.finish_sorting(depth);
            }
        }
    }
}
