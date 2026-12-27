// SPDX-License-Identifier: MIT

use std::{
    borrow::Cow,
    collections::{BTreeMap, HashMap},
    io,
    ops::RangeInclusive,
    path::{Component, Components, Path, PathBuf},
};

use serde::Serialize;

use crate::{
    adapters::volume_paths,
    model::{SortDirection, SortKey, rebase_path},
};

use super::{
    MAX_ICONS_THUMBNAIL_SIZE, MAX_ROW_THUMBNAIL_SIZE, MIN_ICONS_THUMBNAIL_SIZE,
    MIN_ROW_THUMBNAIL_SIZE,
};

mod keys;
pub use keys::key_for_location;
#[cfg(test)]
use keys::key_for_path;

const FOLDER_VIEWS_LIMIT: usize = 5_000;
const VERSION: i64 = 1;
/// TOML integers are signed, so use times stop here rather than fail to save.
const MAX_USED: u64 = i64::MAX as u64;

#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum FolderKey {
    // Built only here, through the checks of `local` and `on_volume`.
    #[non_exhaustive]
    Path(PathBuf),
    #[non_exhaustive]
    Volume { uuid: String, relative: PathBuf },
}

impl FolderKey {
    fn local(path: &Path) -> Option<Self> {
        local_path(path).map(Self::Path)
    }

    /// `volume` is the root of the private volume whose file names `path`, relative to it.
    fn stored(uuid: Option<&str>, path: &Path, volume: Option<&Path>) -> Option<Self> {
        match (uuid, volume) {
            (Some(uuid), _) => Self::on_volume(uuid, path),
            (None, None) => Self::local(path),
            (None, Some(root)) => Self::local(&volume_paths::from_stored(root, path)?),
        }
    }

    /// Its `volume` and `path` fields in the file [`Self::stored`] reads.
    fn to_stored(&self, volume: Option<&Path>) -> Option<(Option<&str>, Cow<'_, str>)> {
        match (self, volume) {
            (Self::Path(path), None) => Some((None, Cow::Borrowed(path.to_str()?))),
            (Self::Path(path), Some(root)) => {
                let relative = volume_paths::to_stored(root, path)?;
                Some((None, Cow::Owned(relative.to_str()?.to_owned())))
            }
            (Self::Volume { uuid, relative }, _) => {
                Some((Some(uuid), Cow::Borrowed(relative.to_str()?)))
            }
        }
    }

    fn on_volume(uuid: &str, relative: &Path) -> Option<Self> {
        let uuid = uuid.trim();
        (!uuid.is_empty() && plain_names(relative.components()))
            .then(|| Self::with_path(Some(uuid), relative.components().collect()))
    }

    fn with_path(uuid: Option<&str>, path: PathBuf) -> Self {
        match uuid {
            None => Self::Path(path),
            Some(uuid) => Self::Volume {
                uuid: uuid.to_owned(),
                relative: path,
            },
        }
    }

    fn parts(&self) -> (Option<&str>, &Path) {
        match self {
            Self::Path(path) => (None, path),
            Self::Volume { uuid, relative } => (Some(uuid), relative),
        }
    }

    fn contains(&self, other: &Self) -> bool {
        let (uuid, path) = self.parts();
        let (other_uuid, other_path) = other.parts();
        uuid == other_uuid && other_path.starts_with(path)
    }

    fn rebased(&self, from: &Self, to: &Self) -> Option<Self> {
        let (uuid, path) = self.parts();
        let (from_uuid, from) = from.parts();
        if uuid != from_uuid {
            return None;
        }
        let (to_uuid, to) = to.parts();
        Some(Self::with_path(to_uuid, rebase_path(path, from, to)?))
    }
}

/// A mounted volume whose folders' values are kept in a file on the volume itself.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VolumeRoot {
    pub path: PathBuf,
    /// What its folders are keyed by while GIO lists it as a removable drive.
    pub uuid: Option<String>,
}

impl VolumeRoot {
    pub(super) fn holds(&self, key: &FolderKey) -> bool {
        match key {
            FolderKey::Path(path) => path.starts_with(&self.path),
            FolderKey::Volume { uuid, .. } => self.uuid.as_deref() == Some(uuid),
        }
    }
}

/// The innermost volume keeps the value, for one inside another.
pub(super) fn keeper<'a>(roots: &'a [VolumeRoot], key: &FolderKey) -> Option<&'a VolumeRoot> {
    roots
        .iter()
        .filter(|root| root.holds(key))
        .max_by_key(|root| root.path.as_os_str().len())
}

/// TOML keeps paths as strings, so only UTF-8 paths of plain names are remembered.
fn plain_names(mut components: Components<'_>) -> bool {
    components.as_path().to_str().is_some()
        && components.all(|component| matches!(component, Component::Normal(_)))
}

fn local_path(path: &Path) -> Option<PathBuf> {
    let mut components = path.components();
    (components.next() == Some(Component::RootDir) && plain_names(components))
        .then(|| path.components().collect())
}

/// The view `name` stands for, by the names `browser_mode` accepts.
pub fn known_view_mode(name: &str) -> Option<&'static str> {
    match name {
        "columns" => Some("columns"),
        "icons" | "grid" => Some("icons"),
        "list" | "explorer" => Some("list"),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct FolderView {
    pub sort: Option<crate::model::SortOptions>,
    pub view_mode: Option<&'static str>,
    pub icons_size: Option<i32>,
    pub list_size: Option<i32>,
}

impl FolderView {
    fn is_empty(&self) -> bool {
        self.sort.is_none()
            && self.view_mode.is_none()
            && self.icons_size.is_none()
            && self.list_size.is_none()
    }
}

#[derive(Clone, Copy, Debug)]
struct Entry {
    view: FolderView,
    used: u64,
}

/// Values taken out with a trashed folder, to put back if it is restored.
pub struct TakenViews(Vec<(FolderKey, Entry)>);

impl TakenViews {
    #[expect(
        clippy::len_without_is_empty,
        reason = "counts towards the trashed-values limit; nothing asks whether it is empty"
    )]
    pub fn len(&self) -> usize {
        self.0.len()
    }
}

#[derive(Clone, Debug, Default)]
pub struct FolderViews {
    entries: BTreeMap<FolderKey, Entry>,
    clock: u64,
    changed: HashMap<FolderKey, u64>,
    touched: HashMap<FolderKey, u64>,
    cleared: Option<u64>,
    edits: u64,
}

impl FolderViews {
    pub fn view(&self, key: &FolderKey) -> FolderView {
        self.entries
            .get(key)
            .map(|entry| entry.view)
            .unwrap_or_default()
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    fn has_within(&self, root: &FolderKey) -> bool {
        self.entries
            .range(root..)
            .next()
            .is_some_and(|(key, _)| root.contains(key))
    }

    pub fn may_forget(&self, root: &FolderKey) -> bool {
        let drive_root =
            matches!(root, FolderKey::Volume { relative, .. } if relative.as_os_str().is_empty());
        !drive_root && self.has_within(root)
    }

    fn keys_within(&self, root: &FolderKey) -> Vec<FolderKey> {
        self.entries
            .range(root..)
            .map(|(key, _)| key)
            .take_while(|key| root.contains(key))
            .cloned()
            .collect()
    }

    fn tick(&mut self) -> u64 {
        self.clock = (self.clock + 1).min(MAX_USED);
        self.clock
    }

    fn note_changed(&mut self, key: FolderKey) {
        self.edits += 1;
        self.changed.insert(key, self.edits);
    }

    pub fn edits(&self) -> u64 {
        self.edits
    }

    pub fn touch(&mut self, key: &FolderKey) -> bool {
        if !self.entries.contains_key(key) {
            return false;
        }
        let used = self.tick();
        if let Some(entry) = self.entries.get_mut(key) {
            entry.used = used;
        }
        self.edits += 1;
        self.touched.insert(key.clone(), self.edits);
        true
    }

    pub fn update(&mut self, key: &FolderKey, change: impl FnOnce(&mut FolderView)) -> bool {
        let previous = self.view(key);
        let mut view = previous;
        change(&mut view);
        if view == previous {
            return false;
        }
        self.note_changed(key.clone());
        if view.is_empty() {
            self.entries.remove(key);
        } else {
            let used = self.tick();
            self.entries.insert(key.clone(), Entry { view, used });
            self.evict_to(FOLDER_VIEWS_LIMIT);
        }
        true
    }

    pub fn prune_default_sort(&mut self, sort: crate::model::SortOptions) -> bool {
        self.update_all(|view| {
            if view.sort == Some(sort) {
                view.sort = None;
            }
        })
    }

    pub fn prune_default_icons_size(&mut self, size: i32) -> bool {
        self.update_all(|view| {
            if view.icons_size == Some(size) {
                view.icons_size = None;
            }
        })
    }

    pub fn prune_default_list_size(&mut self, size: i32) -> bool {
        self.update_all(|view| {
            if view.list_size == Some(size) {
                view.list_size = None;
            }
        })
    }

    pub fn prune_default_view_mode(&mut self, mode: &str) -> bool {
        let default = known_view_mode(mode);
        self.update_all(|view| {
            if view.view_mode == default {
                view.view_mode = None;
            }
        })
    }

    fn update_all(&mut self, mut change: impl FnMut(&mut FolderView)) -> bool {
        let mut changed = Vec::new();
        self.entries.retain(|key, entry| {
            let previous = entry.view;
            change(&mut entry.view);
            if entry.view != previous {
                changed.push(key.clone());
            }
            !entry.view.is_empty()
        });
        let any = !changed.is_empty();
        for key in changed {
            self.note_changed(key);
        }
        any
    }

    pub fn clear(&mut self) -> bool {
        let changed = !self.entries.is_empty();
        self.entries.clear();
        self.changed.clear();
        self.touched.clear();
        self.edits += 1;
        self.cleared = Some(self.edits);
        changed
    }

    pub fn relocate(&mut self, from: &FolderKey, to: Option<&FolderKey>, merged: bool) -> bool {
        if to == Some(from) {
            return false;
        }
        let moving = self.keys_within(from);
        let mut changed = !moving.is_empty();
        if let Some(to) = to.filter(|_| !merged) {
            for stale in self.keys_within(to) {
                if !from.contains(&stale) {
                    self.entries.remove(&stale);
                    self.note_changed(stale);
                    changed = true;
                }
            }
        }
        let mut moved = Vec::with_capacity(moving.len());
        for old in moving {
            let Some(entry) = self.entries.remove(&old) else {
                continue;
            };
            let new = to
                .filter(|_| !(merged && old == *from))
                .and_then(|to| old.rebased(from, to));
            self.note_changed(old);
            moved.extend(new.map(|new| (new, entry)));
        }
        for (key, _) in &moved {
            self.note_changed(key.clone());
        }
        self.entries.extend(moved);
        changed
    }

    pub fn take_within(&mut self, root: &FolderKey) -> TakenViews {
        let taken = self
            .keys_within(root)
            .into_iter()
            .filter_map(|key| {
                let entry = self.entries.remove(&key)?;
                self.note_changed(key.clone());
                Some((key, entry))
            })
            .collect();
        TakenViews(taken)
    }

    /// A restore counts as the latest use, so restoring cannot evict what it restored.
    pub fn put_back(&mut self, mut taken: TakenViews) -> bool {
        if taken.0.is_empty() {
            return false;
        }
        taken.0.sort_unstable_by_key(|(_, entry)| entry.used);
        for (key, mut entry) in taken.0 {
            entry.used = self.tick();
            self.note_changed(key.clone());
            self.entries.insert(key, entry);
        }
        self.evict_to(FOLDER_VIEWS_LIMIT);
        true
    }

    /// The kept values carry their unsaved changes.
    pub fn only(&self, keep: impl Fn(&FolderKey) -> bool) -> Self {
        let kept = |edits: &HashMap<FolderKey, u64>| {
            edits
                .iter()
                .filter(|(key, _)| keep(key))
                .map(|(key, edit)| (key.clone(), *edit))
                .collect()
        };
        Self {
            entries: self
                .entries
                .iter()
                .filter(|(key, _)| keep(key))
                .map(|(key, entry)| (key.clone(), *entry))
                .collect(),
            clock: self.clock,
            changed: kept(&self.changed),
            touched: kept(&self.touched),
            cleared: self.cleared,
            edits: self.edits,
        }
    }

    pub fn joined(mut self, other: Self) -> Self {
        self.entries.extend(other.entries);
        self.changed.extend(other.changed);
        self.touched.extend(other.touched);
        self.clock = self.clock.max(other.clock);
        self.edits = self.edits.max(other.edits);
        self.cleared = self.cleared.max(other.cleared);
        self.evict_to(FOLDER_VIEWS_LIMIT);
        self
    }

    /// A value `held` accepts that came from the system disk's file moves to the volume's with
    /// the next write. Returns whether a folder's value changed.
    pub fn attach(&mut self, held: impl Fn(&FolderKey) -> bool, saved: Option<Self>) -> bool {
        let here: Vec<FolderKey> = self
            .entries
            .keys()
            .filter(|key| held(key))
            .cloned()
            .collect();
        for key in here {
            self.edits += 1;
            let on_volume = saved
                .as_ref()
                .is_some_and(|saved| saved.entries.contains_key(&key));
            let marks = if on_volume {
                &mut self.touched
            } else {
                &mut self.changed
            };
            marks.insert(key, self.edits);
        }
        let Some(saved) = saved.filter(|_| self.cleared.is_none()) else {
            return false;
        };
        self.clock = self.clock.max(saved.clock);
        let unmoved: Vec<_> = saved
            .entries
            .into_iter()
            .filter(|(key, _)| held(key) && !self.changed.contains_key(key))
            .collect();
        unmoved.into_iter().fold(false, |changed, (key, entry)| {
            let differs = self
                .entries
                .insert(key, entry)
                .is_none_or(|previous| previous.view != entry.view);
            changed | differs
        })
    }

    /// The dropped values stay in the volume's file, so this is not a change to save.
    pub fn detach(&mut self, held: impl Fn(&FolderKey) -> bool) -> bool {
        let before = self.entries.len();
        self.entries.retain(|key, _| !held(key));
        self.changed.retain(|key, _| !held(key));
        self.touched.retain(|key, _| !held(key));
        self.entries.len() != before
    }

    pub fn merged_over(&self, saved: Self) -> Self {
        let mut merged = if self.cleared.is_some() {
            Self::default()
        } else {
            saved
        };
        for key in self.changed.keys() {
            match self.entries.get(key) {
                Some(entry) => {
                    merged.entries.insert(key.clone(), *entry);
                }
                None => {
                    merged.entries.remove(key);
                }
            }
        }
        merged.clock = merged.clock.max(self.clock);
        let mut used_here: Vec<(u64, &FolderKey)> = self
            .changed
            .keys()
            .chain(
                self.touched
                    .keys()
                    .filter(|key| !self.changed.contains_key(*key)),
            )
            .filter_map(|key| Some((self.entries.get(key)?.used, key)))
            .collect();
        used_here.sort_unstable();
        for (_, key) in used_here {
            let used = merged.tick();
            if let Some(entry) = merged.entries.get_mut(key) {
                entry.used = used;
            }
        }
        merged.changed.clone_from(&self.changed);
        merged.touched.clone_from(&self.touched);
        merged.cleared = self.cleared;
        merged.edits = merged.edits.max(self.edits);
        merged.evict_to(FOLDER_VIEWS_LIMIT);
        merged
    }

    pub fn has_unsaved(&self) -> bool {
        self.cleared.is_some() || !self.changed.is_empty() || !self.touched.is_empty()
    }

    pub fn mark_saved_through(&mut self, edits: u64) {
        self.changed.retain(|_, edit| *edit > edits);
        self.touched.retain(|_, edit| *edit > edits);
        self.cleared = self.cleared.filter(|edit| *edit > edits);
    }

    pub fn same_views(&self, other: &Self) -> bool {
        self.entries.len() == other.entries.len()
            && self.entries.iter().all(|(key, entry)| {
                other
                    .entries
                    .get(key)
                    .is_some_and(|other| other.view == entry.view)
            })
    }

    fn evict_to(&mut self, limit: usize) {
        if self.entries.len() <= limit {
            return;
        }
        let mut by_use: Vec<(u64, FolderKey)> = self
            .entries
            .iter()
            .map(|(key, entry)| (entry.used, key.clone()))
            .collect();
        by_use.sort_unstable();
        for (_, key) in by_use.into_iter().take(self.entries.len() - limit) {
            self.entries.remove(&key);
            self.note_changed(key);
        }
    }

    pub fn parse(contents: &str) -> io::Result<(Self, bool)> {
        Self::parse_in(contents, None)
    }

    /// `volume` is the root of the private volume the file is on: its folders are named
    /// relative to it.
    pub fn parse_in(contents: &str, volume: Option<&Path>) -> io::Result<(Self, bool)> {
        let table: toml::Table = toml::from_str(contents)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        match table.get("version") {
            None => {}
            Some(toml::Value::Integer(version)) if *version == VERSION => {}
            Some(version) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("unsupported folder settings version {version}"),
                ));
            }
        }
        let mut repaired = table.keys().any(|key| key != "version" && key != "folder");
        let folders = match table.get("folder") {
            None => &[][..],
            Some(toml::Value::Array(folders)) => folders.as_slice(),
            Some(_) => {
                repaired = true;
                &[][..]
            }
        };
        let mut views = Self::default();
        for value in folders {
            let Some((key, entry, clean)) = parse_entry(value, volume) else {
                repaired = true;
                continue;
            };
            repaired |= !clean;
            views.clock = views.clock.max(entry.used);
            match views.entries.get(&key) {
                Some(existing) => {
                    repaired = true;
                    if existing.used < entry.used {
                        views.entries.insert(key, entry);
                    }
                }
                None => {
                    views.entries.insert(key, entry);
                }
            }
        }
        if views.entries.len() > FOLDER_VIEWS_LIMIT {
            repaired = true;
            views.evict_to(FOLDER_VIEWS_LIMIT);
        }
        Ok((views, repaired))
    }

    pub fn to_toml(&self) -> io::Result<String> {
        self.to_toml_in(None)
    }

    /// Leaves out the folders [`Self::parse_in`] could not read back from a file on `volume`.
    pub fn to_toml_in(&self, volume: Option<&Path>) -> io::Result<String> {
        let mut entries: Vec<(&FolderKey, &Entry)> = self.entries.iter().collect();
        entries.sort_by(|(left_key, left), (right_key, right)| {
            right
                .used
                .cmp(&left.used)
                .then_with(|| left_key.cmp(right_key))
        });
        let folder = entries
            .into_iter()
            .filter_map(|(key, entry)| {
                let (uuid, path) = key.to_stored(volume)?;
                let sort = entry.view.sort.and_then(|(key, direction, comparison)| {
                    Some((key.stored_name()?, direction, comparison))
                });
                Some(StoredFolder {
                    volume: uuid,
                    path,
                    sort: sort.map(|(key, _, _)| key),
                    direction: sort.map(|(_, direction, _)| direction.stored_name()),
                    natural_sort: sort.map(|(_, _, comparison)| comparison.natural),
                    case_sensitive_sort: sort.map(|(_, _, comparison)| comparison.case_sensitive),
                    view_mode: entry.view.view_mode,
                    icons_size: entry.view.icons_size,
                    list_size: entry.view.list_size,
                    used: entry.used,
                })
            })
            .collect();
        toml::to_string_pretty(&StoredFile {
            version: VERSION,
            folder,
        })
        .map_err(io::Error::other)
    }
}

#[derive(Serialize)]
struct StoredFile<'a> {
    version: i64,
    folder: Vec<StoredFolder<'a>>,
}

#[derive(Serialize)]
struct StoredFolder<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    volume: Option<&'a str>,
    path: Cow<'a, str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sort: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    direction: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    natural_sort: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    case_sensitive_sort: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    view_mode: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    icons_size: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    list_size: Option<i32>,
    used: u64,
}

/// The entry and whether it loaded without repairs.
fn parse_entry(value: &toml::Value, volume: Option<&Path>) -> Option<(FolderKey, Entry, bool)> {
    let table = value.as_table()?;
    let path = Path::new(table.get("path")?.as_str()?);
    let uuid = table
        .get("volume")
        .map(|uuid| uuid.as_str().ok_or(()))
        .transpose()
        .ok()?;
    let key = FolderKey::stored(uuid, path, volume)?;
    let mut clean = true;
    let sort = match (table.get("sort"), table.get("direction")) {
        (None, None) => None,
        (sort, direction) => {
            let sort = sort
                .and_then(toml::Value::as_str)
                .and_then(SortKey::from_stored)
                .zip(
                    direction
                        .and_then(toml::Value::as_str)
                        .and_then(SortDirection::from_stored),
                );
            clean &= sort.is_some();
            let (comparison, valid) = parse_comparison(table);
            clean &= valid;
            sort.map(|(key, direction)| (key, direction, comparison))
        }
    };
    let view_mode = match table.get("view_mode") {
        None => None,
        Some(value) => {
            let known = value.as_str().and_then(known_view_mode);
            clean &= known.is_some();
            known
        }
    };
    let (icons_size, valid) = parse_size(
        table,
        "icons_size",
        MIN_ICONS_THUMBNAIL_SIZE..=MAX_ICONS_THUMBNAIL_SIZE,
    );
    clean &= valid;
    let (list_size, valid) = parse_size(
        table,
        "list_size",
        MIN_ROW_THUMBNAIL_SIZE..=MAX_ROW_THUMBNAIL_SIZE,
    );
    clean &= valid;
    let used = match table.get("used") {
        None => 0,
        Some(toml::Value::Integer(used)) if *used >= 0 => *used as u64,
        Some(_) => {
            clean = false;
            0
        }
    };
    let view = FolderView {
        sort,
        view_mode,
        icons_size,
        list_size,
    };
    if view.is_empty() {
        return None;
    }
    Some((key, Entry { view, used }, clean))
}

#[cfg(test)]
mod tests;

/// The size, kept within `range`, and whether it loaded without repairs.
fn parse_size(table: &toml::Table, name: &str, range: RangeInclusive<i32>) -> (Option<i32>, bool) {
    match table.get(name) {
        None => (None, true),
        Some(toml::Value::Integer(size)) => {
            let clamped = (*size).clamp(i64::from(*range.start()), i64::from(*range.end()));
            (i32::try_from(clamped).ok(), clamped == *size)
        }
        Some(_) => (None, false),
    }
}

fn parse_comparison(table: &toml::Table) -> (crate::model::NameComparison, bool) {
    let mut comparison = crate::model::NameComparison::default();
    let mut clean = true;
    for (name, target) in [
        ("natural_sort", &mut comparison.natural),
        ("case_sensitive_sort", &mut comparison.case_sensitive),
    ] {
        match table.get(name) {
            Some(toml::Value::Boolean(value)) => *target = *value,
            Some(_) => clean = false,
            None => {}
        }
    }
    (comparison, clean)
}
