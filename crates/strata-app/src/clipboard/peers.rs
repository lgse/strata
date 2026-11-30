// SPDX-License-Identifier: MIT

use std::{cell::RefCell, collections::HashSet, rc::Rc};

use strata_components::contract::EntryId;
use strata_core::model::Location;
use strata_platform::clipboard::{CopyId, Files};
#[cfg(test)]
use strata_platform::clipboard::{CopyState, Offered};

use super::matching::LocationSet;
use crate::{
    App,
    slots::{Ids, Later, WeakLater},
};

#[derive(Clone, Debug, Default)]
struct Shared {
    /// Active platform copy id for Strata's current file copy/cut offer, if attached.
    copy: Option<CopyId>,
    /// Locations marked as copied across all open windows.
    copied: Vec<Location>,
    /// Locations marked as cut across all open windows.
    cut: Vec<Location>,
    /// Process-wide unattached fallback file offer (used in headless/offscreen mode).
    fallback_files: Option<Files>,
}

impl Shared {
    fn is_empty(&self) -> bool {
        self.copy.is_none()
            && self.copied.is_empty()
            && self.cut.is_empty()
            && self.fallback_files.is_none()
    }

    fn clear(&mut self) -> bool {
        if self.is_empty() {
            return false;
        }
        self.copy = None;
        self.copied.clear();
        self.cut.clear();
        self.fallback_files = None;
        true
    }
}

pub(super) struct ClearedOffer {
    pub(super) copy: Option<CopyId>,
    pub(super) had_fallback_files: bool,
}

pub(super) struct CutReconcile {
    pub(super) previous_copy: Option<CopyId>,
    pub(super) had_fallback_files: bool,
    pub(super) remaining: Vec<Location>,
}

#[cfg(test)]
#[derive(Clone, Debug, Default)]
struct MockHub {
    active: bool,
    offered: Option<Offered>,
    states: std::collections::HashMap<CopyId, CopyState>,
}

thread_local! {
    /// Every live window's queue on the interface thread, for cross-window clipboard sync.
    static WINDOWS: RefCell<Vec<WeakLater<App>>> = const { RefCell::new(Vec::new()) };
    /// Process-wide copy/cut marks and active file offer shared by every Strata window.
    static SHARED: RefCell<Shared> = const { RefCell::new(Shared {
        copy: None,
        copied: Vec::new(),
        cut: Vec::new(),
        fallback_files: None,
    }) };
    #[cfg(test)]
    static MOCK_HUB: RefCell<MockHub> = RefCell::new(MockHub::default());
}

/// Registers one window in the interface-thread peer list; unregisters on drop.
pub(super) struct Peer {
    window: WeakLater<App>,
}

impl Peer {
    pub(super) fn join(later: &Later<App>) -> Self {
        let window = later.downgrade();
        WINDOWS.with(|windows| {
            let mut windows = windows.borrow_mut();
            windows.retain(WeakLater::is_live);
            windows.push(later.downgrade());
        });
        Self { window }
    }
}

impl Drop for Peer {
    fn drop(&mut self) {
        let empty = WINDOWS
            .try_with(|windows| {
                let Ok(mut windows) = windows.try_borrow_mut() else {
                    return false;
                };
                windows.retain(|open| open.is_live() && !open.same_as(&self.window));
                windows.is_empty()
            })
            .unwrap_or(false);
        if empty {
            clear_all();
        }
    }
}

pub(super) fn clear_all() {
    let _ = SHARED.try_with(|shared| {
        if let Ok(mut shared) = shared.try_borrow_mut() {
            shared.clear();
        }
    });
    #[cfg(test)]
    let _ = MOCK_HUB.try_with(|mock| {
        if let Ok(mut mock) = mock.try_borrow_mut() {
            *mock = MockHub::default();
        }
    });
}

#[cfg(test)]
pub(super) fn set_mock_hub(
    offered: Option<Offered>,
    states: impl IntoIterator<Item = (CopyId, CopyState)>,
) {
    MOCK_HUB.with(|mock| {
        *mock.borrow_mut() = MockHub {
            active: true,
            offered,
            states: states.into_iter().collect(),
        };
    });
}

#[cfg(test)]
pub(super) fn mock_offered() -> Option<Option<Offered>> {
    MOCK_HUB.with(|mock| {
        let mock = mock.borrow();
        mock.active.then(|| mock.offered.clone())
    })
}

#[cfg(test)]
pub(super) fn mock_state(copy_id: CopyId) -> Option<CopyState> {
    MOCK_HUB.with(|mock| {
        let mock = mock.borrow();
        mock.active
            .then(|| mock.states.get(&copy_id).copied())
            .flatten()
    })
}

pub(super) fn active_copy() -> Option<CopyId> {
    SHARED.with(|shared| shared.borrow().copy)
}

pub(super) fn fallback_files() -> Option<Files> {
    SHARED.with(|shared| shared.borrow().fallback_files.clone())
}

pub(super) fn snapshot_for(ids: &Ids) -> (HashSet<EntryId>, HashSet<EntryId>, Option<Files>) {
    SHARED.with(|shared| {
        let shared = shared.borrow();
        let copied_ids = shared.copied.iter().map(|loc| ids.of(loc)).collect();
        let cut_ids = shared.cut.iter().map(|loc| ids.of(loc)).collect();
        (copied_ids, cut_ids, shared.fallback_files.clone())
    })
}

pub(super) fn set_active_offer(copy: Option<CopyId>, fallback_files: Option<Files>) {
    SHARED.with(|shared| {
        let mut shared = shared.borrow_mut();
        shared.copy = copy;
        shared.fallback_files = fallback_files;
    });
}

pub(super) fn set_marks(copy: Option<CopyId>, copied: Vec<Location>, cut: Vec<Location>) {
    SHARED.with(|shared| {
        let mut shared = shared.borrow_mut();
        shared.copy = copy;
        shared.copied = copied;
        shared.cut = cut;
    });
}

pub(super) fn clear_shared_marks() -> bool {
    SHARED.with(|shared| shared.borrow_mut().clear())
}

pub(super) fn clear_if_copy(copy: CopyId) -> bool {
    SHARED.with(|shared| {
        let mut shared = shared.borrow_mut();
        if shared.copy != Some(copy) {
            return false;
        }
        shared.clear()
    })
}

pub(super) fn take_file_offer() -> ClearedOffer {
    SHARED.with(|shared| {
        let mut shared = shared.borrow_mut();
        let cleared = ClearedOffer {
            copy: shared.copy,
            had_fallback_files: shared.fallback_files.is_some(),
        };
        shared.clear();
        cleared
    })
}

pub(super) fn is_cut_match(sources: &[Location]) -> bool {
    SHARED.with(|shared| super::same_locations(sources, &shared.borrow().cut))
}

pub(super) fn reconcile_cut(transferred: &[Location]) -> Option<CutReconcile> {
    if transferred.is_empty() {
        return None;
    }
    SHARED.with(|shared| {
        let mut shared = shared.borrow_mut();
        if shared.cut.is_empty() {
            return None;
        }
        let before = shared.cut.len();
        super::retain_untransferred(&mut shared.cut, &LocationSet::new(transferred));
        if shared.cut.len() == before {
            return None;
        }
        let remaining = shared.cut.clone();
        let previous_copy = shared.copy;
        let had_fallback_files = shared.fallback_files.is_some();
        if remaining.is_empty() {
            shared.copy = None;
            shared.copied.clear();
            shared.fallback_files = None;
        }
        Some(CutReconcile {
            previous_copy,
            had_fallback_files,
            remaining,
        })
    })
}

fn collect_targets(sender: Option<&Peer>) -> Vec<Later<App>> {
    WINDOWS.with(|windows| {
        let mut windows = windows.borrow_mut();
        windows.retain(WeakLater::is_live);
        windows
            .iter()
            .filter(|open| sender.is_none_or(|peer| !open.same_as(&peer.window)))
            .filter_map(WeakLater::upgrade)
            .collect()
    })
}

/// Syncs copy/cut marks (and unattached fallback files) across sibling windows.
pub(super) fn broadcast_marks(sender: Option<&Peer>) {
    let targets = collect_targets(sender);
    if targets.is_empty() {
        return;
    }
    for later in targets {
        later.then(|app, _| app.clipboard.sync_marks_from_shared());
    }
    crate::host::queues::wake_pending();
}

/// Clears marks and any matching file offer across sibling windows.
pub(super) fn broadcast_clear_offer(
    sender: Option<&Peer>,
    copy: Option<CopyId>,
    cleared_platform: bool,
) {
    let targets = collect_targets(sender);
    if targets.is_empty() {
        return;
    }
    for later in targets {
        later.then(move |app, _| app.clipboard.apply_clear_offer(copy, cleared_platform));
    }
    crate::host::queues::wake_pending();
}

/// Delivers moved cut locations to every live window.
pub(super) fn broadcast_cut_transfer(transferred: &[Location]) {
    if transferred.is_empty() || SHARED.with(|shared| shared.borrow().cut.is_empty()) {
        return;
    }
    let targets = collect_targets(None);
    if targets.is_empty() {
        return;
    }
    let moved: Rc<[Location]> = transferred.into();
    for later in targets {
        let moved = Rc::clone(&moved);
        later.then(move |app, _| super::reconcile_cut_transfer(app, &moved));
    }
    crate::host::queues::wake_pending();
}
