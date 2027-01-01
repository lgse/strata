// SPDX-License-Identifier: MIT
//! Mount-lane coordination for search index walks and single-folder scans.

use std::{
    collections::HashSet,
    fs::FileType,
    path::{Component, Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

use super::{
    SearchExclusions, link_target_kind, native_kind,
    walk::{WalkFilters, directory_walker},
};
use crate::{
    adapters::mount_lanes,
    model::{EntryKind, MetadataValue},
    services::Responsiveness,
};

pub(super) const REMOTE_POLL_INTERVAL: Duration = Duration::from_millis(50);
/// Slight margin past `STALLED_AFTER` so `mount_lanes::responsiveness` is already `Stalled`.
const REMOTE_STALL_TIMEOUT: Duration =
    mount_lanes::STALLED_AFTER.saturating_add(Duration::from_millis(50));

/// Records an `ignore::Error` on the active mount lane without crediting unanswered I/O errors.
pub(super) fn record_ignore_error(error: &ignore::Error, progress: &mount_lanes::Progress) {
    match error.io_error() {
        Some(io_error) => {
            if let Some(errno) = rustix::io::Errno::from_io_error(io_error) {
                progress.answered(&Err::<(), _>(errno));
            }
        }
        // A malformed ignore file still means the mount answered the read.
        None => progress.beat(),
    }
}

/// Resolves an entry's kind and Unix mode, routing symlink target stats through `progress`.
pub(super) fn entry_kind_and_mode(
    path: &Path,
    file_type: Option<FileType>,
    entry_metadata: impl FnOnce() -> Option<std::fs::Metadata>,
    progress: &mount_lanes::Progress,
) -> (EntryKind, MetadataValue<u32>) {
    use std::os::unix::fs::MetadataExt;

    let Some(file_type) = file_type else {
        return (EntryKind::Other, MetadataValue::Unknown);
    };
    if file_type.is_dir() {
        return (EntryKind::Directory, MetadataValue::Unknown);
    }
    if file_type.is_symlink() {
        return symlink_kind_and_mode(path, progress);
    }
    let kind = native_kind(file_type, path);
    let mode = entry_metadata()
        .map(|metadata| MetadataValue::Known(metadata.mode()))
        .unwrap_or(MetadataValue::Unknown);
    (kind, mode)
}

fn symlink_kind_and_mode(
    path: &Path,
    progress: &mount_lanes::Progress,
) -> (EntryKind, MetadataValue<u32>) {
    use std::os::unix::fs::MetadataExt;

    if symlink_target_stalled(path) {
        return (EntryKind::SymbolicLink, MetadataValue::Unknown);
    }
    let metadata = progress
        .reach(path, None, || std::fs::metadata(path))
        .and_then(Result::ok);
    let Some(metadata) = metadata else {
        return (EntryKind::SymbolicLink, MetadataValue::Unknown);
    };
    let raw_mode = metadata.mode();
    let target_type = rustix::fs::FileType::from_raw_mode(raw_mode);
    (
        link_target_kind(Some(target_type)),
        MetadataValue::Known(raw_mode),
    )
}

fn symlink_target_stalled(link: &Path) -> bool {
    let Ok(target) = std::fs::read_link(link) else {
        return false;
    };
    let resolved = if target.is_absolute() {
        target
    } else {
        link.parent()
            .map_or(target.clone(), |parent| parent.join(&target))
    };
    let normalized = normalize_lexical(&resolved);
    mount_lanes::responsiveness(&normalized) != Responsiveness::Answering
}

fn normalize_lexical(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            other => normalized.push(other),
        }
    }
    normalized
}

pub(super) struct RemoteEntry {
    pub(super) path: PathBuf,
    pub(super) is_directory: bool,
    pub(super) kind: EntryKind,
    pub(super) mode: MetadataValue<u32>,
    pub(super) has_error: bool,
}

pub(super) struct RemoteSliceInput {
    pub(super) path: PathBuf,
    pub(super) overrides: ignore::overrides::Override,
    pub(super) boundaries: Arc<HashSet<PathBuf>>,
    pub(super) exclusions: SearchExclusions,
    pub(super) filters: WalkFilters,
    pub(super) skipped_entries: usize,
    pub(super) batch_limit: usize,
    pub(super) stopped: Arc<AtomicBool>,
}

pub(super) struct RemoteSliceOutput {
    pub(super) entries: Vec<RemoteEntry>,
    pub(super) processed_entries: usize,
    pub(super) unreadable: bool,
    pub(super) exhausted: bool,
    pub(super) admitted: mount_lanes::Admitted,
}

pub(super) enum RemoteSliceOutcome {
    Completed(RemoteSliceOutput),
    Stalled,
    Cancelled,
    TimeLimit,
    Failed,
}

#[derive(Clone, Copy)]
pub(super) struct RemoteBudget {
    pub(super) walk_start: Instant,
    pub(super) time_budget: Duration,
}

struct RemoteWait {
    answers: mpsc::Receiver<RemoteSliceOutput>,
    tracker: ProgressTracker,
    stopped: Arc<AtomicBool>,
    cancel: Arc<AtomicBool>,
    budget: RemoteBudget,
}

impl RemoteWait {
    fn wait(self, cancelled: impl Fn() -> bool) -> RemoteSliceOutcome {
        let stall_limit_ms = u64::try_from(REMOTE_STALL_TIMEOUT.as_millis()).unwrap_or(u64::MAX);
        loop {
            match self.answers.recv_timeout(REMOTE_POLL_INTERVAL) {
                Ok(output) => return RemoteSliceOutcome::Completed(output),
                Err(mpsc::RecvTimeoutError::Disconnected) => return RemoteSliceOutcome::Failed,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if let Some(outcome) = self.timeout_outcome(stall_limit_ms, &cancelled) {
                        self.cancel.store(true, Ordering::Release);
                        return outcome;
                    }
                }
            }
        }
    }

    fn timeout_outcome(
        &self,
        stall_limit_ms: u64,
        cancelled: &impl Fn() -> bool,
    ) -> Option<RemoteSliceOutcome> {
        if cancelled() {
            Some(RemoteSliceOutcome::Cancelled)
        } else if self.stopped.load(Ordering::Acquire) {
            Some(RemoteSliceOutcome::Failed)
        } else if self.budget.walk_start.elapsed() >= self.budget.time_budget {
            Some(RemoteSliceOutcome::TimeLimit)
        } else if self.tracker.quiet_ms() >= stall_limit_ms {
            Some(RemoteSliceOutcome::Stalled)
        } else {
            None
        }
    }
}

struct WorkerJob {
    input: RemoteSliceInput,
    admitted: mount_lanes::Admitted,
    tracker: ProgressTracker,
    cancel: Arc<AtomicBool>,
    reply: mpsc::SyncSender<RemoteSliceOutput>,
}

#[derive(Clone)]
pub(super) struct ProgressTracker {
    started: Instant,
    last_progress_ms: Arc<AtomicU64>,
}

impl ProgressTracker {
    pub(super) fn new() -> Self {
        Self {
            started: Instant::now(),
            last_progress_ms: Arc::new(AtomicU64::new(0)),
        }
    }

    fn elapsed_ms(&self) -> u64 {
        u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    pub(super) fn quiet_ms(&self) -> u64 {
        self.elapsed_ms()
            .saturating_sub(self.last_progress_ms.load(Ordering::Acquire))
    }

    pub(super) fn beat(&self, progress: &mount_lanes::Progress) {
        self.last_progress_ms
            .store(self.elapsed_ms(), Ordering::Release);
        progress.beat();
    }

    fn record_error(&self, error: &ignore::Error, progress: &mount_lanes::Progress) {
        match error.io_error() {
            Some(io_error) => {
                if let Some(errno) = rustix::io::Errno::from_io_error(io_error)
                    && mount_lanes::Outcome::made_progress(&Err::<(), _>(errno))
                {
                    self.beat(progress);
                }
            }
            None => self.beat(progress),
        }
    }

    fn record_entry_result(
        &self,
        result: Option<&Result<ignore::DirEntry, ignore::Error>>,
        progress: &mount_lanes::Progress,
    ) {
        match result {
            None => self.beat(progress),
            Some(Ok(entry)) => match entry.error() {
                Some(error) => self.record_error(error, progress),
                None => self.beat(progress),
            },
            Some(Err(error)) => self.record_error(error, progress),
        }
    }
}

/// One reusable thread for directory slices on remote/FUSE mounts so a dead server
/// never parks the main index walker indefinitely.
pub(super) struct RemoteSliceWorker {
    requests: mpsc::SyncSender<WorkerJob>,
}

impl RemoteSliceWorker {
    pub(super) fn spawn() -> Option<Self> {
        let (requests, incoming) = mpsc::sync_channel::<WorkerJob>(1);
        std::thread::Builder::new()
            .name("strata-search-remote".into())
            .spawn(move || {
                while let Ok(job) = incoming.recv() {
                    let (reply, output) = read_remote_slice(job);
                    let _ = reply.send(output);
                }
            })
            .ok()?;
        Some(Self { requests })
    }

    pub(super) fn run_slice(
        &self,
        input: RemoteSliceInput,
        admitted: mount_lanes::Admitted,
        budget: RemoteBudget,
        cancelled: impl Fn() -> bool,
    ) -> RemoteSliceOutcome {
        let tracker = ProgressTracker::new();
        let cancel = Arc::new(AtomicBool::new(false));
        let stopped = input.stopped.clone();
        let (reply, answers) = mpsc::sync_channel(1);
        let job = WorkerJob {
            input,
            admitted,
            tracker: tracker.clone(),
            cancel: cancel.clone(),
            reply,
        };
        if self.requests.send(job).is_err() {
            return RemoteSliceOutcome::Failed;
        }
        RemoteWait {
            answers,
            tracker,
            stopped,
            cancel,
            budget,
        }
        .wait(cancelled)
    }
}

fn read_remote_slice(job: WorkerJob) -> (mpsc::SyncSender<RemoteSliceOutput>, RemoteSliceOutput) {
    let WorkerJob {
        input,
        admitted,
        tracker,
        cancel,
        reply,
    } = job;
    #[cfg(test)]
    run_remote_open_hook(&input.path);

    let progress = admitted.progress();
    let mut walker = directory_walker(
        &input.path,
        &input.overrides,
        input.boundaries,
        input.filters,
    )
    .peekable();
    let mut entries = Vec::new();
    let mut seen_entries = 0usize;
    let mut processed_entries = 0usize;
    let mut unreadable = false;
    let mut exhausted = false;

    loop {
        if cancel.load(Ordering::Acquire) {
            break;
        }
        if input.stopped.load(Ordering::Acquire) {
            unreadable = true;
            exhausted = true;
            break;
        }
        if processed_entries >= input.batch_limit {
            let next = walker.peek();
            tracker.record_entry_result(next, progress);
            exhausted = next.is_none();
            break;
        }
        let Some(result) = walker.next() else {
            tracker.beat(progress);
            exhausted = true;
            break;
        };
        tracker.record_entry_result(Some(&result), progress);
        let Ok(entry) = result else {
            unreadable = true;
            continue;
        };
        if entry.depth() == 0 {
            unreadable |= entry.error().is_some();
            continue;
        }
        seen_entries += 1;
        if seen_entries <= input.skipped_entries {
            continue;
        }
        processed_entries += 1;
        collect_remote_entry(
            entry,
            &input.exclusions,
            progress,
            &mut entries,
            &mut unreadable,
        );
    }

    (
        reply,
        RemoteSliceOutput {
            entries,
            processed_entries,
            unreadable,
            exhausted,
            admitted,
        },
    )
}

fn collect_remote_entry(
    entry: ignore::DirEntry,
    exclusions: &SearchExclusions,
    progress: &mount_lanes::Progress,
    entries: &mut Vec<RemoteEntry>,
    unreadable: &mut bool,
) {
    let has_error = entry.error().is_some();
    let file_type = entry.file_type();
    let is_directory = file_type.is_some_and(|kind| kind.is_dir());
    let name = entry.file_name().to_string_lossy();
    if exclusions.is_excluded(entry.path(), &name, is_directory) {
        *unreadable |= has_error;
        return;
    }
    let (kind, mode) =
        entry_kind_and_mode(entry.path(), file_type, || entry.metadata().ok(), progress);
    let mode = if is_directory {
        MetadataValue::Unknown
    } else {
        mode
    };
    entries.push(RemoteEntry {
        path: entry.into_path(),
        is_directory,
        kind,
        mode,
        has_error,
    });
}

#[cfg(test)]
type RemoteOpenHook = Arc<dyn Fn(&Path) + Send + Sync>;

#[cfg(test)]
static REMOTE_OPEN_HOOK: std::sync::Mutex<Option<RemoteOpenHook>> = std::sync::Mutex::new(None);

#[cfg(test)]
pub(super) fn set_remote_open_hook_for_isolated_test(hook: Option<RemoteOpenHook>) {
    assert!(
        std::env::var_os("STRATA_ISOLATED_TEST").is_some(),
        "the remote search open hook needs an isolated test process"
    );
    *REMOTE_OPEN_HOOK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = hook;
}

#[cfg(test)]
fn run_remote_open_hook(path: &Path) {
    let hook = REMOTE_OPEN_HOOK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    if let Some(hook) = hook {
        hook(path);
    }
}
