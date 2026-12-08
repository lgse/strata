// SPDX-License-Identifier: MIT

//! Worker-side annotation LRU cache, `scope_epoch` table, and UI-thread `Location`-keyed store.
//!
//! [`AnnotationStore`] runs on the UI thread and NEVER calls `canonicalize()`, `stat()`, or
//! any other filesystem syscall; it keys strictly by raw [`Location`].

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use strata_core::model::Location;
use strata_plugin_ir::DirectoryAnnotation;

use super::compose::{ComposedColumn, ComposedDirectoryAnnotation};

/// Default worker-side LRU cache capacity across `(plugin_id, canonical_dir)` pairs.
pub(crate) const ANNOTATION_CACHE_CAPACITY: usize = 256;
/// Default UI-thread `AnnotationStore` capacity across raw `Location`s.
pub(crate) const UI_STORE_CAPACITY: usize = 256;

/// Worker-side cached result for one `(plugin_id, canonical_dir)` invocation.
#[derive(Clone, Debug)]
pub(crate) struct CachedAnnotation {
    pub(crate) scope_root: Option<PathBuf>,
    pub(crate) scope_epoch: u64,
    pub(crate) config_rev: u64,
    pub(crate) result: Option<DirectoryAnnotation>,
    pub(crate) computed_at: Instant,
}

/// Expected cache key invariants checked on worker lookup.
pub(crate) struct CacheLookup<'a> {
    pub(crate) plugin_id: &'a str,
    pub(crate) canonical_dir: &'a Path,
    pub(crate) scope_root: Option<&'a Path>,
    pub(crate) scope_epoch: u64,
    pub(crate) config_rev: u64,
    pub(crate) now: Instant,
}

struct LruSlot {
    entry: CachedAnnotation,
    last_touch: u64,
}

/// Bounded worker-side LRU cache keyed by `(plugin_id, canonical_dir)`.
pub(crate) struct AnnotationCache {
    capacity: usize,
    touch_seq: u64,
    entries: HashMap<(String, PathBuf), LruSlot>,
}

impl Default for AnnotationCache {
    fn default() -> Self {
        Self::new(ANNOTATION_CACHE_CAPACITY)
    }
}

impl AnnotationCache {
    pub(crate) fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            touch_seq: 0,
            entries: HashMap::new(),
        }
    }

    /// Returns a fresh cached result if scope root, scope epoch, config revision, and `ttl_ms` match.
    pub(crate) fn get(&mut self, query: &CacheLookup<'_>) -> Option<Option<DirectoryAnnotation>> {
        let key = (
            query.plugin_id.to_owned(),
            query.canonical_dir.to_path_buf(),
        );
        let valid = {
            let slot = self.entries.get(&key)?;
            let entry = &slot.entry;
            entry.scope_root.as_deref() == query.scope_root
                && entry.scope_epoch == query.scope_epoch
                && entry.config_rev == query.config_rev
                && !is_expired(entry, query.now)
        };
        if !valid {
            self.entries.remove(&key);
            return None;
        }
        self.touch_seq = self.touch_seq.wrapping_add(1);
        let touch = self.touch_seq;
        let slot = self.entries.get_mut(&key)?;
        slot.last_touch = touch;
        Some(slot.entry.result.clone())
    }

    /// Inserts or replaces a cached result, evicting the least-recently-used entry if at capacity.
    pub(crate) fn insert(
        &mut self,
        plugin_id: String,
        canonical_dir: PathBuf,
        entry: CachedAnnotation,
    ) {
        let key = (plugin_id, canonical_dir);
        if !self.entries.contains_key(&key) && self.entries.len() >= self.capacity {
            self.evict_lru();
        }
        self.touch_seq = self.touch_seq.wrapping_add(1);
        self.entries.insert(
            key,
            LruSlot {
                entry,
                last_touch: self.touch_seq,
            },
        );
    }

    /// Drops all cached plugin results for `canonical_dir`.
    pub(crate) fn invalidate_dir(&mut self, canonical_dir: &Path) {
        self.entries.retain(|(_, dir), _| dir != canonical_dir);
    }

    /// Drops all cached plugin results belonging to `scope_root`.
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "helper for explicit scope-root cache invalidation"
        )
    )]
    pub(crate) fn invalidate_scope_root(&mut self, scope_root: &Path) {
        self.entries
            .retain(|_, slot| slot.entry.scope_root.as_deref() != Some(scope_root));
    }

    /// Drops all cached results produced by `plugin_id`.
    pub(crate) fn invalidate_plugin(&mut self, plugin_id: &str) {
        self.entries.retain(|(id, _), _| id != plugin_id);
    }

    /// Drops all cached entries.
    pub(crate) fn clear(&mut self) {
        self.entries.clear();
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }

    fn evict_lru(&mut self) {
        let oldest = self
            .entries
            .iter()
            .min_by_key(|(_, slot)| slot.last_touch)
            .map(|(k, _)| k.clone());
        if let Some(key) = oldest {
            self.entries.remove(&key);
        }
    }
}

fn is_expired(entry: &CachedAnnotation, now: Instant) -> bool {
    let Some(ttl_ms) = entry.result.as_ref().and_then(|r| r.ttl_ms) else {
        return false;
    };
    now.saturating_duration_since(entry.computed_at) >= Duration::from_millis(ttl_ms)
}

/// Monotonic invalidation epochs keyed by canonical `scope_root`.
#[derive(Default)]
pub(crate) struct ScopeEpochTable {
    epochs: HashMap<PathBuf, u64>,
}

impl ScopeEpochTable {
    /// Returns the current epoch for `scope_root`, initializing at `1` on first access.
    pub(crate) fn epoch(&mut self, scope_root: &Path) -> u64 {
        if let Some(&ep) = self.epochs.get(scope_root) {
            return ep;
        }
        self.epochs.insert(scope_root.to_path_buf(), 1);
        1
    }

    /// Increments and returns the epoch for `scope_root`.
    pub(crate) fn bump(&mut self, scope_root: &Path) -> u64 {
        let entry = self.epochs.entry(scope_root.to_path_buf()).or_insert(1);
        *entry = entry.saturating_add(1);
        *entry
    }

    /// Clears all tracked epochs.
    pub(crate) fn clear(&mut self) {
        self.epochs.clear();
    }
}

#[derive(Clone, Debug)]
struct StoredDirectoryAnnotation {
    scope_root: Option<PathBuf>,
    annotation: Arc<ComposedDirectoryAnnotation>,
    rev: u64,
    last_touch: u64,
}

#[derive(Clone, Debug)]
struct LastActiveScopeHint {
    scope_root: PathBuf,
    columns: Vec<ComposedColumn>,
}

/// UI-thread annotation cache keyed strictly by raw [`Location`] (zero FS syscalls).
///
/// Tracks per-directory monotonic revisions and a last-active `scope_root` column hint so
/// List view avoids column flicker during same-repo directory transitions.
#[derive(Clone, Debug)]
pub(crate) struct AnnotationStore {
    capacity: usize,
    touch_seq: u64,
    global_rev: u64,
    entries: HashMap<Location, StoredDirectoryAnnotation>,
    last_active_scope: Option<LastActiveScopeHint>,
}

impl Default for AnnotationStore {
    fn default() -> Self {
        Self::new(UI_STORE_CAPACITY)
    }
}

impl AnnotationStore {
    pub(crate) fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            touch_seq: 0,
            global_rev: 0,
            entries: HashMap::new(),
            last_active_scope: None,
        }
    }

    /// Returns the composed directory annotation for `loc`, if present.
    #[must_use]
    pub(crate) fn get(&self, loc: &Location) -> Option<&ComposedDirectoryAnnotation> {
        self.entries.get(loc).map(|slot| slot.annotation.as_ref())
    }

    /// Returns a cheap `Arc` clone of the composed directory annotation for `loc`, if present.
    #[must_use]
    pub(crate) fn get_arc(&self, loc: &Location) -> Option<Arc<ComposedDirectoryAnnotation>> {
        self.entries
            .get(loc)
            .map(|slot| Arc::clone(&slot.annotation))
    }

    /// Returns the worker-reported canonical `scope_root` associated with `loc`, if any.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "Wave 3A UI/shell integration API")
    )]
    #[must_use]
    pub(crate) fn scope_root_for(&self, loc: &Location) -> Option<&Path> {
        self.entries
            .get(loc)
            .and_then(|slot| slot.scope_root.as_deref())
    }

    /// Returns the per-directory monotonic revision for `loc` (`0` when absent).
    #[must_use]
    pub(crate) fn rev_for(&self, loc: &Location) -> u64 {
        self.entries.get(loc).map_or(0, |slot| slot.rev)
    }

    /// Returns the global monotonic revision bumped on any store mutation.
    #[must_use]
    pub(crate) fn global_rev(&self) -> u64 {
        self.global_rev
    }

    /// Returns the most recently active `scope_root` that had active columns, if any.
    #[must_use]
    pub(crate) fn last_active_scope_root(&self) -> Option<&Path> {
        self.last_active_scope
            .as_ref()
            .map(|hint| hint.scope_root.as_path())
    }

    /// Returns the last-active column definitions if `scope_root` matches the active scope hint.
    #[must_use]
    pub(crate) fn last_active_columns_for_scope(
        &self,
        scope_root: &Path,
    ) -> Option<&[ComposedColumn]> {
        self.last_active_scope
            .as_ref()
            .filter(|hint| hint.scope_root == scope_root)
            .map(|hint| hint.columns.as_slice())
    }

    /// Inserts or updates `loc`'s composed annotation, returning `true` if content changed.
    pub(crate) fn upsert(
        &mut self,
        loc: Location,
        scope_root: Option<PathBuf>,
        annotation: Arc<ComposedDirectoryAnnotation>,
    ) -> bool {
        self.update_last_active_scope(scope_root.as_deref(), &annotation);

        if let Some(existing) = self.entries.get_mut(&loc) {
            self.touch_seq = self.touch_seq.wrapping_add(1);
            existing.last_touch = self.touch_seq;
            if existing.scope_root == scope_root && existing.annotation == annotation {
                return false;
            }
            existing.scope_root = scope_root;
            existing.annotation = annotation;
            existing.rev = existing.rev.wrapping_add(1).max(1);
            self.global_rev = self.global_rev.wrapping_add(1);
            return true;
        }

        if self.entries.len() >= self.capacity {
            self.evict_lru();
        }
        self.touch_seq = self.touch_seq.wrapping_add(1);
        self.global_rev = self.global_rev.wrapping_add(1);
        self.entries.insert(
            loc,
            StoredDirectoryAnnotation {
                scope_root,
                annotation,
                rev: 1,
                last_touch: self.touch_seq,
            },
        );
        true
    }

    /// Clears all stored annotations and the last-active scope hint.
    ///
    /// Returns `true` if anything was cleared.
    pub(crate) fn clear(&mut self) -> bool {
        if self.entries.is_empty() && self.last_active_scope.is_none() {
            return false;
        }
        self.entries.clear();
        self.last_active_scope = None;
        self.global_rev = self.global_rev.wrapping_add(1);
        true
    }

    fn update_last_active_scope(
        &mut self,
        scope_root: Option<&Path>,
        annotation: &ComposedDirectoryAnnotation,
    ) {
        let Some(root) = scope_root else {
            return;
        };
        if !annotation.columns.is_empty() {
            self.last_active_scope = Some(LastActiveScopeHint {
                scope_root: root.to_path_buf(),
                columns: annotation.columns.clone(),
            });
        } else if self
            .last_active_scope
            .as_ref()
            .is_some_and(|hint| hint.scope_root == root)
        {
            self.last_active_scope = None;
        }
    }

    fn evict_lru(&mut self) {
        let oldest = self
            .entries
            .iter()
            .min_by_key(|(_, slot)| slot.last_touch)
            .map(|(loc, _)| loc.clone());
        if let Some(loc) = oldest {
            self.entries.remove(&loc);
        }
    }
}
