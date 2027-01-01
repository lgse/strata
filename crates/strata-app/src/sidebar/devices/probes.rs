// SPDX-License-Identifier: MIT

use std::{
    cell::{OnceCell, RefCell},
    collections::{HashMap, HashSet},
    path::Path,
    thread::LocalKey,
};

use gio::prelude::*;
use strata_fs::adapters::block_device_is_exclusively_held;

use super::release::refresh_all_sidebars;

pub(super) struct ProbeCache<T> {
    known: RefCell<HashMap<String, T>>,
    pending: RefCell<HashSet<String>>,
    monitors: OnceCell<(gio::VolumeMonitor, gio_unix::MountMonitor)>,
}

impl<T> Default for ProbeCache<T> {
    fn default() -> Self {
        Self {
            known: RefCell::default(),
            pending: RefCell::default(),
            monitors: OnceCell::new(),
        }
    }
}

pub(super) trait Fact: Clone + Default + PartialEq + Send + 'static {}

impl<T: Clone + Default + PartialEq + Send + 'static> Fact for T {}

type Cache<T> = &'static LocalKey<ProbeCache<T>>;

thread_local! {
    static HELD: ProbeCache<bool> = ProbeCache::default();
    static SYSTEM_MOUNTS: ProbeCache<bool> = ProbeCache::default();
    static FSTAB_HIDDEN: ProbeCache<bool> = ProbeCache::default();
}

pub(super) fn is_exclusively_held(unix_device: &str) -> bool {
    if cfg!(test) {
        return false;
    }
    cached(&HELD, unix_device, block_device_is_exclusively_held)
}

/// Whether `/etc/fstab` mounts `mount_path` for the system, so that UDisks unmounts it only for
/// an administrator.
pub(super) fn is_system_mount(mount_path: &Path) -> bool {
    mount_path
        .to_str()
        .is_some_and(|path| cached(&SYSTEM_MOUNTS, path, fstab_reserves))
}

/// Whether `/etc/fstab` asks file managers to hide `mount_path` (`x-gvfs-hide`). Unknown until
/// the background read finishes, so the row may show briefly first.
pub(super) fn is_hidden_by_fstab(mount_path: &Path) -> bool {
    mount_path
        .to_str()
        .is_some_and(|path| cached(&FSTAB_HIDDEN, path, fstab_hides))
}

fn fstab_hides(mount_path: &str) -> bool {
    let (points, _) = gio_unix::MountPoint::mount_points();
    points.iter().any(|point| {
        point.mount_path() == Path::new(mount_path)
            && super::network_mounts::fstab_hides(point.options().as_deref())
    })
}

fn fstab_reserves(mount_path: &str) -> bool {
    let (points, _) = gio_unix::MountPoint::mount_points();
    points.iter().any(|point| {
        point.mount_path() == Path::new(mount_path)
            && needs_administrator(point.options().as_deref())
    })
}

/// UDisks lets the caller unmount an `/etc/fstab` entry only when it carries `user` or `users`.
pub(super) fn needs_administrator(fstab_options: Option<&str>) -> bool {
    !fstab_options
        .unwrap_or_default()
        .split(',')
        .any(|option| matches!(option.trim(), "user" | "users"))
}

pub(super) fn cached<T: Fact>(cache: Cache<T>, key: &str, probe: fn(&str) -> T) -> T {
    if cfg!(test) {
        return T::default();
    }
    cache.with(|state| {
        state.monitors.get_or_init(|| {
            let monitor = gio::VolumeMonitor::get();
            let recheck = move || recheck(cache, probe);
            monitor.connect_volume_added(move |_, _| recheck());
            monitor.connect_volume_removed(move |_, _| recheck());
            monitor.connect_volume_changed(move |_, _| recheck());
            monitor.connect_drive_connected(move |_, _| recheck());
            monitor.connect_drive_disconnected(move |_, _| recheck());
            monitor.connect_drive_changed(move |_, _| recheck());
            let fstab = gio_unix::MountMonitor::get();
            fstab.connect_mountpoints_changed(move |_| recheck());
            (monitor, fstab)
        });
    });
    let known = cache.with(|state| state.known.borrow().get(key).cloned());
    known.unwrap_or_else(|| {
        start(cache, key.to_owned(), probe);
        T::default()
    })
}

fn recheck<T: Fact>(cache: Cache<T>, probe: fn(&str) -> T) {
    let keys: Vec<String> = cache.with(|state| state.known.borrow().keys().cloned().collect());
    for key in keys {
        start(cache, key, probe);
    }
}

fn start<T: Fact>(cache: Cache<T>, key: String, probe: fn(&str) -> T) {
    if !cache.with(|state| state.pending.borrow_mut().insert(key.clone())) {
        return;
    }
    glib::MainContext::default().spawn_local(async move {
        let probed = key.clone();
        let fact = gio::spawn_blocking(move || probe(&probed))
            .await
            .unwrap_or_default();
        finish_probe(cache, key, fact);
    });
}

pub(super) fn finish_probe<T: Fact>(cache: Cache<T>, key: String, fact: T) {
    let changed = cache.with(|state| {
        state.pending.borrow_mut().remove(&key);
        let seen = state
            .known
            .borrow_mut()
            .insert(key, fact.clone())
            .unwrap_or_default();
        seen != fact
    });
    if changed {
        refresh_all_sidebars();
    }
}

#[cfg(test)]
pub(super) fn known_for_test<T: Fact>(cache: Cache<T>, key: &str) -> T {
    cache.with(|state| state.known.borrow().get(key).cloned().unwrap_or_default())
}

#[cfg(test)]
pub(super) fn clear_for_test<T: Fact>(cache: Cache<T>) {
    cache.with(|state| {
        state.known.borrow_mut().clear();
        state.pending.borrow_mut().clear();
    });
}

#[cfg(test)]
pub(super) fn record_held_for_test(unix_device: &str, held: bool) {
    finish_probe(&HELD, unix_device.to_owned(), held);
}

#[cfg(test)]
pub(super) fn held_known_for_test(unix_device: &str) -> bool {
    known_for_test(&HELD, unix_device)
}

#[cfg(test)]
pub(super) fn clear_held_for_test() {
    clear_for_test(&HELD);
}
