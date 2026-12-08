// SPDX-License-Identifier: MIT

//! Generic, Git-agnostic directory-based filesystem watcher for annotation scopes.
//!
//! Watches parent directories (never individual files that break across atomic renames),
//! filters incoming `notify` events against caller-supplied `match_paths`, debounces
//! bursts, enforces hard inotify caps (`16` active scope roots LRU, `256` recursive
//! subdirectories per root), and degrades gracefully with a single warning on cap or `ENOSPC`.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, PoisonError, RwLock};
use std::time::{Duration, Instant};

use notify::event::ModifyKind;
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};

use crate::error::LuauError;

/// Default burst debounce window for scope invalidation events (150ms).
pub const DEFAULT_SCOPE_DEBOUNCE: Duration = Duration::from_millis(150);
/// Hard upper bound on simultaneously watched scope roots (LRU-evicted beyond this).
pub const MAX_WATCHED_SCOPE_ROOTS: usize = 16;
/// Default maximum number of recursive subdirectories watched per scope root.
pub const DEFAULT_MAX_RECURSIVE_DIRS: usize = 256;

const MAX_DEBOUNCE_LATENCY: Duration = Duration::from_millis(500);

/// Caller-supplied, domain-agnostic specification describing what directories and paths
/// invalidate a single annotation `scope_root`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScopeWatchSpec {
    /// Canonical scope root identifier echoed back on invalidation.
    pub scope_root: PathBuf,
    /// Directories watched non-recursively (catches atomic file renames inside each dir).
    pub non_recursive_dirs: Vec<PathBuf>,
    /// Directory trees walked breadth-first up to `max_recursive_dirs` (catches nested subdirs).
    pub recursive_dirs: Vec<PathBuf>,
    /// File or directory prefixes whose changes invalidate `scope_root`.
    pub match_paths: Vec<PathBuf>,
    /// Hard cap on watched directories inside `recursive_dirs` for this scope (`0` = default 256).
    pub max_recursive_dirs: usize,
}

impl ScopeWatchSpec {
    fn effective_max_recursive_dirs(&self) -> usize {
        if self.max_recursive_dirs == 0 {
            DEFAULT_MAX_RECURSIVE_DIRS
        } else {
            self.max_recursive_dirs
        }
    }
}

#[derive(Clone, Debug)]
struct ScopeMatcher {
    match_paths: Vec<PathBuf>,
    recursive_dirs: Vec<PathBuf>,
}

struct RawScopeSignal {
    scope_root: PathBuf,
    dirty: bool,
    new_recursive_dir: Option<PathBuf>,
}

struct ActiveScope {
    spec: ScopeWatchSpec,
    watched_non_recursive: HashSet<PathBuf>,
    watched_recursive: HashSet<PathBuf>,
    last_touch: u64,
}

struct PendingDirty {
    first_seen: Instant,
    last_seen: Instant,
}

/// Generic debounced `notify` watcher managing bounded annotation scope roots.
pub struct ScopeWatcher {
    watcher: RecommendedWatcher,
    raw_rx: Receiver<RawScopeSignal>,
    matchers: Arc<RwLock<HashMap<PathBuf, ScopeMatcher>>>,
    scopes: HashMap<PathBuf, ActiveScope>,
    dir_refcounts: HashMap<PathBuf, usize>,
    pending: HashMap<PathBuf, PendingDirty>,
    debounce: Duration,
    max_scope_roots: usize,
    touch_seq: u64,
    degraded: bool,
    warned_root_cap: bool,
    warned_recursive_cap: bool,
    warned_watch_error: bool,
}

impl ScopeWatcher {
    /// Creates a [`ScopeWatcher`] with default 150ms debounce and 16-root LRU cap.
    pub fn new(wake: Option<Arc<dyn Fn() + Send + Sync>>) -> Result<Self, LuauError> {
        Self::with_config(DEFAULT_SCOPE_DEBOUNCE, MAX_WATCHED_SCOPE_ROOTS, wake)
    }

    /// Creates a [`ScopeWatcher`] with explicit debounce duration, max scope roots, and waker.
    pub fn with_config(
        debounce: Duration,
        max_scope_roots: usize,
        wake: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> Result<Self, LuauError> {
        let (raw_tx, raw_rx) = mpsc::channel();
        let matchers: Arc<RwLock<HashMap<PathBuf, ScopeMatcher>>> =
            Arc::new(RwLock::new(HashMap::new()));
        let matchers_cb = Arc::clone(&matchers);

        let watcher = notify::recommended_watcher(move |res: notify::Result<Event>| {
            let Ok(event) = res else {
                return;
            };
            handle_notify_event(&event, &matchers_cb, &raw_tx, wake.as_deref());
        })
        .map_err(|e| LuauError::Watcher(e.to_string()))?;

        Ok(Self {
            watcher,
            raw_rx,
            matchers,
            scopes: HashMap::new(),
            dir_refcounts: HashMap::new(),
            pending: HashMap::new(),
            debounce,
            max_scope_roots: max_scope_roots.max(1),
            touch_seq: 0,
            degraded: false,
            warned_root_cap: false,
            warned_recursive_cap: false,
            warned_watch_error: false,
        })
    }

    /// Synchronizes active watches to match `specs`, unwatching any scope roots no longer needed.
    pub fn sync_scopes(&mut self, specs: Vec<ScopeWatchSpec>) {
        let desired_roots: HashSet<PathBuf> = specs.iter().map(|s| s.scope_root.clone()).collect();
        let to_remove: Vec<PathBuf> = self
            .scopes
            .keys()
            .filter(|root| !desired_roots.contains(*root))
            .cloned()
            .collect();
        for root in to_remove {
            self.unwatch_scope(&root);
        }
        for spec in specs {
            self.watch_scope(spec);
        }
    }

    /// Registers or updates watches for a single [`ScopeWatchSpec`].
    pub fn watch_scope(&mut self, spec: ScopeWatchSpec) {
        self.touch_seq = self.touch_seq.saturating_add(1);
        let touch = self.touch_seq;

        if let Some(existing) = self.scopes.get_mut(&spec.scope_root) {
            if existing.spec == spec {
                existing.last_touch = touch;
                return;
            }
            let root = spec.scope_root.clone();
            self.unwatch_scope(&root);
        }

        if self.scopes.len() >= self.max_scope_roots {
            self.evict_lru_scope();
        }

        let scope_root = spec.scope_root.clone();
        let mut watched_non_recursive = HashSet::new();
        for dir in &spec.non_recursive_dirs {
            if !watched_non_recursive.contains(dir) && dir.is_dir() && self.acquire_dir_watch(dir) {
                watched_non_recursive.insert(dir.clone());
            }
        }

        let max_rec = spec.effective_max_recursive_dirs();
        let mut watched_recursive = HashSet::new();
        let rec_dirs = collect_bounded_subdirs(&spec.recursive_dirs, max_rec);
        if rec_dirs.truncated {
            self.note_recursive_cap(&scope_root, max_rec);
        }
        for dir in rec_dirs.dirs {
            if !watched_recursive.contains(&dir) && self.acquire_dir_watch(&dir) {
                watched_recursive.insert(dir);
            }
        }

        let matcher = ScopeMatcher {
            match_paths: spec.match_paths.clone(),
            recursive_dirs: spec.recursive_dirs.clone(),
        };
        {
            let mut guard = self
                .matchers
                .write()
                .unwrap_or_else(PoisonError::into_inner);
            guard.insert(scope_root.clone(), matcher);
        }

        self.scopes.insert(
            scope_root,
            ActiveScope {
                spec,
                watched_non_recursive,
                watched_recursive,
                last_touch: touch,
            },
        );
    }

    /// Immediately unwatches `scope_root` and releases any unshared OS watches.
    pub fn unwatch_scope(&mut self, scope_root: &Path) {
        self.pending.remove(scope_root);
        {
            let mut guard = self
                .matchers
                .write()
                .unwrap_or_else(PoisonError::into_inner);
            guard.remove(scope_root);
        }
        let Some(scope) = self.scopes.remove(scope_root) else {
            return;
        };
        for dir in scope
            .watched_non_recursive
            .into_iter()
            .chain(scope.watched_recursive)
        {
            self.release_dir_watch(&dir);
        }
    }

    /// Drops all active scope watches and pending notifications.
    pub fn clear(&mut self) {
        let roots: Vec<PathBuf> = self.scopes.keys().cloned().collect();
        for root in roots {
            self.unwatch_scope(&root);
        }
        self.pending.clear();
    }

    /// Returns the number of currently watched scope roots.
    #[must_use]
    pub fn active_scope_count(&self) -> usize {
        self.scopes.len()
    }

    /// Returns `true` if `scope_root` is currently watched.
    #[must_use]
    pub fn is_watching(&self, scope_root: &Path) -> bool {
        self.scopes.contains_key(scope_root)
    }

    /// Returns `true` if a watch cap or OS watch limit (`ENOSPC`) was encountered.
    #[must_use]
    pub fn is_degraded(&self) -> bool {
        self.degraded
    }

    /// Ingests newly arrived raw events and returns scope roots whose debounce window elapsed.
    #[must_use]
    pub fn drain_ready(&mut self) -> Vec<PathBuf> {
        self.drain_ready_at(Instant::now())
    }

    /// Ingests raw events and returns the remaining wait until the next debounced scope is ready.
    #[must_use]
    pub fn next_debounce_wait(&mut self) -> Option<Duration> {
        let now = Instant::now();
        self.ingest_raw_signals(now);
        let max_wait = self.debounce.max(MAX_DEBOUNCE_LATENCY);
        self.pending
            .values()
            .map(|p| {
                let quiet_rem = self
                    .debounce
                    .saturating_sub(now.saturating_duration_since(p.last_seen));
                let cap_rem = max_wait.saturating_sub(now.saturating_duration_since(p.first_seen));
                quiet_rem.min(cap_rem)
            })
            .min()
    }

    fn drain_ready_at(&mut self, now: Instant) -> Vec<PathBuf> {
        self.ingest_raw_signals(now);
        let max_wait = self.debounce.max(MAX_DEBOUNCE_LATENCY);
        let mut ready = Vec::new();
        self.pending.retain(|root, pending| {
            let quiet_done = now.saturating_duration_since(pending.last_seen) >= self.debounce;
            let cap_done = now.saturating_duration_since(pending.first_seen) >= max_wait;
            if quiet_done || cap_done {
                ready.push(root.clone());
                false
            } else {
                true
            }
        });
        ready.sort();
        ready
    }

    fn ingest_raw_signals(&mut self, now: Instant) {
        let mut new_dirs: Vec<(PathBuf, PathBuf)> = Vec::new();
        while let Ok(sig) = self.raw_rx.try_recv() {
            if !self.scopes.contains_key(&sig.scope_root) {
                continue;
            }
            if let Some(dir) = sig.new_recursive_dir {
                new_dirs.push((sig.scope_root.clone(), dir));
            }
            if sig.dirty {
                self.pending
                    .entry(sig.scope_root)
                    .and_modify(|p| p.last_seen = now)
                    .or_insert(PendingDirty {
                        first_seen: now,
                        last_seen: now,
                    });
            }
        }
        for (scope_root, dir) in new_dirs {
            self.watch_dynamic_subdir(&scope_root, &dir);
        }
    }

    fn watch_dynamic_subdir(&mut self, scope_root: &Path, dir: &Path) {
        let Some((already_watched, current_count, max_rec)) =
            self.scopes.get(scope_root).map(|s| {
                (
                    s.watched_recursive.contains(dir),
                    s.watched_recursive.len(),
                    s.spec.effective_max_recursive_dirs(),
                )
            })
        else {
            return;
        };
        if already_watched || !dir.is_dir() {
            return;
        }
        let remaining = max_rec.saturating_sub(current_count);
        if remaining == 0 {
            self.note_recursive_cap(scope_root, max_rec);
            return;
        }
        let collected = collect_bounded_subdirs(&[dir.to_path_buf()], remaining);
        if collected.truncated {
            self.note_recursive_cap(scope_root, max_rec);
        }
        let mut added = Vec::new();
        for sub in collected.dirs {
            let needs_watch = self
                .scopes
                .get(scope_root)
                .is_some_and(|s| !s.watched_recursive.contains(&sub));
            if needs_watch && self.acquire_dir_watch(&sub) {
                added.push(sub);
            }
        }
        if let Some(scope) = self.scopes.get_mut(scope_root) {
            scope.watched_recursive.extend(added);
        }
    }

    fn evict_lru_scope(&mut self) {
        let Some(oldest) = self
            .scopes
            .iter()
            .min_by_key(|(_, scope)| scope.last_touch)
            .map(|(root, _)| root.clone())
        else {
            return;
        };
        self.degraded = true;
        if !self.warned_root_cap {
            self.warned_root_cap = true;
            tracing::warn!(
                max_scope_roots = self.max_scope_roots,
                evicted = %oldest.display(),
                "annotation scope watcher reached active root cap; evicting LRU root"
            );
        }
        self.unwatch_scope(&oldest);
    }

    fn note_recursive_cap(&mut self, scope_root: &Path, max_rec: usize) {
        self.degraded = true;
        if !self.warned_recursive_cap {
            self.warned_recursive_cap = true;
            tracing::warn!(
                scope_root = %scope_root.display(),
                max_recursive_dirs = max_rec,
                "annotation scope watcher reached recursive subdirectory cap; degrading gracefully"
            );
        }
    }

    fn acquire_dir_watch(&mut self, dir: &Path) -> bool {
        if let Some(count) = self.dir_refcounts.get_mut(dir) {
            *count += 1;
            return true;
        }
        match self.watcher.watch(dir, RecursiveMode::NonRecursive) {
            Ok(()) => {
                self.dir_refcounts.insert(dir.to_path_buf(), 1);
                true
            }
            Err(err) => {
                self.degraded = true;
                if !self.warned_watch_error {
                    self.warned_watch_error = true;
                    tracing::warn!(
                        dir = %dir.display(),
                        error = %err,
                        "annotation scope watcher failed to add OS watch (e.g. ENOSPC); degrading gracefully"
                    );
                }
                false
            }
        }
    }

    fn release_dir_watch(&mut self, dir: &Path) {
        let Some(count) = self.dir_refcounts.get_mut(dir) else {
            return;
        };
        if *count > 1 {
            *count -= 1;
            return;
        }
        self.dir_refcounts.remove(dir);
        let _ = self.watcher.unwatch(dir);
    }
}

struct BoundedDirs {
    dirs: Vec<PathBuf>,
    truncated: bool,
}

fn collect_bounded_subdirs(roots: &[PathBuf], limit: usize) -> BoundedDirs {
    let mut dirs = Vec::new();
    let mut visited = HashSet::new();
    let mut queue = VecDeque::new();
    let mut truncated = false;

    for root in roots {
        if root.is_dir() && visited.insert(root.clone()) {
            queue.push_back(root.clone());
        }
    }

    while let Some(dir) = queue.pop_front() {
        if dirs.len() >= limit {
            truncated = true;
            break;
        }
        dirs.push(dir.clone());
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.filter_map(Result::ok) {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_dir() && !ft.is_symlink() {
                let child = entry.path();
                if visited.insert(child.clone()) {
                    queue.push_back(child);
                }
            }
        }
    }

    BoundedDirs { dirs, truncated }
}

fn handle_notify_event(
    event: &Event,
    matchers: &Arc<RwLock<HashMap<PathBuf, ScopeMatcher>>>,
    raw_tx: &Sender<RawScopeSignal>,
    wake: Option<&(dyn Fn() + Send + Sync)>,
) {
    if matches!(event.kind, EventKind::Access(_)) {
        return;
    }
    let is_rename = matches!(event.kind, EventKind::Modify(ModifyKind::Name(_)));
    let guard = matchers.read().unwrap_or_else(PoisonError::into_inner);
    let mut woke = false;

    for path in &event.paths {
        if dispatch_path_event(path, is_rename, &guard, raw_tx) && !woke {
            woke = true;
            if let Some(cb) = wake {
                cb();
            }
        }
    }
}

fn dispatch_path_event(
    path: &Path,
    is_rename: bool,
    matchers: &HashMap<PathBuf, ScopeMatcher>,
    raw_tx: &Sender<RawScopeSignal>,
) -> bool {
    let is_non_rename_lock = is_transient_lock_file(path) && !is_rename;
    let is_dir = path.is_dir();
    let mut sent = false;

    for (scope_root, matcher) in matchers {
        let matched = matches_scope_path(path, &matcher.match_paths, is_non_rename_lock);
        let new_recursive_dir = is_dir
            .then(|| {
                matcher
                    .recursive_dirs
                    .iter()
                    .any(|root| path.starts_with(root))
                    .then(|| path.to_path_buf())
            })
            .flatten();
        if !matched && new_recursive_dir.is_none() {
            continue;
        }
        let _ = raw_tx.send(RawScopeSignal {
            scope_root: scope_root.clone(),
            dirty: matched,
            new_recursive_dir,
        });
        sent = true;
    }
    sent
}

fn matches_scope_path(path: &Path, match_paths: &[PathBuf], is_non_rename_lock: bool) -> bool {
    match_paths.iter().any(|target| {
        if path == target {
            true
        } else if is_non_rename_lock {
            false
        } else {
            path.starts_with(target)
        }
    })
}

fn is_transient_lock_file(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("lock"))
}

#[cfg(test)]
mod tests;
