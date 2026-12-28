// SPDX-License-Identifier: MIT

//! Encodes archive members on several threads and writes them in the order they were submitted.

#[cfg(test)]
mod tests;

use super::super::{ArchiveError, check_archive_cancelled};
use std::{
    collections::VecDeque,
    io,
    panic::{AssertUnwindSafe, catch_unwind, resume_unwind},
    sync::{
        Arc, Condvar, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, Scope},
    time::Duration,
};

const MAX_WORKERS: usize = 16;
const MIB: usize = 1 << 20;
/// A stored member is as fast to stream, so only small ones are worth holding.
const LARGEST_STORED_MEMBER: u64 = 4 << 20;
/// What a member holds besides its data.
pub(super) const ENTRY_BYTES: usize = 4 << 10;
/// What an encoder holds besides its dictionary.
pub(super) const ENCODER_BYTES: usize = MIB;
/// A member that waits to be streamed holds a file and not memory. This keeps such files few.
pub(super) const OPEN_FILE_BYTES: usize = 32 * MIB;
/// The budget where a quarter of the available memory is less, as long as half of it is not.
const MODEST_MEMORY: usize = 128 * MIB;
/// How soon the writing thread notices a cancellation while it waits for a worker.
const CANCELLATION_INTERVAL: Duration = Duration::from_millis(20);

#[derive(Clone, Copy, Debug)]
pub(super) struct Limits {
    pub workers: usize,
    /// Bytes that running encoders and finished members may hold together.
    pub memory: usize,
}

#[cfg(test)]
thread_local! {
    /// Limits for the archives that this thread writes.
    pub(super) static TEST_LIMITS: std::cell::Cell<Option<Limits>> =
        const { std::cell::Cell::new(None) };
}

impl Limits {
    /// Uses at most `most_memory`.
    pub(super) fn for_system(most_memory: usize) -> Self {
        #[cfg(test)]
        if let Some(limits) = TEST_LIMITS.get() {
            return limits;
        }
        let available = std::fs::read_to_string("/proc/meminfo")
            .ok()
            .and_then(|meminfo| available_memory(&meminfo));
        Self {
            workers: thread::available_parallelism()
                .map_or(1, usize::from)
                .min(MAX_WORKERS),
            memory: memory_budget(available, most_memory),
        }
    }

    /// Whether to encode a member in memory: several like it have to fit at once.
    pub(super) fn allows(&self, charge: usize, size: u64, stored: bool) -> bool {
        charge <= self.memory / 4 && (!stored || size <= LARGEST_STORED_MEMBER)
    }
}

fn memory_budget(available: Option<usize>, most_memory: usize) -> usize {
    let budget = available.map_or(MODEST_MEMORY, |available| {
        (available / 4).max(MODEST_MEMORY.min(available / 2))
    });
    budget.min(most_memory)
}

fn available_memory(meminfo: &str) -> Option<usize> {
    let line = meminfo
        .lines()
        .find_map(|line| line.strip_prefix("MemAvailable:"))?;
    let kibibytes: usize = line.trim().strip_suffix("kB")?.trim().parse().ok()?;
    kibibytes.checked_mul(1024)
}

/// Tells workers to give up, because of a cancellation or an earlier error.
pub(super) struct Stop<'env> {
    cancelled: &'env AtomicBool,
    abandoned: AtomicBool,
}

impl<'env> Stop<'env> {
    pub(super) fn new(cancelled: &'env AtomicBool) -> Self {
        Self {
            cancelled,
            abandoned: AtomicBool::new(false),
        }
    }

    pub(super) fn check(&self) -> io::Result<()> {
        if self.cancelled.load(Ordering::Relaxed) || self.abandoned.load(Ordering::Relaxed) {
            Err(io::Error::other("Archive operation cancelled"))
        } else {
            Ok(())
        }
    }
}

pub(super) trait Member: Send {
    /// What the member costs of [`Limits::memory`] until it is written.
    fn held_bytes(&self) -> usize;
}

type Outcome<M> = Result<M, ArchiveError>;
type Encode<'env, M> = Box<dyn FnOnce(&Stop<'env>) -> Outcome<M> + Send + 'env>;

struct Job<'env, M> {
    index: usize,
    charge: usize,
    encode: Encode<'env, M>,
}

enum Slot<M> {
    Encoding,
    Finished {
        outcome: thread::Result<Outcome<M>>,
        held: usize,
    },
}

struct State<'env, M> {
    jobs: VecDeque<Job<'env, M>>,
    idle_workers: usize,
    /// Every member that is submitted and not written, the oldest first.
    slots: VecDeque<Slot<M>>,
    written: usize,
    held: usize,
}

struct Shared<'env, M> {
    state: Mutex<State<'env, M>>,
    job_added: Condvar,
    job_changed: Condvar,
    stop: Stop<'env>,
}

impl<'env, M: Member> Shared<'env, M> {
    fn lock(&self) -> MutexGuard<'_, State<'env, M>> {
        self.state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    fn work(&self) {
        while let Some(job) = self.next_job() {
            self.run(job);
        }
    }

    fn next_job(&self) -> Option<Job<'env, M>> {
        let mut state = self.lock();
        loop {
            if self.stop.check().is_err() {
                return None;
            }
            if let Some(job) = state.jobs.pop_front() {
                self.job_changed.notify_one();
                return Some(job);
            }
            state.idle_workers += 1;
            state = self
                .job_added
                .wait(state)
                .unwrap_or_else(|poison| poison.into_inner());
            state.idle_workers -= 1;
        }
    }

    fn run(&self, job: Job<'env, M>) {
        let encode = job.encode;
        // The writing thread waits for this slot, so a panic has to reach it as a result.
        let outcome = catch_unwind(AssertUnwindSafe(|| encode(&self.stop)));
        let held = match &outcome {
            Ok(Ok(member)) => member.held_bytes(),
            _ => 0,
        };
        let mut state = self.lock();
        state.held = state.held - job.charge + held;
        let position = job.index - state.written;
        state.slots[position] = Slot::Finished { outcome, held };
        self.job_changed.notify_one();
    }
}

/// Accepts members on the thread that also writes them.
pub(super) struct Pipeline<'scope, 'env, 'write, M: Member> {
    scope: &'scope Scope<'scope, 'env>,
    shared: Arc<Shared<'env, M>>,
    limits: Limits,
    workers: usize,
    write: &'write mut dyn FnMut(M) -> Result<(), ArchiveError>,
    /// The first error, which every later call reports again.
    failed: Option<ArchiveError>,
}

/// Runs `submit_all`, and calls `write` on this thread for every member in submission order.
///
/// Reports the error of the earliest member that has one, as encoding one by one would. No
/// worker outlives the call.
pub(super) fn encode_in_order<'env, M: Member + 'env>(
    limits: Limits,
    cancelled: &'env AtomicBool,
    write: &mut dyn FnMut(M) -> Result<(), ArchiveError>,
    submit_all: impl FnOnce(&mut Pipeline<'_, 'env, '_, M>) -> Result<(), ArchiveError>,
) -> Result<(), ArchiveError> {
    thread::scope(|scope| {
        let mut pipeline = Pipeline {
            scope,
            shared: Arc::new(Shared {
                state: Mutex::new(State {
                    jobs: VecDeque::new(),
                    idle_workers: 0,
                    slots: VecDeque::new(),
                    written: 0,
                    held: 0,
                }),
                job_added: Condvar::new(),
                job_changed: Condvar::new(),
                stop: Stop::new(cancelled),
            }),
            limits,
            workers: 0,
            write,
            failed: None,
        };
        let submitted = submit_all(&mut pipeline);
        pipeline.write_until(|state| state.slots.is_empty())?;
        submitted
    })
}

impl<'env, M: Member + 'env> Pipeline<'_, 'env, '_, M> {
    pub(super) fn limits(&self) -> Limits {
        self.limits
    }

    /// Queues a member that needs no encoding, or that `write` encodes itself.
    pub(super) fn pass(&mut self, member: M) -> Result<(), ArchiveError> {
        let held = member.held_bytes();
        self.wait_for_room(held)?;
        let mut state = self.shared.lock();
        state.held += held;
        state.slots.push_back(Slot::Finished {
            outcome: Ok(Ok(member)),
            held,
        });
        Ok(())
    }

    /// Queues a member that a worker encodes, holding up to `charge` bytes meanwhile.
    pub(super) fn encode(
        &mut self,
        charge: usize,
        encode: impl FnOnce(&Stop<'env>) -> Result<M, ArchiveError> + Send + 'env,
    ) -> Result<(), ArchiveError> {
        self.wait_for_room(charge)?;
        let mut state = self.shared.lock();
        state.held += charge;
        let index = state.written + state.slots.len();
        state.slots.push_back(Slot::Encoding);
        state.jobs.push_back(Job {
            index,
            charge,
            encode: Box::new(encode),
        });
        let needs_worker = state.idle_workers < state.jobs.len();
        drop(state);
        self.shared.job_added.notify_one();
        if needs_worker && self.workers < self.limits.workers {
            self.add_worker();
        }
        Ok(())
    }

    fn add_worker(&mut self) {
        let shared = self.shared.clone();
        let spawned = thread::Builder::new()
            .name("archive-encoder".into())
            .spawn_scoped(self.scope, move || shared.work());
        if spawned.is_ok() {
            self.workers += 1;
        } else if self.workers == 0 {
            let job = self.shared.lock().jobs.pop_front();
            if let Some(job) = job {
                self.shared.run(job);
            }
        }
    }

    /// Every queued job holds an open file, so no more may wait than there are workers.
    fn wait_for_room(&mut self, charge: usize) -> Result<(), ArchiveError> {
        let Limits { workers, memory } = self.limits;
        self.write_until(|state| {
            state.slots.is_empty()
                || (state.jobs.len() < workers && state.held.saturating_add(charge) <= memory)
        })
    }

    fn write_until(&mut self, done: impl Fn(&State<'env, M>) -> bool) -> Result<(), ArchiveError> {
        if let Some(error) = &self.failed {
            return Err(error.clone());
        }
        let written = loop {
            match self.next_finished(&done) {
                Ok(None) => break Ok(()),
                Ok(Some(member)) => {
                    if let Err(error) = (self.write)(member) {
                        break Err(error);
                    }
                }
                Err(error) => break Err(error),
            }
        };
        self.failed = written.clone().err();
        written
    }

    /// The oldest member once it is encoded, or `None` when `done` holds before that.
    fn next_finished(
        &self,
        done: impl Fn(&State<'env, M>) -> bool,
    ) -> Result<Option<M>, ArchiveError> {
        let mut state = self.shared.lock();
        loop {
            check_archive_cancelled(self.shared.stop.cancelled)?;
            match state.slots.pop_front() {
                Some(Slot::Finished { outcome, held }) => {
                    state.written += 1;
                    state.held -= held;
                    drop(state);
                    return outcome
                        .unwrap_or_else(|panic| resume_unwind(panic))
                        .map(Some);
                }
                Some(encoding) => state.slots.push_front(encoding),
                None => {}
            }
            if done(&state) {
                return Ok(None);
            }
            state = self
                .shared
                .job_changed
                .wait_timeout(state, CANCELLATION_INTERVAL)
                .unwrap_or_else(|poison| poison.into_inner())
                .0;
        }
    }
}

impl<M: Member> Drop for Pipeline<'_, '_, '_, M> {
    fn drop(&mut self) {
        // Under the lock, so that no worker misses it between its check and its wait.
        let state = self.shared.lock();
        self.shared.stop.abandoned.store(true, Ordering::Relaxed);
        drop(state);
        self.shared.job_added.notify_all();
    }
}
