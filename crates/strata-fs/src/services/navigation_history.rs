// SPDX-License-Identifier: MIT

use std::{
    cell::RefCell,
    ffi::OsStr,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    rc::Rc,
    time::{SystemTime, UNIX_EPOCH},
};

use gio::prelude::*;
use serde::{Deserialize, Serialize};

use super::{
    path_match::{self, Frecency, PathMatcher, PathQuery},
    search::{SearchItem, fold_for_search},
};
use crate::adapters::{private_volumes, volume_paths};

const HISTORY_VERSION: u32 = 1;
const VOLUME_FILE_NAME: &str = "navigation-history.json";
const MAX_ENTRIES: usize = 1_000;
const MAX_RESULTS: usize = 100;
const MAX_TOTAL_RANK: f64 = 10_000.0;
// Exact names must outrank frecency within the same name-term tier.
const EXACT_NAME_BONUS: i64 = 1 << 24;
const HOUR_SECONDS: u64 = 60 * 60;
const DAY_SECONDS: u64 = 24 * HOUR_SECONDS;
const WEEK_SECONDS: u64 = 7 * DAY_SECONDS;

thread_local! {
    static SHARED_HISTORY: RefCell<std::rc::Weak<NavigationHistory>> = const { RefCell::new(std::rc::Weak::new()) };
}

#[derive(Clone, Debug)]
struct HistoryEntry {
    path: PathBuf,
    rank: f64,
    last_accessed: u64,
}

#[derive(Deserialize, Serialize)]
struct StoredHistory {
    version: u32,
    entries: Vec<StoredEntry>,
}

#[derive(Deserialize, Serialize)]
struct StoredEntry {
    uri: String,
    rank: f64,
    last_accessed: u64,
}

/// One private volume's visited folders: saved on that volume, and gone from memory with it.
struct VolumeHistory {
    root: PathBuf,
    entries: Vec<HistoryEntry>,
    /// Off until the volume's file has been read: saving sooner would replace it.
    loaded: bool,
    unsaved: bool,
}

pub struct NavigationHistory {
    path: PathBuf,
    entries: RefCell<Vec<HistoryEntry>>,
    volumes: RefCell<Vec<VolumeHistory>>,
    volumes_watch: RefCell<Option<private_volumes::Subscription>>,
}

impl NavigationHistory {
    pub fn shared() -> Rc<Self> {
        SHARED_HISTORY.with(|shared| {
            if let Some(history) = shared.borrow().upgrade() {
                return history;
            }
            let history = Rc::new(Self::open(default_history_path()));
            shared.replace(Rc::downgrade(&history));
            let watch = private_volumes::subscribe(|| {
                glib::MainContext::default().invoke(|| {
                    if let Some(history) = Self::live() {
                        history.sync_volumes();
                    }
                });
            });
            history.volumes_watch.replace(Some(watch));
            history.sync_volumes();
            history
        })
    }

    fn live() -> Option<Rc<Self>> {
        SHARED_HISTORY.with(|shared| shared.borrow().upgrade())
    }

    pub fn open(path: PathBuf) -> Self {
        let entries = match std::fs::read(&path) {
            Ok(contents) => load_entries(&contents, None),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(error) => {
                tracing::warn!(%error, path = %path.display(), "folder history could not be read");
                Vec::new()
            }
        };
        Self {
            path,
            entries: RefCell::new(entries),
            volumes: RefCell::default(),
            volumes_watch: RefCell::default(),
        }
    }

    pub fn record(&self, path: &Path) {
        let now = unix_time();
        if self.volumes.borrow().is_empty() || private_volumes::root_for(path).is_some() {
            self.record_at(path, now);
            return;
        }
        // A link in an ordinary folder may lead onto one of the volumes.
        let Some(history) = Self::live().filter(|live| std::ptr::eq(Rc::as_ptr(live), self)) else {
            self.record_at(path, now);
            return;
        };
        let path = path.to_path_buf();
        glib::MainContext::default().spawn_local(async move {
            let probed = path.clone();
            let root = gio::spawn_blocking(move || private_volumes::resolved_root_for(&probed))
                .await
                .ok()
                .flatten();
            history.record_in(root.as_deref(), &path, now);
        });
    }

    pub fn record_at(&self, path: &Path, now: u64) {
        self.record_in(private_volumes::root_for(path).as_deref(), path, now);
    }

    fn record_in(&self, volume: Option<&Path>, path: &Path, now: u64) {
        if !path.is_absolute() {
            return;
        }
        let Some(root) = volume else {
            let mut entries = self.entries.borrow_mut();
            visit(&mut entries, path, now);
            self.save(&entries);
            return;
        };
        let mut volumes = self.volumes.borrow_mut();
        // A volume this history has not followed yet: the visit goes nowhere rather than into
        // the system disk's file.
        if let Some(volume) = volumes.iter_mut().find(|volume| volume.root == root) {
            visit(&mut volume.entries, path, now);
            volume.save();
        }
    }

    fn save(&self, entries: &[HistoryEntry]) {
        let entries = entries.to_vec();
        crate::storage::writer::save_produced(
            self.path.clone(),
            crate::storage::writer::Policy::State,
            "folder history could not be saved",
            move || stored_entries(&entries, None),
        );
    }

    fn sync_volumes(self: &Rc<Self>) {
        for root in self.follow(&private_volumes::roots()) {
            let history = Rc::downgrade(self);
            glib::MainContext::default().spawn_local(async move {
                let read = root.clone();
                let contents = gio::spawn_blocking(move || read_volume_file(&read))
                    .await
                    .ok()
                    .flatten();
                if let Some(history) = history.upgrade() {
                    history.loaded(&root, contents.as_deref());
                }
            });
        }
    }

    /// Returns the new volumes, whose files are still to be read into [`Self::loaded`].
    fn follow(&self, roots: &[PathBuf]) -> Vec<PathBuf> {
        let mut volumes = self.volumes.borrow_mut();
        volumes.retain(|volume| roots.contains(&volume.root));
        let mut entries = self.entries.borrow_mut();
        let mut moved_any = false;
        let mut added = Vec::new();
        for root in roots {
            if volumes.iter().any(|volume| volume.root == *root) {
                continue;
            }
            let (moved, kept) = std::mem::take(&mut *entries)
                .into_iter()
                .partition::<Vec<_>, _>(|entry| {
                    private_volumes::root_for(&entry.path).as_ref() == Some(root)
                });
            *entries = kept;
            moved_any |= !moved.is_empty();
            volumes.push(VolumeHistory {
                root: root.clone(),
                unsaved: !moved.is_empty(),
                entries: moved,
                loaded: false,
            });
            added.push(root.clone());
        }
        if moved_any {
            self.save(&entries);
        }
        added
    }

    fn loaded(&self, root: &Path, contents: Option<&[u8]>) {
        let mut volumes = self.volumes.borrow_mut();
        let Some(volume) = volumes.iter_mut().find(|volume| volume.root == root) else {
            return;
        };
        if volume.loaded {
            return;
        }
        let saved = contents
            .map(|contents| load_entries(contents, Some(root)))
            .unwrap_or_default();
        for visited in std::mem::replace(&mut volume.entries, saved) {
            merge_entry(&mut volume.entries, visited);
        }
        prune_entries(&mut volume.entries, unix_time());
        volume.loaded = true;
        if volume.unsaved {
            volume.save();
        }
    }

    fn with_entries<T>(
        &self,
        read: impl FnOnce(&mut dyn Iterator<Item = &HistoryEntry>) -> T,
    ) -> T {
        let entries = self.entries.borrow();
        let volumes = self.volumes.borrow();
        read(
            &mut entries
                .iter()
                .chain(volumes.iter().flat_map(|volume| volume.entries.iter())),
        )
    }

    pub fn frecency_within(&self, root: &Path) -> Frecency {
        self.frecency_within_at(root, unix_time())
    }

    fn frecency_within_at(&self, root: &Path, now: u64) -> Frecency {
        self.with_entries(|entries| {
            Frecency::within(
                root,
                entries.map(|entry| (entry.path.clone(), frecency_score(entry, now))),
            )
        })
    }

    pub fn search(&self, query: &str) -> Vec<SearchItem> {
        self.search_at(query, unix_time())
    }

    pub fn search_excluding(&self, query: &str, excluded: Option<&Path>) -> Vec<SearchItem> {
        self.search_at_excluding(query, unix_time(), excluded)
    }

    fn search_at(&self, query: &str, now: u64) -> Vec<SearchItem> {
        self.search_at_excluding(query, now, None)
    }

    fn search_at_excluding(
        &self,
        query: &str,
        now: u64,
        excluded: Option<&Path>,
    ) -> Vec<SearchItem> {
        let query = query.trim();
        let exact_name = fold_for_search(query);
        let mut matcher = HistoryMatcher::new(query);
        let mut matches = self.with_entries(|entries| {
            entries
                .filter(|entry| Some(entry.path.as_path()) != excluded)
                .filter_map(|entry| {
                    let item = SearchItem::for_history(entry.path.clone());
                    let frecency = frecency_score(entry, now);
                    let score = match matcher.score(&item)? {
                        None => (frecency * 1_000.0) as i64,
                        Some(text) => {
                            let frecency_bonus =
                                (frecency.max(0.0).ln_1p() * 256.0).min(2_000.0) as i64;
                            let exact = if item.name_is(&exact_name) {
                                EXACT_NAME_BONUS
                            } else {
                                0
                            };
                            path_match::rank(text, frecency_bonus + exact)
                        }
                    };
                    Some((score, entry.last_accessed, item))
                })
                .collect::<Vec<_>>()
        });
        matches.sort_unstable_by(|left, right| {
            right
                .0
                .cmp(&left.0)
                .then_with(|| right.1.cmp(&left.1))
                .then_with(|| left.2.path.cmp(&right.2.path))
        });
        matches
            .into_iter()
            .take(MAX_RESULTS)
            .map(|(_, _, item)| item)
            .collect()
    }

    pub fn recent_excluding(&self, query: &str, excluded: Option<&Path>) -> Vec<SearchItem> {
        let mut matcher = HistoryMatcher::new(query);
        let mut matches = self.with_entries(|entries| {
            entries
                .filter(|entry| Some(entry.path.as_path()) != excluded)
                .filter_map(|entry| {
                    let item = SearchItem::for_history(entry.path.clone());
                    matcher.score(&item)?;
                    Some((entry.last_accessed, item))
                })
                .collect::<Vec<_>>()
        });
        matches.sort_unstable_by(|left, right| {
            right
                .0
                .cmp(&left.0)
                .then_with(|| left.1.path.cmp(&right.1.path))
        });
        matches
            .into_iter()
            .take(MAX_RESULTS)
            .map(|(_, item)| item)
            .collect()
    }
}

struct HistoryMatcher(Option<PathMatcher>);

impl HistoryMatcher {
    fn new(query: &str) -> Self {
        let query = query.trim();
        Self((!query.is_empty()).then(|| PathMatcher::new(&PathQuery::parse(query))))
    }

    fn score(&mut self, item: &SearchItem) -> Option<Option<path_match::TextScore>> {
        match &mut self.0 {
            None => Some(None),
            Some(matcher) => item.path_score(matcher).map(Some),
        }
    }
}

impl VolumeHistory {
    /// Best effort: a volume that cannot be written keeps its history in memory only.
    fn save(&mut self) {
        self.unsaved = !self.loaded;
        if !self.loaded {
            return;
        }
        let (root, entries) = (self.root.clone(), self.entries.clone());
        drop(crate::storage::writer::run(move || {
            let Some(store) = private_volumes::Store::open(&root, true) else {
                return;
            };
            let saved = stored_entries(&entries, Some(&root)).and_then(|contents| {
                crate::storage::atomic_write(&store.path().join(VOLUME_FILE_NAME), &contents)
            });
            if let Err(error) = saved {
                tracing::debug!(%error, "a volume's folder history could not be saved");
            }
        }));
    }
}

fn read_volume_file(root: &Path) -> Option<Vec<u8>> {
    let store = private_volumes::Store::open(root, false)?;
    std::fs::read(store.path().join(VOLUME_FILE_NAME)).ok()
}

fn visit(entries: &mut Vec<HistoryEntry>, path: &Path, now: u64) {
    if let Some(entry) = entries.iter_mut().find(|entry| entry.path == path) {
        entry.rank += 1.0;
        entry.last_accessed = now;
    } else {
        entries.push(HistoryEntry {
            path: path.to_path_buf(),
            rank: 1.0,
            last_accessed: now,
        });
    }
    age_entries(entries);
    prune_entries(entries, now);
}

fn merge_entry(entries: &mut Vec<HistoryEntry>, entry: HistoryEntry) {
    if let Some(existing) = entries.iter_mut().find(|known| known.path == entry.path) {
        existing.rank += entry.rank;
        existing.last_accessed = existing.last_accessed.max(entry.last_accessed);
    } else {
        entries.push(entry);
    }
}

fn default_history_path() -> PathBuf {
    glib::user_state_dir()
        .join("strata")
        .join("navigation-history.json")
}

fn unix_time() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn frecency_score(entry: &HistoryEntry, now: u64) -> f64 {
    let age = now.saturating_sub(entry.last_accessed);
    let multiplier = if age < HOUR_SECONDS {
        4.0
    } else if age < DAY_SECONDS {
        2.0
    } else if age < WEEK_SECONDS {
        0.5
    } else {
        0.25
    };
    entry.rank * multiplier
}

fn age_entries(entries: &mut Vec<HistoryEntry>) {
    let total_rank = entries.iter().map(|entry| entry.rank).sum::<f64>();
    if total_rank <= MAX_TOTAL_RANK {
        return;
    }
    let factor = 0.9 * MAX_TOTAL_RANK / total_rank;
    for entry in entries.iter_mut() {
        entry.rank *= factor;
    }
    entries.retain(|entry| entry.rank >= 1.0);
}

fn prune_entries(entries: &mut Vec<HistoryEntry>, now: u64) {
    if entries.len() <= MAX_ENTRIES {
        return;
    }
    entries.sort_unstable_by(|left, right| {
        frecency_score(right, now)
            .total_cmp(&frecency_score(left, now))
            .then_with(|| right.last_accessed.cmp(&left.last_accessed))
    });
    entries.truncate(MAX_ENTRIES);
}

/// `volume` is the root of the private volume the file is on: its folders are named relative to it.
fn load_entries(contents: &[u8], volume: Option<&Path>) -> Vec<HistoryEntry> {
    let Ok(stored) = serde_json::from_slice::<StoredHistory>(contents) else {
        return Vec::new();
    };
    if stored.version != HISTORY_VERSION {
        return Vec::new();
    }
    let mut entries = Vec::<HistoryEntry>::new();
    for stored in stored.entries {
        if !stored.rank.is_finite() || stored.rank <= 0.0 {
            continue;
        }
        let Some(path) = entry_path(&stored.uri, volume).filter(|path| path.is_absolute()) else {
            continue;
        };
        merge_entry(
            &mut entries,
            HistoryEntry {
                path,
                rank: stored.rank,
                last_accessed: stored.last_accessed,
            },
        );
    }
    prune_entries(&mut entries, unix_time());
    entries
}

fn stored_entries(entries: &[HistoryEntry], volume: Option<&Path>) -> std::io::Result<Vec<u8>> {
    let stored = StoredHistory {
        version: HISTORY_VERSION,
        entries: entries
            .iter()
            .filter_map(|entry| {
                Some(StoredEntry {
                    uri: stored_uri(&entry.path, volume)?,
                    rank: entry.rank,
                    last_accessed: entry.last_accessed,
                })
            })
            .collect(),
    };
    serde_json::to_vec(&stored).map_err(std::io::Error::other)
}

/// A volume's file names a folder by its escaped path from the root, which has no URI scheme.
fn stored_uri(path: &Path, volume: Option<&Path>) -> Option<String> {
    let Some(root) = volume else {
        return Some(gio::File::for_path(path).uri().to_string());
    };
    let relative = volume_paths::to_stored(root, path)?;
    Some(glib::Uri::escape_bytes(relative.as_os_str().as_bytes(), Some("/")).to_string())
}

fn entry_path(uri: &str, volume: Option<&Path>) -> Option<PathBuf> {
    if glib::Uri::peek_scheme(uri).is_some() {
        let path = gio::File::for_uri(uri).path()?;
        return match volume {
            None => Some(path),
            Some(root) => volume_paths::from_stored(root, &path),
        };
    }
    let root = volume?;
    let relative = glib::Uri::unescape_bytes(uri, Some("/")).ok()?;
    volume_paths::from_stored(root, Path::new(OsStr::from_bytes(&relative)))
}

#[cfg(test)]
mod tests;
