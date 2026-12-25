// SPDX-License-Identifier: MIT

//! Off-UI-thread discovery of writable removable-drive destinations and their remembered folders.

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    rc::{Rc, Weak},
};

#[cfg(not(test))]
use gio::prelude::*;
use strata_desktop::settings::{SEND_TO_RECENT_DESTINATIONS_LIMIT, is_valid_send_to_relative_path};
use strata_fs::{adapters::probes, services::LocationValidationError};

#[cfg(test)]
mod tests;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct RemovableDestination {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) root: PathBuf,
}

#[derive(Clone, Copy)]
struct RemovableMountFacts {
    shadowed: bool,
    native_root: bool,
    removable: bool,
}

fn removable_mount_is_eligible(facts: RemovableMountFacts) -> bool {
    !facts.shadowed && facts.native_root && facts.removable
}

fn send_to_device_identity(
    volume_uuid: Option<&str>,
    drive_uuid: Option<&str>,
    volume_unix_device: Option<&str>,
    drive_unix_device: Option<&str>,
    root_uri: Option<&str>,
) -> Option<String> {
    let unix_device = volume_unix_device
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .or_else(|| {
            drive_unix_device
                .map(str::trim)
                .filter(|value| !value.is_empty())
        });
    [
        ("volume", volume_uuid),
        ("drive", drive_uuid),
        ("unix", unix_device),
        ("root", root_uri),
    ]
    .into_iter()
    .find_map(|(namespace, value)| {
        value
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(|value| format!("{namespace}:{value}"))
    })
}

#[cfg(not(test))]
fn send_to_mount_identity(mount: &gio::Mount) -> Option<String> {
    let volume = mount.volume();
    let drive = mount
        .drive()
        .or_else(|| volume.as_ref().and_then(|volume| volume.drive()));
    let root = mount.root();
    let root_uri = root.uri();
    let volume_uuid = volume.as_ref().and_then(|volume| volume.uuid());
    let drive_uuid = drive
        .as_ref()
        .and_then(|drive| drive.identifier(gio::VOLUME_IDENTIFIER_KIND_UUID.as_str()));
    let volume_unix_device = volume
        .as_ref()
        .and_then(|volume| volume.identifier(gio::VOLUME_IDENTIFIER_KIND_UNIX_DEVICE.as_str()));
    let drive_unix_device = drive
        .as_ref()
        .and_then(|drive| drive.identifier(gio::VOLUME_IDENTIFIER_KIND_UNIX_DEVICE.as_str()));
    send_to_device_identity(
        volume_uuid.as_deref(),
        drive_uuid.as_deref(),
        volume_unix_device.as_deref(),
        drive_unix_device.as_deref(),
        Some(root_uri.as_str()),
    )
}

#[cfg(not(test))]
fn candidate_for_mount(mount: &gio::Mount) -> Option<RemovableDestination> {
    let root = mount.root().path();
    let facts = RemovableMountFacts {
        shadowed: mount.is_shadowed(),
        native_root: root.is_some(),
        removable: strata_fs::adapters::mount_is_removable(mount),
    };
    if !removable_mount_is_eligible(facts) {
        return None;
    }
    Some(RemovableDestination {
        id: send_to_mount_identity(mount)?,
        name: mount.name().to_string(),
        root: root?,
    })
}

fn without_ambiguous_destinations(
    destinations: Vec<RemovableDestination>,
) -> Vec<RemovableDestination> {
    let mut counts = HashMap::new();
    for destination in &destinations {
        *counts.entry(destination.id.clone()).or_insert(0usize) += 1;
    }
    destinations
        .into_iter()
        .filter(|destination| counts.get(&destination.id) == Some(&1))
        .collect()
}

fn sort_removable_destinations(destinations: &mut [RemovableDestination]) {
    destinations.sort_by(|left, right| {
        left.name
            .to_lowercase()
            .cmp(&right.name.to_lowercase())
            .then_with(|| left.id.cmp(&right.id))
    });
}

type Watcher = (u64, Weak<dyn Fn()>);

#[derive(Default)]
struct RemovableCache {
    candidates: RefCell<Vec<RemovableDestination>>,
    writable: RefCell<HashMap<PathBuf, (u64, bool)>>,
    unanswered: RefCell<HashSet<PathBuf>>,
    destinations: RefCell<Vec<RemovableDestination>>,
    recent_folders: RefCell<HashMap<String, (u64, HashSet<PathBuf>)>>,
    generation: Cell<u64>,
    refresh_queued: Cell<bool>,
    watchers: RefCell<Vec<Watcher>>,
    next_watcher: Cell<u64>,
    started: Cell<bool>,
    #[cfg(not(test))]
    monitor: std::cell::OnceCell<gio::VolumeMonitor>,
    #[cfg(test)]
    offered_for_test: RefCell<Option<Vec<RemovableDestination>>>,
}

thread_local! {
    static REMOVABLE: RemovableCache = RemovableCache::default();
}

pub(crate) struct RemovableWatch {
    id: u64,
    _changed: Rc<dyn Fn()>,
}

impl Drop for RemovableWatch {
    fn drop(&mut self) {
        REMOVABLE.with(|cache| {
            cache.watchers.borrow_mut().retain(|(id, _)| *id != self.id);
        });
    }
}

pub(crate) fn watch_removable_destinations(changed: impl Fn() + 'static) -> RemovableWatch {
    start_removable_destinations();
    let changed: Rc<dyn Fn()> = Rc::new(changed);
    let id = REMOVABLE.with(|cache| {
        let id = cache.next_watcher.get() + 1;
        cache.next_watcher.set(id);
        cache
            .watchers
            .borrow_mut()
            .push((id, Rc::downgrade(&changed)));
        id
    });
    RemovableWatch {
        id,
        _changed: changed,
    }
}

pub(crate) fn removable_destinations() -> Vec<RemovableDestination> {
    start_removable_destinations();
    probe_unanswered_roots();
    REMOVABLE.with(|cache| cache.destinations.borrow().clone())
}

pub(crate) fn removable_destination_root(id: &str) -> Option<PathBuf> {
    removable_destinations()
        .into_iter()
        .find(|destination| destination.id == id)
        .map(|destination| destination.root)
}

pub(crate) fn send_to_recent_folders(
    destination: &RemovableDestination,
    remembered: Vec<PathBuf>,
) -> Vec<PathBuf> {
    if remembered.is_empty() {
        return remembered;
    }
    let previous = REMOVABLE.with(|cache| {
        cache
            .recent_folders
            .borrow()
            .get(&destination.id)
            .map(|(_, found)| found.clone())
            .unwrap_or_default()
    });
    let mut unlisted = previous.clone();
    let listed = remembered
        .iter()
        .filter(|relative| unlisted.remove(*relative))
        .cloned()
        .collect();
    check_recent_folders(destination.clone(), remembered, previous);
    listed
}

fn check_recent_folders(
    destination: RemovableDestination,
    remembered: Vec<PathBuf>,
    previous: HashSet<PathBuf>,
) {
    let generation = REMOVABLE.with(next_generation);
    glib::MainContext::ref_thread_default().spawn_local(async move {
        let Some(found) = folders_inside(&destination.root, &remembered, &previous).await else {
            return;
        };
        let changed = REMOVABLE.with(|cache| {
            let mut known = cache.recent_folders.borrow_mut();
            if known
                .get(&destination.id)
                .is_some_and(|(checked, _)| *checked > generation)
            {
                return false;
            }
            known
                .insert(destination.id, (generation, found.clone()))
                .map_or(!found.is_empty(), |(_, previous)| previous != found)
        });
        if changed {
            notify_removable_watchers();
        }
    });
}

async fn folders_inside(
    root: &Path,
    remembered: &[PathBuf],
    previous: &HashSet<PathBuf>,
) -> Option<HashSet<PathBuf>> {
    let unanswered =
        |error: &LocationValidationError| matches!(error, LocationValidationError::Unavailable(_));
    let root = match probes::destination_folder(root).await {
        Ok(root) => root,
        Err(error) if unanswered(&error) => return None,
        Err(_) => return Some(HashSet::new()),
    };
    let mut folders = HashSet::new();
    let mut found = HashSet::new();
    for relative in remembered
        .iter()
        .filter(|relative| is_valid_send_to_relative_path(relative))
    {
        match probes::destination_folder(&root.join(relative)).await {
            Ok(folder) if folder != root && folder.starts_with(&root) => {
                if folders.insert(folder) {
                    found.insert(relative.clone());
                }
            }
            Err(error) if unanswered(&error) && previous.contains(relative) => {
                found.insert(relative.clone());
            }
            _ => {}
        }
        if found.len() == SEND_TO_RECENT_DESTINATIONS_LIMIT {
            break;
        }
    }
    Some(found)
}

fn start_removable_destinations() {
    let started = REMOVABLE.with(|cache| {
        if cache.started.replace(true) {
            return false;
        }
        #[cfg(not(test))]
        {
            let monitor = gio::VolumeMonitor::get();
            monitor.connect_mount_added(|_, _| queue_removable_refresh());
            monitor.connect_mount_removed(|_, _| queue_removable_refresh());
            monitor.connect_mount_changed(|_, _| queue_removable_refresh());
            monitor.connect_volume_added(|_, _| queue_removable_refresh());
            monitor.connect_volume_removed(|_, _| queue_removable_refresh());
            monitor.connect_volume_changed(|_, _| queue_removable_refresh());
            monitor.connect_drive_connected(|_, _| queue_removable_refresh());
            monitor.connect_drive_disconnected(|_, _| queue_removable_refresh());
            monitor.connect_drive_changed(|_, _| queue_removable_refresh());
            let _ = cache.monitor.set(monitor);
        }
        true
    });
    if started {
        queue_removable_refresh();
    }
}

fn queue_removable_refresh() {
    let queued = REMOVABLE.with(|cache| cache.refresh_queued.replace(true));
    if queued {
        return;
    }
    glib::MainContext::ref_thread_default().invoke_local(|| {
        REMOVABLE.with(|cache| cache.refresh_queued.set(false));
        refresh_removable_destinations();
    });
}

fn removable_candidates() -> Vec<RemovableDestination> {
    #[cfg(test)]
    {
        REMOVABLE
            .with(|cache| cache.offered_for_test.borrow().clone())
            .unwrap_or_default()
    }
    #[cfg(not(test))]
    {
        gio::VolumeMonitor::get()
            .mounts()
            .iter()
            .filter_map(candidate_for_mount)
            .collect()
    }
}

fn next_generation(cache: &RemovableCache) -> u64 {
    let generation = cache.generation.get() + 1;
    cache.generation.set(generation);
    generation
}

fn refresh_removable_destinations() {
    let candidates = removable_candidates();
    let roots: HashSet<PathBuf> = candidates
        .iter()
        .map(|candidate| candidate.root.clone())
        .collect();
    let generation = REMOVABLE.with(|cache| {
        cache
            .writable
            .borrow_mut()
            .retain(|root, _| roots.contains(root));
        cache.unanswered.borrow_mut().clear();
        cache.candidates.replace(candidates);
        next_generation(cache)
    });
    publish_removable_destinations();
    for root in roots {
        probe_removable_root(root, generation);
    }
}

fn probe_unanswered_roots() {
    let roots = REMOVABLE.with(|cache| cache.unanswered.take());
    if roots.is_empty() {
        return;
    }
    let generation = REMOVABLE.with(next_generation);
    for root in roots {
        probe_removable_root(root, generation);
    }
}

fn probe_removable_root(root: PathBuf, generation: u64) {
    glib::MainContext::ref_thread_default().spawn_local(async move {
        let answer = probes::writable_folder(&root).await;
        let learned = REMOVABLE.with(|cache| {
            let offered = cache
                .candidates
                .borrow()
                .iter()
                .any(|candidate| candidate.root == root);
            if !offered {
                return false;
            }
            let Ok(folder) = answer else {
                cache.unanswered.borrow_mut().insert(root);
                return false;
            };
            let mut known = cache.writable.borrow_mut();
            if known
                .get(&root)
                .is_some_and(|(checked, _)| *checked > generation)
            {
                return false;
            }
            cache.unanswered.borrow_mut().remove(&root);
            known.insert(root, (generation, folder.is_some()));
            true
        });
        if learned {
            publish_removable_destinations();
        }
    });
}

fn publish_removable_destinations() {
    let changed = REMOVABLE.with(|cache| {
        let writable = cache.writable.borrow();
        let mut destinations = without_ambiguous_destinations(
            cache
                .candidates
                .borrow()
                .iter()
                .filter(|candidate| {
                    writable
                        .get(&candidate.root)
                        .is_some_and(|(_, writable)| *writable)
                })
                .cloned()
                .collect(),
        );
        sort_removable_destinations(&mut destinations);
        if *cache.destinations.borrow() == destinations {
            return false;
        }
        cache.destinations.replace(destinations);
        true
    });
    if changed {
        notify_removable_watchers();
    }
}

fn notify_removable_watchers() {
    let watchers: Vec<_> = REMOVABLE.with(|cache| {
        cache
            .watchers
            .borrow()
            .iter()
            .filter_map(|(_, changed)| changed.upgrade())
            .collect()
    });
    for changed in watchers {
        changed();
    }
}

#[cfg(test)]
pub(crate) struct RemovableTestGuard;

#[cfg(test)]
impl Drop for RemovableTestGuard {
    fn drop(&mut self) {
        clear_removable_for_test();
    }
}

#[cfg(test)]
pub(crate) fn offer_removable_destinations_for_test(
    offered: Vec<RemovableDestination>,
) -> RemovableTestGuard {
    REMOVABLE.with(|cache| {
        cache.offered_for_test.replace(Some(offered));
    });
    start_removable_destinations();
    queue_removable_refresh();
    RemovableTestGuard
}

#[cfg(test)]
pub(crate) fn clear_removable_for_test() {
    REMOVABLE.with(|cache| {
        cache.offered_for_test.replace(None);
        cache.candidates.borrow_mut().clear();
        cache.writable.borrow_mut().clear();
        cache.unanswered.borrow_mut().clear();
        cache.destinations.borrow_mut().clear();
        cache.recent_folders.borrow_mut().clear();
        cache.refresh_queued.set(false);
        cache.started.set(false);
        next_generation(cache);
    });
}
