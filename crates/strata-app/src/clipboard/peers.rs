// SPDX-License-Identifier: MIT

use std::{cell::RefCell, rc::Rc};

use strata_core::model::Location;
use strata_platform::clipboard::{CopyId, Selection};

use super::matching::LocationSet;
use crate::{
    App,
    slots::{Later, WeakLater},
};

thread_local! {
    /// Every live window's queue on the interface thread, for cross-window cut clearing.
    static WINDOWS: RefCell<Vec<WeakLater<App>>> = const { RefCell::new(Vec::new()) };
    /// A cut offer left behind by a window that closed before another window pasted it.
    static ORPHANED_CUT: RefCell<Option<(CopyId, Vec<Location>)>> = const { RefCell::new(None) };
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
        WINDOWS.with(|windows| {
            let Ok(mut windows) = windows.try_borrow_mut() else {
                return;
            };
            windows.retain(|open| open.is_live() && !open.same_as(&self.window));
        });
    }
}

pub(super) fn remember_orphaned_cut(copy: CopyId, cut: Vec<Location>) {
    let _ = ORPHANED_CUT.try_with(|slot| {
        if let Ok(mut slot) = slot.try_borrow_mut() {
            *slot = Some((copy, cut));
        }
    });
}

pub(super) fn forget_orphaned_cut() {
    let _ = ORPHANED_CUT.try_with(|slot| {
        if let Ok(mut slot) = slot.try_borrow_mut() {
            *slot = None;
        }
    });
}

/// Reconciles a cut offer left behind by a closed window when another window moves its items.
pub(super) fn reconcile_orphaned_cut(app: &mut App, transferred: &[Location]) -> bool {
    let Some((copy_id, mut cut)) = ORPHANED_CUT.with(|slot| slot.borrow_mut().take()) else {
        return false;
    };
    let still_offered = app
        .clipboard
        .handle
        .offered(Selection::Clipboard)
        .and_then(|offer| offer.ours)
        == Some(copy_id);
    if !still_offered {
        return false;
    }
    let before = cut.len();
    super::retain_untransferred(&mut cut, &LocationSet::new(transferred));
    if cut.len() == before {
        remember_orphaned_cut(copy_id, cut);
        return false;
    }
    if cut.is_empty() {
        let _ = app.clipboard.handle.clear(copy_id);
        app.clipboard.has_files = false;
        app.clipboard.has_image = false;
    } else if app.clipboard.write_files(&cut, true) {
        app.clipboard.set_marks(Vec::new(), cut);
    }
    true
}

/// Delivers moved cut locations to every live window (skipping `sender` when already handled).
pub(super) fn broadcast_cut_transfer(sender: Option<&Peer>, transferred: &[Location]) {
    if transferred.is_empty() {
        return;
    }
    let targets: Vec<Later<App>> = WINDOWS.with(|windows| {
        let mut windows = windows.borrow_mut();
        windows.retain(WeakLater::is_live);
        windows
            .iter()
            .filter(|open| sender.is_none_or(|peer| !open.same_as(&peer.window)))
            .filter_map(WeakLater::upgrade)
            .collect()
    });
    if targets.is_empty() {
        return;
    }
    let moved: Rc<[Location]> = transferred.into();
    for later in targets {
        let moved = Rc::clone(&moved);
        later.then(move |app, _| {
            let consumed = super::complete_local_cut_transfer(app, &moved);
            consumed || reconcile_orphaned_cut(app, &moved)
        });
    }
    crate::host::windowed::wake_pending();
}
