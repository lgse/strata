// SPDX-License-Identifier: MIT

//! Cooperative cancellation of the one hook a worker runs at a time, shared between the UI
//! thread and the sidebar and search workers.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// What the UI thread knows about a running job, to decide whether to cancel it.
pub(crate) trait JobKey {
    fn plugin_id(&self) -> &str;
}

/// `G` is extra worker-specific state checked under the same lock as the running job, so a job
/// cannot start after the UI thread changed it and missed the job.
pub(crate) struct JobCancel<K, G = ()> {
    state: Mutex<JobCancelState<K, G>>,
}

struct JobCancelState<K, G> {
    globally_enabled: bool,
    gate: G,
    running: Option<(K, Arc<AtomicBool>)>,
}

impl<K, G: Default> JobCancel<K, G> {
    pub(crate) fn new(globally_enabled: bool) -> Self {
        Self {
            state: Mutex::new(JobCancelState {
                globally_enabled,
                gate: G::default(),
                running: None,
            }),
        }
    }
}

impl<K, G> JobCancel<K, G> {
    fn lock(&self) -> MutexGuard<'_, JobCancelState<K, G>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn set_globally_enabled(&self, enabled: bool) {
        let mut guard = self.lock();
        guard.globally_enabled = enabled;
        if !enabled {
            cancel_if(&guard, |_| true);
        }
    }

    pub(crate) fn cancel_all(&self) {
        self.set_globally_enabled(false);
    }

    pub(crate) fn cancel_running(&self) {
        self.cancel_where(|_| true);
    }

    pub(crate) fn cancel_where(&self, matches: impl FnOnce(&K) -> bool) {
        cancel_if(&self.lock(), matches);
    }

    /// Changes the gate and cancels the running job when `update` says it may no longer run.
    pub(crate) fn update_gate(&self, update: impl FnOnce(&mut G, Option<&K>) -> bool) {
        let mut guard = self.lock();
        let state = &mut *guard;
        let running = state.running.as_ref().map(|(key, _)| key);
        if update(&mut state.gate, running) {
            cancel_if(&guard, |_| true);
        }
    }

    /// Records `key` as the running job, unless plugins are off or `admit` refuses it.
    pub(crate) fn begin_job(
        self: &Arc<Self>,
        key: K,
        admit: impl FnOnce(&G, &K) -> bool,
    ) -> Option<JobGuard<K, G>> {
        let mut guard = self.lock();
        if !guard.globally_enabled || !admit(&guard.gate, &key) {
            return None;
        }
        let flag = Arc::new(AtomicBool::new(false));
        guard.running = Some((key, Arc::clone(&flag)));
        Some(JobGuard {
            cancel: Arc::clone(self),
            flag,
        })
    }
}

impl<K: JobKey, G> JobCancel<K, G> {
    pub(crate) fn cancel_plugin(&self, plugin_id: &str) {
        self.cancel_where(|key| key.plugin_id() == plugin_id);
    }
}

fn cancel_if<K, G>(state: &JobCancelState<K, G>, matches: impl FnOnce(&K) -> bool) {
    if let Some((key, flag)) = &state.running
        && matches(key)
    {
        flag.store(true, Ordering::Release);
    }
}

/// Clears the running job when the hook returns.
pub(crate) struct JobGuard<K, G> {
    cancel: Arc<JobCancel<K, G>>,
    flag: Arc<AtomicBool>,
}

impl<K, G> JobGuard<K, G> {
    pub(crate) fn flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.flag)
    }

    pub(crate) fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::Acquire)
    }
}

impl<K, G> Drop for JobGuard<K, G> {
    fn drop(&mut self) {
        self.cancel.lock().running = None;
    }
}
