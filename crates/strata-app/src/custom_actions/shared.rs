// SPDX-License-Identifier: MIT

use std::{
    cell::RefCell,
    rc::{Rc, Weak},
};

use strata_fs::{
    adapters::{LocalActionRunner, LocalActionStore},
    services::{ActionCatalog, ActionRegistry, JobService},
};

thread_local! {
    /// The process's action registry, while a window holds it: the interface thread's.
    static SHARED_REGISTRY: RefCell<Weak<ActionRegistry>> = const { RefCell::new(Weak::new()) };
    /// The process's service, while a window holds it: the interface thread's.
    static SHARED_JOBS: RefCell<Weak<JobService>> = const { RefCell::new(Weak::new()) };
}

/// The process's action registry, made with the first window that asks for it.
pub(super) fn join_registry() -> Rc<ActionRegistry> {
    SHARED_REGISTRY.with(|slot| {
        let mut slot = slot.borrow_mut();
        slot.upgrade().unwrap_or_else(|| {
            let fresh = ActionRegistry::new(LocalActionStore::new());
            *slot = Rc::downgrade(&fresh);
            fresh
        })
    })
}

/// The shared catalog as last loaded, without creating a registry or starting a reload.
pub(super) fn loaded_catalog() -> Option<Rc<ActionCatalog>> {
    SHARED_REGISTRY.with(|slot| slot.borrow().upgrade().map(|registry| registry.catalog()))
}

/// The process's job service, made with the first window that asks for it.
pub(super) fn join_jobs() -> Rc<JobService> {
    SHARED_JOBS.with(|slot| {
        let mut slot = slot.borrow_mut();
        slot.upgrade().unwrap_or_else(|| {
            let fresh = JobService::new(LocalActionRunner::new());
            *slot = Rc::downgrade(&fresh);
            fresh
        })
    })
}
