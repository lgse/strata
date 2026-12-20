// SPDX-License-Identifier: MIT

//! Writing rendered thumbnails to the shared on-disk cache off the render worker.

use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{Mutex, MutexGuard},
};

use strata_fs::adapters::thumbnail_cache;

struct PersistJob {
    path: PathBuf,
    mtime: i64,
    canonical: thumbnail_cache::Canonical,
}

/// Bounded: slow disk never delays display; over capacity the oldest entry drops. Each entry is
/// at most a 256 px image, so the queue stays within a few MiB.
const MAX_PERSIST_QUEUE: usize = 32;

struct PersistState {
    queue: VecDeque<PersistJob>,
    running: bool,
}

impl PersistState {
    const fn new() -> Self {
        Self {
            queue: VecDeque::new(),
            running: false,
        }
    }

    fn push(&mut self, job: PersistJob) {
        if self.queue.len() >= MAX_PERSIST_QUEUE {
            self.queue.pop_front();
        }
        self.queue.push_back(job);
    }
}

struct PersistQueue {
    state: Mutex<PersistState>,
    #[cfg(test)]
    idle: std::sync::Condvar,
}

impl PersistQueue {
    const fn new() -> Self {
        Self {
            state: Mutex::new(PersistState::new()),
            #[cfg(test)]
            idle: std::sync::Condvar::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, PersistState> {
        self.state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    fn enqueue(&self, job: PersistJob) -> bool {
        let mut state = self.lock();
        state.push(job);
        if state.running {
            false
        } else {
            state.running = true;
            true
        }
    }

    fn pop_next(&self) -> Option<PersistJob> {
        let mut state = self.lock();
        let next = state.queue.pop_front();
        if next.is_none() {
            state.running = false;
            #[cfg(test)]
            self.idle.notify_all();
        }
        next
    }

    fn finish_abruptly(&self) {
        let mut state = self.lock();
        state.running = false;
        #[cfg(test)]
        self.idle.notify_all();
    }
}

// Process-wide: the persistence pump runs on a worker thread, so the queue
// cannot be a main-thread local like the pool state.
static PERSIST: PersistQueue = PersistQueue::new();

pub(super) fn enqueue(path: PathBuf, mtime: i64, canonical: thumbnail_cache::Canonical) {
    if PERSIST.enqueue(PersistJob {
        path,
        mtime,
        canonical,
    }) {
        pump();
    }
}

fn pump() {
    drop(gio::spawn_blocking(|| {
        struct RunningGuard {
            finished: bool,
        }

        impl Drop for RunningGuard {
            fn drop(&mut self) {
                if !self.finished {
                    PERSIST.finish_abruptly();
                }
            }
        }

        let mut guard = RunningGuard { finished: false };
        while let Some(job) = PERSIST.pop_next() {
            store_job(job);
        }
        guard.finished = true;
    }));
}

fn store_job(job: PersistJob) {
    #[cfg(test)]
    if let Some(hook) = test_store_hook() {
        hook(&job.path, job.mtime);
        return;
    }
    // Best effort: store failures are dropped; the in-memory result already applied.
    thumbnail_cache::store_canonical(&job.path, job.mtime, &job.canonical);
}

#[cfg(test)]
type TestStore = std::sync::Arc<dyn Fn(&std::path::Path, i64) + Send + Sync>;

#[cfg(test)]
static TEST_STORE: Mutex<Option<TestStore>> = Mutex::new(None);

#[cfg(test)]
fn test_store_hook() -> Option<TestStore> {
    TEST_STORE
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .clone()
}

#[cfg(test)]
pub(super) struct TestStoreGuard(Option<TestStore>);

#[cfg(test)]
impl Drop for TestStoreGuard {
    fn drop(&mut self) {
        let previous = self.0.take();
        let mut slot = TEST_STORE
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        *slot = previous;
    }
}

#[cfg(test)]
pub(super) fn install_test_store(
    hook: impl Fn(&std::path::Path, i64) + Send + Sync + 'static,
) -> TestStoreGuard {
    let mut slot = TEST_STORE
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let previous = slot.replace(std::sync::Arc::new(hook));
    TestStoreGuard(previous)
}

#[cfg(test)]
pub(super) fn pending_len() -> usize {
    PERSIST.lock().queue.len()
}

#[cfg(test)]
pub(super) fn wait_idle(timeout: std::time::Duration) -> bool {
    let deadline = std::time::Instant::now() + timeout;
    let mut state = PERSIST.lock();
    while state.running || !state.queue.is_empty() {
        let Some(remaining) = deadline.checked_duration_since(std::time::Instant::now()) else {
            return false;
        };
        state = PERSIST
            .idle
            .wait_timeout(state, remaining)
            .unwrap_or_else(|poison| poison.into_inner())
            .0;
    }
    true
}

#[cfg(test)]
mod tests;
