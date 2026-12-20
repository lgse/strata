// SPDX-License-Identifier: MIT

use std::{cell::RefCell, rc::Rc, time::Duration};

use crate::{
    app::{BrowserEvent, navigation::LoadState},
    model::Location,
    services::{LoadHandle, RemoteMountEvent, Responsiveness},
};

use super::{Browser, ColumnFreshness, Presence};

/// A client of GVfs keeps reaching a dropped share's old backend, which answers
/// `NotMounted`, until that process exits a few seconds after the drop. A share mounted
/// again inside that window fails its first reads.
const RECONNECT_RETRY: Duration = Duration::from_secs(1);
const RECONNECT_ATTEMPTS: u8 = 5;

#[derive(Default)]
struct Sweep {
    follow: bool,
    changed: Vec<(usize, bool)>,
    answered: Vec<(usize, bool)>,
}

/// A column's load state beside its source's responsiveness.
#[derive(Clone, Copy)]
struct Lane {
    loading: bool,
    answering: bool,
}

impl Lane {
    fn retries(&self, column: &ColumnFreshness) -> bool {
        !self.loading && self.answering && column.retry_when_answering
    }

    fn needs_following(&self, column: &ColumnFreshness) -> bool {
        self.loading || column.checking || !self.answering || column.retry_when_answering
    }
}

impl Browser {
    pub(in crate::app::browser) fn column_not_responding(&self, depth: usize) -> bool {
        self.column_freshness(depth)
            .is_some_and(|column| column.borrow().not_responding)
    }

    pub fn column_disconnected(&self, depth: usize) -> bool {
        self.column_freshness(depth)
            .is_some_and(|column| column.borrow().disconnected)
    }

    /// `NotMounted` is a dropped mount only for a folder that was reachable: the first load of
    /// a share nobody mounted fails like any other.
    pub(in crate::app::browser) fn lost_its_mount(&self, depth: usize) -> bool {
        self.column_freshness(depth).is_some_and(|column| {
            let column = column.borrow();
            column.listed || column.disconnected
        }) || self
            .column_entry_counts(depth)
            .is_some_and(|counts| counts.total > 0)
    }

    pub fn set_column_disconnected(self: &Rc<Self>, depth: usize, disconnected: bool) {
        let Some(column) = self.column_freshness(depth) else {
            return;
        };
        let (changed, cleared_not_responding) = {
            let mut column = column.borrow_mut();
            let changed = column.disconnected != disconnected;
            column.disconnected = disconnected;
            let cleared_not_responding = if disconnected {
                column.retry_when_answering = false;
                column.relist = false;
                column.next_due = None;
                column.confirm_at = None;
                std::mem::replace(&mut column.not_responding, false)
            } else {
                false
            };
            (changed, cleared_not_responding)
        };
        if disconnected {
            self.metadata_loads.borrow_mut().remove(&depth);
            self.metadata_pending.borrow_mut().remove(&depth);
        }
        if cleared_not_responding {
            self.emit(BrowserEvent::ColumnNotResponding {
                depth,
                not_responding: false,
            });
        }
        if changed {
            self.emit(BrowserEvent::ColumnDisconnected {
                depth,
                disconnected,
            });
            self.reschedule_freshness();
        }
    }

    pub(in crate::app::browser) fn follow_remote_mounts(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        let watch = self.source.follow_remote_mounts(Rc::new(move |event| {
            if let Some(browser) = weak.upgrade() {
                browser.handle_remote_mount_event(event);
            }
        }));
        self.freshness.remote_mounts.replace(Some(watch));
    }

    fn handle_remote_mount_event(self: &Rc<Self>, event: RemoteMountEvent) {
        match event {
            RemoteMountEvent::Removed(root) => self.handle_remote_mount_removed(&root),
            RemoteMountEvent::Added(root) => self.handle_remote_mount_added(&root),
        }
    }

    fn handle_remote_mount_removed(self: &Rc<Self>, root: &Location) {
        let affected: Vec<(usize, Option<crate::services::RequestId>)> = {
            let state = self.state.borrow();
            state
                .columns
                .iter()
                .enumerate()
                .filter(|(_, column)| column.location.is_within(root))
                .map(|(depth, column)| {
                    let loading = (column.load_state == LoadState::Loading)
                        .then(|| state.request_id_for_depth(depth))
                        .flatten();
                    (depth, loading)
                })
                .collect()
        };
        for (depth, loading_request) in affected {
            if let Some(column) = self.column_freshness(depth) {
                column.borrow_mut().reconnects_left = 0;
            }
            self.set_column_disconnected(depth, true);
            if let Some(request_id) = loading_request {
                if let Some(load) = self.loads.borrow_mut().get_mut(depth) {
                    *load = LoadHandle::new(|| {});
                }
                self.receive_failure(
                    request_id,
                    crate::app::browser::loading::LoadFailure {
                        message: crate::i18n::tr("The location is not mounted"),
                        refused: false,
                        denied: false,
                        not_mounted: true,
                    },
                );
            }
        }
    }

    pub fn recover_disconnected_column(self: &Rc<Self>, depth: usize) -> bool {
        if !self.column_disconnected(depth) {
            return false;
        }
        let has_entries = self
            .column_entry_counts(depth)
            .is_some_and(|counts| counts.total > 0);
        if let Some(column) = self.column_freshness(depth) {
            column.borrow_mut().reconnects_left = RECONNECT_ATTEMPTS;
        }
        self.set_column_disconnected(depth, false);
        if has_entries {
            self.refresh_column_preserving_entries(depth);
        } else {
            self.retry_column(depth);
        }
        true
    }

    pub(in crate::app::browser) fn retry_failed_reconnect(self: &Rc<Self>, depth: usize) {
        let Some(column) = self.column_freshness(depth) else {
            return;
        };
        if column.borrow().reconnects_left == 0 {
            return;
        }
        let (browser, column) = (Rc::downgrade(self), Rc::downgrade(&column));
        glib::timeout_add_local_once(RECONNECT_RETRY, move || {
            let (Some(browser), Some(column)) = (browser.upgrade(), column.upgrade()) else {
                return;
            };
            let failed = browser
                .state
                .borrow()
                .columns
                .get(depth)
                .is_some_and(|shown| matches!(shown.load_state, LoadState::Error(_)))
                && browser
                    .column_freshness(depth)
                    .is_some_and(|now| Rc::ptr_eq(&now, &column));
            let left = column.borrow().reconnects_left;
            if failed && left > 0 {
                column.borrow_mut().reconnects_left = left - 1;
                browser.refresh_column(depth);
            }
        });
    }

    fn handle_remote_mount_added(self: &Rc<Self>, root: &Location) {
        let affected: Vec<usize> = {
            let state = self.state.borrow();
            state
                .columns
                .iter()
                .enumerate()
                .filter(|(depth, column)| {
                    column.location.is_within(root) && self.column_disconnected(*depth)
                })
                .map(|(depth, _)| depth)
                .collect()
        };
        for depth in affected {
            self.recover_disconnected_column(depth);
        }
    }

    pub(in crate::app::browser) fn follow_lanes(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        let lanes = self.source.follow_responsiveness(Rc::new(move || {
            if let Some(browser) = weak.upgrade() {
                browser.follow_responsiveness();
            }
        }));
        self.freshness.lanes.replace(Some(lanes));
    }

    pub fn follow_responsiveness(self: &Rc<Self>) {
        let mut sweep = Sweep::default();
        for (depth, column) in self.freshness_columns().into_iter().enumerate() {
            self.sweep_column(depth, &column, &mut sweep);
        }
        for (depth, not_responding) in sweep.changed {
            self.emit(BrowserEvent::ColumnNotResponding {
                depth,
                not_responding,
            });
        }
        self.keep_following_responsiveness(sweep.follow);
        for (depth, failed) in sweep.answered {
            match failed {
                true => self.retry_column(depth),
                false => self.refresh_keeping_listing(depth, false),
            }
        }
    }

    fn sweep_column(&self, depth: usize, column: &Rc<RefCell<ColumnFreshness>>, sweep: &mut Sweep) {
        let Some(location) = self.location_at(depth) else {
            return;
        };
        let responsiveness = self.source.responsiveness(&location);
        let (loading, failed) = self.load_progress(depth);
        let lane = Lane {
            loading,
            answering: responsiveness == Responsiveness::Answering,
        };
        let mut column = column.borrow_mut();
        let not_responding =
            responsiveness == Responsiveness::NotResponding && !failed && !column.disconnected;
        if !column.disconnected && lane.retries(&column) && self.may_retry(&location, failed) {
            column.retry_when_answering = false;
            sweep.answered.push((depth, failed));
        }
        sweep.follow |= !column.disconnected && lane.needs_following(&column);
        if column.not_responding != not_responding {
            column.not_responding = not_responding;
            sweep.changed.push((depth, not_responding));
        }
    }

    /// Whether the column is loading, and whether its load failed.
    fn load_progress(&self, depth: usize) -> (bool, bool) {
        match self
            .state
            .borrow()
            .columns
            .get(depth)
            .map(|column| &column.load_state)
        {
            Some(LoadState::Loading) => (true, false),
            Some(LoadState::Error(_) | LoadState::Denied { .. }) => (false, true),
            _ => (false, false),
        }
    }

    /// A failed load always retries; a kept listing waits for a quiet folder.
    fn may_retry(&self, location: &Location, failed: bool) -> bool {
        failed || (!self.freshness_held() && !Self::operation_touches(location))
    }

    pub(super) fn keep_following_responsiveness(self: &Rc<Self>, follow: bool) {
        let follow = follow && self.freshness.input.get().presence != Presence::Hidden;
        if follow == self.freshness.following.replace(follow) {
            return;
        }
        if let Some(timer) = self.freshness.follow_timer.take() {
            timer.remove();
        }
        if !follow || cfg!(any(test, feature = "test-support")) {
            return;
        }
        let weak = Rc::downgrade(self);
        let timer = glib::timeout_add_seconds_local_once(1, move || {
            if let Some(browser) = weak.upgrade() {
                browser.freshness.follow_timer.take();
                browser.freshness.following.set(false);
                browser.follow_responsiveness();
            }
        });
        self.freshness.follow_timer.replace(Some(timer));
    }
}
