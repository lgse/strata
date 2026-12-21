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
    adapters::{location_for_file, mount_lanes},
    model::{EntryKind, MetadataValue},
    services::sanitize_uri_credentials,
};

const LIST_ATTRIBUTES: &str = "standard::name,standard::type,standard::is-hidden,unix::mode";

/// Longer than a slow network round trip; the mount lane's 2 s watchdog is not.
/// Bounds an unresponsive mount even when the time budget is unlimited.
const STALL_TIMEOUT: Duration = Duration::from_secs(30);

pub(super) fn walk_remote(
    index: &SharedIndex,
    roots: Vec<PathBuf>,
    show_hidden: bool,
    budget: TraversalBudget,
    exclusions: SearchExclusions,
) {
    let mut walk = RemoteWalk::new(index, show_hidden, budget, exclusions);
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
    /// The listing in progress, if any.
    current: Mutex<Option<ProgressTracker>>,
}

enum DirOutcome {
    Done,
    /// The root failed; stop walking it.
    RootFailed,
    Halt(Halt),
}

struct RemoteWalk<'a> {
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
    fn new(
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
        let uri = root.to_string_lossy().into_owned();
        let admitted = match mount_lanes::admit_remote(
            mount_lanes::authority(&uri),
            mount_lanes::Class::Interactive,
        ) {
            Ok(admitted) => admitted,
            Err(_) => {
                self.coverage.remote_unavailable = true;
                return Ok(());
            }
        };
        let overrides = self.index.walk_overrides(&root);
        let mut queue = VecDeque::from([RemoteTask {
            path: root,
            display: String::new(),
            depth: 0,
        }]);
        let run = RootRun {
            cancellable: gio::Cancellable::new(),
            stalled: AtomicBool::new(false),
            current: Mutex::new(None),
        };
        let finished = AtomicBool::new(false);
        let index = self.index;
        let walk_start = self.walk_start;
        let time_budget = self.budget.time_budget;
        let stall_ms = u64::try_from(STALL_TIMEOUT.as_millis()).unwrap_or(u64::MAX);

        std::thread::scope(|scope| {
            scope.spawn(|| {
                loop {
                    std::thread::sleep(REMOTE_POLL_INTERVAL);
                    if finished.load(Ordering::Acquire) {
                        break;
                    }
                    if index.indexing_cancelled() || walk_start.elapsed() >= time_budget {
                        run.cancellable.cancel();
                        break;
                    }
                    let tracker = run
                        .current
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .clone();
                    if tracker.is_some_and(|tracker| tracker.quiet_ms() >= stall_ms) {
                        run.stalled.store(true, Ordering::Release);
                        run.cancellable.cancel();
                        break;
                    }
                }
            });
            let result = self.drain_root(&mut queue, &run, &overrides, &admitted);
            finished.store(true, Ordering::Release);
            result
        })
    }

    fn drain_root(
        &mut self,
        queue: &mut VecDeque<RemoteTask>,
        run: &RootRun,
        overrides: &ignore::overrides::Override,
        admitted: &mount_lanes::Admitted,
    ) -> Result<(), Halt> {
        while let Some(task) = queue.pop_front() {
            if self.index.indexing_cancelled() {
                return Err(Halt::Cancelled);
            }
            if self.walk_start.elapsed() >= self.budget.time_budget {
                self.coverage.time_limit = true;
                return Err(Halt::Limit);
            }
            let tracker = ProgressTracker::new();
            *run.current
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(tracker.clone());
            let outcome = self.visit(&task, run, &tracker, overrides, admitted, queue);
            *run.current
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
            match outcome {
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
        run: &RootRun,
        tracker: &ProgressTracker,
        overrides: &ignore::overrides::Override,
        admitted: &mount_lanes::Admitted,
        queue: &mut VecDeque<RemoteTask>,
    ) -> DirOutcome {
        let progress = admitted.progress();
        let file = gio::File::for_uri(&task.path.to_string_lossy());
        // As the local walker: a link is listed, never entered, so a loop cannot refill the index.
        let enumerator = match file.enumerate_children(
            LIST_ATTRIBUTES,
            gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS,
            Some(&run.cancellable),
        ) {
            Ok(enumerator) => {
                tracker.beat(progress);
                enumerator
            }
            Err(_) => return self.failure(task.depth, run),
        };
        let outcome = loop {
            if self.index.indexing_cancelled() {
                break DirOutcome::Halt(Halt::Cancelled);
            }
            if self.walk_start.elapsed() >= self.budget.time_budget {
                self.coverage.time_limit = true;
                break DirOutcome::Halt(Halt::Limit);
            }
            match enumerator.next_file(Some(&run.cancellable)) {
                Ok(None) => break DirOutcome::Done,
                Ok(Some(info)) => {
                    tracker.beat(progress);
                    if let Err(halt) = self.process(task, &info, &enumerator, overrides, queue) {
                        break DirOutcome::Halt(halt);
                    }
                }
                Err(_) => break self.failure(task.depth, run),
            }
        };
        tracker.beat(progress);
        // Close through the shared cancellable so the watcher can unblock a hung mount.
        let _ = enumerator.close(Some(&run.cancellable));
        outcome
    }

    /// Records a failed GIO call and how the walk continues.
    fn failure(&mut self, depth: usize, run: &RootRun) -> DirOutcome {
        if self.index.indexing_cancelled() {
            return DirOutcome::Halt(Halt::Cancelled);
        }
        if self.walk_start.elapsed() >= self.budget.time_budget {
            self.coverage.time_limit = true;
            return DirOutcome::Halt(Halt::Limit);
        }
        if run.stalled.load(Ordering::Acquire) {
            // A stalled mount keeps what was indexed; reopening the search retries.
            if depth == 0 {
                self.coverage.remote_unavailable = true;
            } else {
                self.coverage.unreadable = true;
            }
            return DirOutcome::Halt(Halt::Limit);
        }
        if depth == 0 {
            self.coverage.remote_unavailable = true;
            DirOutcome::RootFailed
        } else {
            self.coverage.unreadable = true;
            DirOutcome::Done
        }
    }

    fn process(
        &mut self,
        task: &RemoteTask,
        info: &gio::FileInfo,
        enumerator: &gio::FileEnumerator,
        overrides: &ignore::overrides::Override,
        queue: &mut VecDeque<RemoteTask>,
    ) -> Result<(), Halt> {
        let name = info.name();
        let name = name.to_string_lossy();
        if (info.is_hidden() || name.starts_with('.')) && !self.show_hidden {
            return Ok(());
        }
        let file_type = info.file_type();
        let is_directory = file_type == gio::FileType::Directory;
        let child_path = child_uri_path(&enumerator.child(info));
        if self
            .exclusions
            .is_excluded(&child_path, &name, is_directory)
            || overrides.matched(&child_path, is_directory).is_ignore()
        {
            return Ok(());
        }
        if task.depth >= self.budget.max_depth {
            self.coverage.depth_limit = true;
            return Ok(());
        }
        match admit_path(
            &mut self.indexed_paths,
            &child_path,
            self.budget.max_entries,
        ) {
            PathAdmission::Duplicate => return Ok(()),
            PathAdmission::EntryLimit => {
                self.coverage.entry_limit = true;
                return Err(Halt::Limit);
            }
            PathAdmission::Unique => {}
        }
        let kind = match file_type {
            gio::FileType::Directory => EntryKind::Directory,
            gio::FileType::Regular => EntryKind::File,
            gio::FileType::SymbolicLink => EntryKind::SymbolicLink,
            _ => EntryKind::Other,
        };
        let mode = if is_directory || !info.has_attribute("unix::mode") {
            MetadataValue::Unknown
        } else {
            MetadataValue::Known(info.attribute_uint32("unix::mode"))
        };
        let display = if task.display.is_empty() {
            name.to_string()
        } else {
            format!("{}/{}", task.display, name)
        };
        if is_directory {
            let child = RemoteTask {
                path: child_path.clone(),
                display: display.clone(),
                depth: task.depth + 1,
            };
            if queue.len() < self.budget.max_pending_directories {
                queue.push_back(child);
            } else {
                self.coverage.directory_limit = true;
            }
        }
        self.pending_items.push(SearchItem::from_remote(
            child_path,
            &display,
            is_directory,
            kind,
            mode,
        ));
        self.indexed_entries += 1;
        self.publish();
        Ok(())
    }

    fn publish(&mut self) {
        publish_pending(
            self.index,
            &mut self.pending_items,
            self.coverage,
            &mut self.last_publish,
        );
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

/// The child's URI, sanitized so no credentials reach results or logs.
fn child_uri_path(child: &gio::File) -> PathBuf {
    let uri = child.uri();
    location_for_file(child)
        .and_then(|location| location.uri_value().map(str::to_owned))
        .or_else(|| sanitize_uri_credentials(&uri).ok().map(|(uri, _)| uri))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(uri.as_str()))
}
