// SPDX-License-Identifier: MIT
//! GIO/GVfs search roots, walked one directory at a time on the index thread.

use std::{
    collections::{HashSet, VecDeque},
    path::PathBuf,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use gio::prelude::*;

use super::{
    SearchCoverage, SearchExclusions, SearchItem, SharedIndex, TraversalBudget,
    mount_lane::{ProgressTracker, REMOTE_POLL_INTERVAL},
    walk::{Halt, PathAdmission, admit_path, append_index_items, publish_pending},
};
use crate::{
    adapters::{info_is_hidden, location_for_file, mount_lanes},
    model::{EntryKind, MetadataValue},
    services::sanitize_uri_credentials,
};

const LIST_ATTRIBUTES: &str = "standard::name,standard::type,standard::is-hidden,unix::mode";

/// Longer than a slow network round trip; the mount lane's 2 s watchdog is not.
/// Bounds an unresponsive mount even when the time budget is unlimited.
const STALL_TIMEOUT: Duration = Duration::from_secs(30);

pub(super) fn walk_remote(mut walk: RemoteWalk<'_>, roots: Vec<PathBuf>) {
    for root in super::unique_roots(roots) {
        match walk.walk_root(root) {
            Ok(()) => {}
            Err(Halt::Cancelled) => return,
            Err(Halt::Limit) => break,
        }
    }
    walk.finish();
}

/// A directory to list, with its decoded path below the root and its depth.
struct RemoteTask {
    path: PathBuf,
    display: String,
    depth: usize,
}

/// State shared with one root's watcher thread.
struct RootRun {
    cancellable: gio::Cancellable,
    /// The watcher cancelled because the mount went quiet.
    stalled: AtomicBool,
    finished: AtomicBool,
    current: Mutex<Option<ProgressTracker>>,
}

impl RootRun {
    fn new() -> Self {
        Self {
            cancellable: gio::Cancellable::new(),
            stalled: AtomicBool::new(false),
            finished: AtomicBool::new(false),
            current: Mutex::new(None),
        }
    }

    fn track(&self, listing: Option<ProgressTracker>) {
        *self
            .current
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = listing;
    }

    fn stalled_listing(&self) -> bool {
        let stall_ms = u64::try_from(STALL_TIMEOUT.as_millis()).unwrap_or(u64::MAX);
        self.current
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .is_some_and(|tracker| tracker.quiet_ms() >= stall_ms)
    }

    /// Cancels the root's GIO calls once the index drops the walk, the time budget ends, or a
    /// listing stalls.
    fn watch(&self, index: &SharedIndex, walk_start: Instant, time_budget: Duration) {
        loop {
            std::thread::sleep(REMOTE_POLL_INTERVAL);
            if self.finished.load(Ordering::Acquire) {
                return;
            }
            if index.indexing_cancelled() || walk_start.elapsed() >= time_budget {
                break;
            }
            if self.stalled_listing() {
                self.stalled.store(true, Ordering::Release);
                break;
            }
        }
        self.cancellable.cancel();
    }
}

struct Root<'r> {
    run: &'r RootRun,
    admitted: &'r mount_lanes::Admitted,
    overrides: &'r ignore::overrides::Override,
}

struct Listing<'r> {
    task: &'r RemoteTask,
    root: &'r Root<'r>,
    tracker: ProgressTracker,
    enumerator: gio::FileEnumerator,
}

impl<'r> Listing<'r> {
    fn open(task: &'r RemoteTask, root: &'r Root<'r>, tracker: ProgressTracker) -> Option<Self> {
        // As the local walker: a link is listed, never entered, so a loop cannot refill the index.
        let enumerator = gio::File::for_uri(&task.path.to_string_lossy())
            .enumerate_children(
                LIST_ATTRIBUTES,
                gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS,
                Some(&root.run.cancellable),
            )
            .ok()?;
        let listing = Self {
            task,
            root,
            tracker,
            enumerator,
        };
        listing.beat();
        Some(listing)
    }

    fn beat(&self) {
        self.tracker.beat(self.root.admitted.progress());
    }
}

enum DirOutcome {
    Done,
    RootFailed,
    Halt(Halt),
}

struct Found {
    path: PathBuf,
    name: String,
    kind: EntryKind,
    mode: MetadataValue<u32>,
}

impl Found {
    fn is_directory(&self) -> bool {
        self.kind == EntryKind::Directory
    }
}

pub(super) struct RemoteWalk<'a> {
    index: &'a SharedIndex,
    show_hidden: bool,
    budget: TraversalBudget,
    exclusions: SearchExclusions,
    indexed_paths: HashSet<PathBuf>,
    indexed_entries: usize,
    pending_items: Vec<SearchItem>,
    coverage: SearchCoverage,
    last_publish: Instant,
    walk_start: Instant,
}

impl<'a> RemoteWalk<'a> {
    pub(super) fn new(
        index: &'a SharedIndex,
        show_hidden: bool,
        budget: TraversalBudget,
        exclusions: SearchExclusions,
    ) -> Self {
        Self {
            index,
            show_hidden,
            budget: TraversalBudget {
                max_pending_directories: budget.max_pending_directories.max(1),
                ..budget
            },
            exclusions,
            indexed_paths: HashSet::new(),
            indexed_entries: 0,
            pending_items: Vec::with_capacity(256),
            coverage: SearchCoverage::default(),
            last_publish: Instant::now(),
            walk_start: Instant::now(),
        }
    }

    /// Walks one root, holding its lane ticket until it returns.
    fn walk_root(&mut self, root: PathBuf) -> Result<(), Halt> {
        let name = root.file_name().unwrap_or_default().to_string_lossy();
        if self.exclusions.is_excluded(&root, &name, true) {
            return Ok(());
        }
        let authority = mount_lanes::authority(&root.to_string_lossy());
        let Ok(admitted) = mount_lanes::admit_remote(authority, mount_lanes::Class::Interactive)
        else {
            self.coverage.remote_unavailable = true;
            return Ok(());
        };
        let overrides = self.index.walk_overrides(&root);
        let mut queue = VecDeque::from([RemoteTask {
            path: root,
            display: String::new(),
            depth: 0,
        }]);
        let run = RootRun::new();
        let listed = Root {
            run: &run,
            admitted: &admitted,
            overrides: &overrides,
        };
        let (index, walk_start, time_budget) =
            (self.index, self.walk_start, self.budget.time_budget);
        std::thread::scope(|scope| {
            scope.spawn(|| run.watch(index, walk_start, time_budget));
            let result = self.drain_root(&listed, &mut queue);
            run.finished.store(true, Ordering::Release);
            result
        })
    }

    fn check_budget(&mut self) -> Result<(), Halt> {
        if self.index.indexing_cancelled() {
            return Err(Halt::Cancelled);
        }
        if self.walk_start.elapsed() >= self.budget.time_budget {
            self.coverage.time_limit = true;
            return Err(Halt::Limit);
        }
        Ok(())
    }

    fn drain_root(
        &mut self,
        root: &Root<'_>,
        queue: &mut VecDeque<RemoteTask>,
    ) -> Result<(), Halt> {
        while let Some(task) = queue.pop_front() {
            self.check_budget()?;
            match self.visit(&task, root, queue) {
                DirOutcome::Done => {}
                DirOutcome::RootFailed => return Ok(()),
                DirOutcome::Halt(halt) => return Err(halt),
            }
        }
        Ok(())
    }

    fn visit(
        &mut self,
        task: &RemoteTask,
        root: &Root<'_>,
        queue: &mut VecDeque<RemoteTask>,
    ) -> DirOutcome {
        let tracker = ProgressTracker::new();
        root.run.track(Some(tracker.clone()));
        let outcome = match Listing::open(task, root, tracker) {
            Some(listing) => self.list(&listing, queue),
            None => self.failure(task.depth, root.run),
        };
        root.run.track(None);
        outcome
    }

    fn list(&mut self, listing: &Listing<'_>, queue: &mut VecDeque<RemoteTask>) -> DirOutcome {
        let outcome = loop {
            if let Some(outcome) = self.step(listing, queue) {
                break outcome;
            }
        };
        listing.beat();
        // Close through the shared cancellable so the watcher can unblock a hung mount.
        let _ = listing
            .enumerator
            .close(Some(&listing.root.run.cancellable));
        outcome
    }

    /// Reads the listing's next entry; `Some` once the listing is over.
    fn step(
        &mut self,
        listing: &Listing<'_>,
        queue: &mut VecDeque<RemoteTask>,
    ) -> Option<DirOutcome> {
        if let Err(halt) = self.check_budget() {
            return Some(DirOutcome::Halt(halt));
        }
        let run = listing.root.run;
        match listing.enumerator.next_file(Some(&run.cancellable)) {
            Ok(None) => Some(DirOutcome::Done),
            Ok(Some(info)) => {
                listing.beat();
                self.process(listing, &info, queue)
                    .err()
                    .map(DirOutcome::Halt)
            }
            Err(_) => Some(self.failure(listing.task.depth, run)),
        }
    }

    /// Records a failed GIO call and how the walk continues.
    fn failure(&mut self, depth: usize, run: &RootRun) -> DirOutcome {
        if let Err(halt) = self.check_budget() {
            return DirOutcome::Halt(halt);
        }
        if depth == 0 {
            self.coverage.remote_unavailable = true;
        } else {
            self.coverage.unreadable = true;
        }
        match (run.stalled.load(Ordering::Acquire), depth) {
            // A stalled mount keeps what was indexed; reopening the search retries.
            (true, _) => DirOutcome::Halt(Halt::Limit),
            (false, 0) => DirOutcome::RootFailed,
            (false, _) => DirOutcome::Done,
        }
    }

    /// The entry `info` describes, unless it is hidden, excluded, or past the depth limit.
    fn found(&mut self, listing: &Listing<'_>, info: &gio::FileInfo) -> Option<Found> {
        let name = info.name().to_string_lossy().into_owned();
        let hidden = info_is_hidden(info) || name.starts_with('.');
        if hidden && !self.show_hidden {
            return None;
        }
        let kind = entry_kind(info.file_type());
        let is_directory = kind == EntryKind::Directory;
        let path = child_uri_path(&listing.enumerator.child(info));
        let ignored = listing
            .root
            .overrides
            .matched(&path, is_directory)
            .is_ignore();
        if ignored || self.exclusions.is_excluded(&path, &name, is_directory) {
            return None;
        }
        if listing.task.depth >= self.budget.max_depth {
            self.coverage.depth_limit = true;
            return None;
        }
        Some(Found {
            path,
            name,
            kind,
            mode: file_mode(info, is_directory),
        })
    }

    fn process(
        &mut self,
        listing: &Listing<'_>,
        info: &gio::FileInfo,
        queue: &mut VecDeque<RemoteTask>,
    ) -> Result<(), Halt> {
        let Some(found) = self.found(listing, info) else {
            return Ok(());
        };
        match admit_path(
            &mut self.indexed_paths,
            &found.path,
            self.budget.max_entries,
        ) {
            PathAdmission::Duplicate => return Ok(()),
            PathAdmission::EntryLimit => {
                self.coverage.entry_limit = true;
                return Err(Halt::Limit);
            }
            PathAdmission::Unique => {}
        }
        let task = listing.task;
        let display = match task.display.is_empty() {
            true => found.name.clone(),
            false => format!("{}/{}", task.display, found.name),
        };
        if found.is_directory() {
            self.queue_folder(
                queue,
                RemoteTask {
                    path: found.path.clone(),
                    display: display.clone(),
                    depth: task.depth + 1,
                },
            );
        }
        self.pending_items.push(SearchItem::from_remote(
            found.path, &display, found.kind, found.mode,
        ));
        self.indexed_entries += 1;
        publish_pending(
            self.index,
            &mut self.pending_items,
            self.coverage,
            &mut self.last_publish,
        );
        Ok(())
    }

    fn queue_folder(&mut self, queue: &mut VecDeque<RemoteTask>, folder: RemoteTask) {
        if queue.len() < self.budget.max_pending_directories {
            queue.push_back(folder);
        } else {
            self.coverage.directory_limit = true;
        }
    }

    fn finish(mut self) {
        append_index_items(self.index, &mut self.pending_items, false, self.coverage);
        let elapsed_ms = self.walk_start.elapsed().as_millis() as u64;
        if self.coverage.is_partial() {
            tracing::warn!(
                entries = self.indexed_entries,
                elapsed_ms,
                coverage = ?self.coverage,
                "search index partial"
            );
        } else {
            tracing::info!(
                entries = self.indexed_entries,
                elapsed_ms,
                "search index built"
            );
        }
        self.index.broadcast_change();
    }
}

fn entry_kind(file_type: gio::FileType) -> EntryKind {
    match file_type {
        gio::FileType::Directory => EntryKind::Directory,
        gio::FileType::Regular => EntryKind::File,
        gio::FileType::SymbolicLink => EntryKind::SymbolicLink,
        _ => EntryKind::Other,
    }
}

fn file_mode(info: &gio::FileInfo, is_directory: bool) -> MetadataValue<u32> {
    match is_directory || !info.has_attribute("unix::mode") {
        true => MetadataValue::Unknown,
        false => MetadataValue::Known(info.attribute_uint32("unix::mode")),
    }
}

/// The child's URI, sanitized so no credentials reach results or logs.
fn child_uri_path(child: &gio::File) -> PathBuf {
    let uri = child.uri();
    location_for_file(child)
        .and_then(|location| location.uri_value().map(str::to_owned))
        .or_else(|| sanitize_uri_credentials(&uri).ok().map(|(uri, _)| uri))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(uri.as_str()))
}
