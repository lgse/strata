// SPDX-License-Identifier: MIT

//! Async disk-usage probing and caching for mounted local sidebar devices.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

use strata_core::i18n::file_size;
use strata_fs::adapters::mount_watch;

use super::{listing::Seen, release::refresh_all_sidebars};
use crate::drive_ops;

/// Cached used and total bytes for a mounted local filesystem.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Usage {
    pub(super) used: u64,
    pub(super) total: u64,
}

impl Usage {
    fn from_statvfs((total, available): (u64, u64)) -> Option<Self> {
        (total > 0).then(|| Self {
            used: total.saturating_sub(available),
            total,
        })
    }
}

#[derive(Default)]
struct UsageCache {
    known: HashMap<PathBuf, Option<Usage>>,
    pending: HashMap<PathBuf, u64>,
    active_by_owner: HashMap<u64, HashSet<PathBuf>>,
    next_epoch: u64,
}

impl UsageCache {
    fn is_active(&self, path: &Path) -> bool {
        self.active_by_owner
            .values()
            .any(|paths| paths.contains(path))
    }

    fn all_active_paths(&self) -> Vec<PathBuf> {
        let mut seen = HashSet::new();
        for paths in self.active_by_owner.values() {
            for path in paths {
                seen.insert(path.clone());
            }
        }
        seen.into_iter().collect()
    }

    fn prune_inactive(&mut self) {
        #[cfg(not(test))]
        {
            let active: HashSet<PathBuf> = self
                .active_by_owner
                .values()
                .flat_map(|paths| paths.iter().cloned())
                .collect();
            self.known.retain(|path, _| active.contains(path));
            self.pending.retain(|path, _| active.contains(path));
        }
    }
}

thread_local! {
    static CACHE: RefCell<UsageCache> = RefCell::default();
}

/// Returns the cached usage for a mounted local device, starting a background probe if unknown.
pub(super) fn usage_for_device(seen: &Seen) -> Option<Usage> {
    if seen.network {
        return None;
    }
    let path = seen.root.as_ref()?.native_path()?;
    usage_for_path(path)
}

fn usage_for_path(path: &Path) -> Option<Usage> {
    #[cfg(test)]
    {
        CACHE.with(|cache| cache.borrow().known.get(path).copied().flatten())
    }
    #[cfg(not(test))]
    {
        if !mount_watch::latest().is_safe_local_usage_mount(path) {
            return None;
        }
        let cached = CACHE.with(|cache| cache.borrow().known.get(path).copied());
        match cached {
            Some(result) => result,
            None => {
                start_probe(path.to_path_buf(), false);
                None
            }
        }
    }
}

/// Records the mounted local device paths owned by sidebar `owner_id` and evicts paths no longer
/// referenced by any live sidebar.
pub(super) fn track_active_devices(owner_id: u64, groups: &[Vec<Seen>]) {
    let mut paths = HashSet::new();
    for seen in groups.iter().flatten() {
        if seen.network {
            continue;
        }
        if let Some(path) = seen.root.as_ref().and_then(|loc| loc.native_path()) {
            paths.insert(path.to_path_buf());
        }
    }
    CACHE.with(|cache| {
        let mut state = cache.borrow_mut();
        state.active_by_owner.insert(owner_id, paths);
        state.prune_inactive();
    });
}

/// Drops the active device paths owned by a closed sidebar and prunes unreferenced cache entries.
pub(super) fn forget_owner(owner_id: u64) {
    CACHE.with(|cache| {
        let mut state = cache.borrow_mut();
        state.active_by_owner.remove(&owner_id);
        state.prune_inactive();
    });
}

/// Re-probes disk usage for every active mounted local device off the UI thread.
pub(super) fn recheck_all() {
    if cfg!(test) {
        return;
    }
    let paths = CACHE.with(|cache| cache.borrow().all_active_paths());
    let table = mount_watch::latest();
    for path in paths {
        if table.is_safe_local_usage_mount(&path) {
            start_probe(path, true);
        }
    }
}

fn start_probe(path: PathBuf, force: bool) {
    let epoch = CACHE.with(|cache| {
        let mut state = cache.borrow_mut();
        if !force && state.pending.contains_key(&path) {
            return None;
        }
        state.next_epoch = state.next_epoch.wrapping_add(1);
        let epoch = state.next_epoch;
        state.pending.insert(path.clone(), epoch);
        Some(epoch)
    });
    let Some(epoch) = epoch else {
        return;
    };
    glib::MainContext::default().spawn_local(async move {
        let probed_path = path.clone();
        let probed = gio::spawn_blocking(move || drive_ops::usage_for_path(&probed_path))
            .await
            .ok()
            .flatten()
            .and_then(Usage::from_statvfs);
        finish_probe(path, epoch, probed);
    });
}

fn finish_probe(path: PathBuf, epoch: u64, usage: Option<Usage>) {
    let changed = CACHE.with(|cache| {
        let mut state = cache.borrow_mut();
        if state.pending.get(&path) != Some(&epoch) {
            return false;
        }
        state.pending.remove(&path);
        if !state.is_active(&path) {
            return false;
        }
        match state.known.insert(path, usage) {
            Some(previous) => previous != usage,
            None => usage.is_some(),
        }
    });
    if changed {
        refresh_all_sidebars();
    }
}

/// Formats a device row's accessible description and hover tooltip with free/total disk space.
pub(super) fn format_device_description(base_description: &str, usage: Usage) -> String {
    let free = file_size(usage.total.saturating_sub(usage.used));
    let total = file_size(usage.total);
    if base_description.is_empty() {
        rust_i18n::t!("%{free} free of %{total}", free = free, total = total).into_owned()
    } else {
        rust_i18n::t!(
            "%{path} — %{free} free of %{total}",
            path = base_description,
            free = free,
            total = total
        )
        .into_owned()
    }
}

#[cfg(test)]
pub(super) fn record_for_test(path: &Path, used: u64, total: u64) {
    let usage = (total > 0).then(|| Usage {
        used: used.min(total),
        total,
    });
    let changed = CACHE.with(|cache| {
        let mut state = cache.borrow_mut();
        match state.known.insert(path.to_path_buf(), usage) {
            Some(previous) => previous != usage,
            None => usage.is_some(),
        }
    });
    if changed {
        refresh_all_sidebars();
    }
}

#[cfg(test)]
pub(super) fn clear_for_test() {
    CACHE.with(|cache| {
        let mut state = cache.borrow_mut();
        state.known.clear();
        state.pending.clear();
        state.active_by_owner.clear();
    });
}

#[cfg(test)]
pub(super) fn simulate_stale_probe_for_test(path: &Path, active: bool, used: u64, total: u64) {
    let path = path.to_path_buf();
    let epoch = CACHE.with(|cache| {
        let mut state = cache.borrow_mut();
        state.next_epoch = state.next_epoch.wrapping_add(1);
        let epoch = state.next_epoch;
        state.pending.insert(path.clone(), epoch);
        if active {
            state
                .active_by_owner
                .entry(999_999)
                .or_default()
                .insert(path.clone());
        } else {
            state.active_by_owner.clear();
        }
        epoch
    });
    finish_probe(path, epoch, Usage::from_statvfs((total, total - used)));
}
