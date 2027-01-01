// SPDX-License-Identifier: MIT

use std::{collections::HashSet, path::Path};

use gio::prelude::*;
use strata_components::contract::EntryId;
use strata_core::{
    i18n::{file_size, tr},
    model::{FileEntry, Location, MetadataValue},
};
use strata_fs::{
    adapters::{
        directory_summary::summarize_directory, gio_file_for_location, probes, query_file_entry,
    },
    services::ItemIdentity,
};

use super::{Item, Shelf, add, plain_file, take_out};
use crate::{App, slots::Later, transfer};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SourceKind {
    File,
    Directory,
    Symlink,
    Other,
}

impl SourceKind {
    fn from_file_type(file_type: std::fs::FileType) -> Self {
        if file_type.is_symlink() {
            Self::Symlink
        } else if file_type.is_dir() {
            Self::Directory
        } else if file_type.is_file() {
            Self::File
        } else {
            Self::Other
        }
    }

    fn from_gio_info(info: &gio::FileInfo) -> Self {
        if info.is_symlink() || info.file_type() == gio::FileType::SymbolicLink {
            Self::Symlink
        } else if info.file_type() == gio::FileType::Directory {
            Self::Directory
        } else if info.file_type() == gio::FileType::Regular {
            Self::File
        } else {
            Self::Other
        }
    }
}

/// What was staged, read without following symlinks: something else put at the same path is
/// not the same source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum SourceIdentity {
    /// Where the mount renumbers its files, as FUSE, FAT and SMB mounts do, this knows the file
    /// by its size and time rather than its inode number.
    Local(ItemIdentity),
    Remote {
        id: String,
        kind: SourceKind,
    },
}

impl SourceIdentity {
    /// Whether `now` is something other than what was staged. A local file edited in place is
    /// still itself.
    fn replaced_by(&self, now: &Self) -> bool {
        match (self, now) {
            (Self::Local(staged), Self::Local(now)) => !staged.could_be(now),
            _ => self != now,
        }
    }
}

/// Whether what a staged path names now was put there in place of what was staged. Unknown
/// either way, it was not.
fn replaced(expected: Option<&SourceIdentity>, current: Option<&SourceIdentity>) -> bool {
    expected
        .zip(current)
        .is_some_and(|(expected, current)| expected.replaced_by(current))
}

fn is_missing_io_error(error: &std::io::Error) -> bool {
    matches!(
        error.kind(),
        std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
    )
}

fn is_missing_gio_error(error: &glib::Error) -> bool {
    error.matches(gio::IOErrorEnum::NotFound) || error.matches(gio::IOErrorEnum::NotDirectory)
}

enum Probe {
    Present {
        identity: Option<SourceIdentity>,
        kind: SourceKind,
        size: Option<u64>,
    },
    Missing,
    Error,
}

async fn probe_local(path: &Path) -> Probe {
    let read = path.to_path_buf();
    let result = gio::spawn_blocking(move || std::fs::symlink_metadata(read)).await;
    match result {
        Ok(Ok(metadata)) => {
            let kind = SourceKind::from_file_type(metadata.file_type());
            let size = (kind == SourceKind::File).then_some(metadata.len());
            let identity = probes::item_identity(path).await.map(SourceIdentity::Local);
            Probe::Present {
                identity,
                kind,
                size,
            }
        }
        Ok(Err(error)) if is_missing_io_error(&error) => Probe::Missing,
        Ok(Err(_)) | Err(_) => Probe::Error,
    }
}

async fn probe_remote(location: &Location) -> Probe {
    let file = gio_file_for_location(location);
    match file
        .query_info_future(
            "standard::size,standard::type,standard::is-symlink,id::file",
            gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS,
            glib::Priority::DEFAULT,
        )
        .await
    {
        Ok(info) => {
            let kind = SourceKind::from_gio_info(&info);
            let identity = info
                .attribute_string("id::file")
                .map(|id| SourceIdentity::Remote {
                    id: id.to_string(),
                    kind,
                });
            let size = (kind == SourceKind::File && info.has_attribute("standard::size"))
                .then(|| u64::try_from(info.size()).ok())
                .flatten();
            Probe::Present {
                identity,
                kind,
                size,
            }
        }
        Err(error) if is_missing_gio_error(&error) => Probe::Missing,
        Err(_) => Probe::Error,
    }
}

async fn probe(location: &Location) -> Probe {
    if let Some(path) = location.native_path() {
        probe_local(path).await
    } else {
        probe_remote(location).await
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Size {
    bytes: u64,
    pub(super) incomplete: bool,
}

impl Size {
    pub(super) fn known(bytes: u64) -> Self {
        Self {
            bytes,
            incomplete: false,
        }
    }

    fn unknown() -> Self {
        Self {
            bytes: 0,
            incomplete: true,
        }
    }

    pub(super) fn bytes(self) -> u64 {
        self.bytes
    }

    fn include(&mut self, other: Self) {
        self.bytes = self.bytes.saturating_add(other.bytes);
        self.incomplete |= other.incomplete;
    }
}

struct Measured {
    size: Option<Size>,
    children: Option<u64>,
    identity: Option<SourceIdentity>,
    missing: bool,
}

impl Measured {
    fn unknown(missing: bool) -> Self {
        Self {
            size: Some(Size::unknown()),
            children: None,
            identity: None,
            missing,
        }
    }
}

async fn measure(location: &Location, folder: bool, expected: Option<&SourceIdentity>) -> Measured {
    let (identity, kind, file_size) = match probe(location).await {
        Probe::Missing => return Measured::unknown(true),
        Probe::Error => return Measured::unknown(false),
        Probe::Present {
            identity,
            kind,
            size,
        } => {
            if replaced(expected, identity.as_ref()) {
                return Measured::unknown(true);
            }
            (identity, kind, size)
        }
    };
    if !folder {
        let size = match (kind, file_size) {
            (SourceKind::File, Some(bytes)) => Some(Size::known(bytes)),
            (SourceKind::File, None) => Some(Size::unknown()),
            _ => None,
        };
        return Measured {
            size,
            children: None,
            identity,
            missing: false,
        };
    }
    let file = gio_file_for_location(location);
    match summarize_directory(&file).await {
        Ok(summary) => Measured {
            size: Some(Size {
                bytes: summary.total_size,
                incomplete: summary.truncated(),
            }),
            children: summary
                .child_count_complete()
                .then_some(summary.child_count),
            identity,
            missing: false,
        },
        Err(error) => Measured {
            identity,
            ..Measured::unknown(is_missing_gio_error(&error))
        },
    }
}

/// Asks each of `locations` what it is and puts those that answer on the shelf.
pub(super) fn add_queried(shelf: &mut Shelf, locations: Vec<Location>) {
    shelf.prune_pending_adds();
    let generation = shelf.add_generation;
    let later = shelf.later.downgrade();
    let handle = glib::MainContext::default().spawn_local(async move {
        let entries = query_entries(locations).await;
        if let Some(later) = later.upgrade().filter(|_| !entries.is_empty()) {
            later.then(move |app, _| add_queried_entries(app, generation, entries));
        }
    });
    shelf.pending_adds.push(handle);
}

async fn query_entries(locations: Vec<Location>) -> Vec<FileEntry> {
    let mut entries = Vec::with_capacity(locations.len());
    for location in locations {
        if let Ok(entry) = query_file_entry(location).await {
            entries.push(entry);
        }
    }
    entries
}

/// Adds what a lookup found, unless the shelf was emptied since it began.
fn add_queried_entries(app: &mut App, generation: u64, entries: Vec<FileEntry>) -> bool {
    app.shelf.prune_pending_adds();
    generation == app.shelf.add_generation && add(app, entries).added > 0
}

struct VerifyTarget {
    id: EntryId,
    location: Location,
    expected: Option<SourceIdentity>,
}

struct Verified {
    id: EntryId,
    location: Location,
    identity: Option<SourceIdentity>,
    stale: bool,
}

fn verify_sources(
    later: &Later<App>,
    targets: Vec<VerifyTarget>,
    on_ready: impl FnOnce(&mut App, Vec<Location>) + 'static,
) {
    let later = later.downgrade();
    glib::MainContext::default().spawn_local(async move {
        let mut checked = Vec::with_capacity(targets.len());
        for target in targets {
            let (stale, identity) = match probe(&target.location).await {
                Probe::Missing => (true, None),
                Probe::Error => (false, None),
                Probe::Present { identity, .. } => {
                    let stale = replaced(target.expected.as_ref(), identity.as_ref());
                    (stale, identity)
                }
            };
            checked.push(Verified {
                id: target.id,
                location: target.location,
                identity,
                stale,
            });
        }
        if let Some(later) = later.upgrade() {
            later.then(move |app, _| apply_verification(app, checked, on_ready));
            crate::host::queues::wake_pending();
        }
    });
}

fn apply_verification(
    app: &mut App,
    checked: Vec<Verified>,
    on_ready: impl FnOnce(&mut App, Vec<Location>),
) -> bool {
    let (stale, fresh): (Vec<_>, Vec<_>) = checked.into_iter().partition(|entry| entry.stale);
    let stale_ids: Vec<EntryId> = stale.iter().map(|entry| entry.id).collect();
    let valid: Vec<Location> = fresh
        .into_iter()
        .filter_map(|entry| app.shelf.confirm(entry))
        .collect();
    let removed = !stale_ids.is_empty() && take_out(app, &stale_ids) > 0;
    let started = !valid.is_empty();
    if started {
        on_ready(app, valid);
    }
    removed || started
}

/// Takes missing or replaced items off the shelf, then runs `on_ready` with the rest.
pub(super) fn verify_and_run(
    app: &mut App,
    on_ready: impl FnOnce(&mut App, Vec<Location>) + 'static,
) {
    let targets = app
        .shelf
        .items
        .iter()
        .map(|item| VerifyTarget {
            id: item.id,
            location: item.entry.location.clone(),
            expected: item.identity.clone(),
        })
        .collect();
    verify_sources(&app.shelf.later, targets, on_ready);
}

pub(super) fn verify_and_transfer(app: &mut App, destination: Location, moving: bool) {
    verify_and_run(app, move |app, valid| {
        transfer::start_shelf_transfer(app, destination, valid, moving);
    });
}

struct MeasureTarget {
    id: EntryId,
    location: Location,
    folder: bool,
    expected: Option<SourceIdentity>,
}

impl Shelf {
    pub(super) fn size_label(&self) -> String {
        match (
            self.measurement.is_some(),
            self.total.incomplete,
            self.total.bytes,
        ) {
            (true, _, _) => tr("Calculating…"),
            (_, true, 0) => tr("unknown size"),
            (_, true, bytes) => format!("≥ {}", file_size(bytes)),
            (_, false, bytes) => file_size(bytes),
        }
    }

    /// Forgets what was measured: the drawer checks identity and measures afresh on each open.
    pub(super) fn invalidate_measurements(&mut self) {
        for item in &mut self.items {
            item.size = None;
            if !item.folder && !item.entry.is_symbolic_link() {
                item.entry.size = MetadataValue::Unknown;
            }
        }
    }

    pub(super) fn measure(&mut self) {
        self.stop_measurement();
        let mut pending = Vec::new();
        self.total = Size::default();
        for item in &self.items {
            if let Some(size) = item.size {
                self.total.include(size);
            } else {
                pending.push(MeasureTarget {
                    id: item.id,
                    location: item.entry.location.clone(),
                    folder: item.folder,
                    expected: item.identity.clone(),
                });
            }
        }
        if pending.is_empty() {
            return;
        }
        let generation = self.measure_generation;
        let later = self.later.downgrade();
        self.measurement = Some(glib::MainContext::default().spawn_local(async move {
            let mut measured = Vec::with_capacity(pending.len());
            for target in pending {
                let result =
                    measure(&target.location, target.folder, target.expected.as_ref()).await;
                measured.push((target.id, result));
            }
            if let Some(later) = later.upgrade() {
                later.then(move |app, _| apply_measurements(app, generation, measured));
                crate::host::queues::wake_pending();
            }
        }));
    }

    pub(super) fn cancel_pending_adds(&mut self) {
        self.add_generation = self.add_generation.wrapping_add(1);
        for handle in self.pending_adds.drain(..) {
            handle.abort();
        }
    }

    fn prune_pending_adds(&mut self) {
        self.pending_adds
            .retain(|handle| !handle.source().is_destroyed());
    }

    pub(super) fn stop_measurement(&mut self) {
        self.measure_generation = self.measure_generation.wrapping_add(1);
        if let Some(handle) = self.measurement.take() {
            handle.abort();
        }
    }
}

fn apply_measurements(app: &mut App, generation: u64, measured: Vec<(EntryId, Measured)>) -> bool {
    let shelf = &mut app.shelf;
    if generation != shelf.measure_generation {
        return false;
    }
    let mut missing = Vec::new();
    for (id, result) in measured {
        if result.missing {
            missing.push(id);
        } else if let Some(item) = shelf.items.iter_mut().find(|item| item.id == id)
            && let Some(size) = item.take_measurement(result)
        {
            shelf.total.include(size);
        }
    }
    shelf.measurement = None;
    shelf.sync_rows();
    if !missing.is_empty() {
        take_out(app, &missing);
    }
    true
}

impl Shelf {
    /// Reads what the items `fresh` are, off the UI thread, so a later check can tell each from a
    /// replacement.
    pub(super) fn record_identities(&self, fresh: &HashSet<EntryId>) {
        let staged: Vec<(EntryId, Location)> = self
            .items
            .iter()
            .filter(|item| fresh.contains(&item.id))
            .map(|item| (item.id, item.entry.location.clone()))
            .collect();
        let later = self.later.downgrade();
        glib::MainContext::default().spawn_local(async move {
            let mut read = Vec::with_capacity(staged.len());
            for (id, location) in staged {
                if let Probe::Present {
                    identity: Some(identity),
                    ..
                } = probe(&location).await
                {
                    read.push((id, identity));
                }
            }
            if let Some(later) = later.upgrade().filter(|_| !read.is_empty()) {
                later.then(move |app, _| app.shelf.adopt_identities(read));
                crate::host::queues::wake_pending();
            }
        });
    }

    /// Records what each item was when staged, unless a check already has.
    fn adopt_identities(&mut self, read: Vec<(EntryId, SourceIdentity)>) -> bool {
        for (id, identity) in read {
            if let Some(item) = self.items.iter_mut().find(|item| item.id == id) {
                item.identity.get_or_insert(identity);
            }
        }
        false
    }

    /// Where the verified `entry` is while it is still on the shelf. An item staged without an
    /// identity takes the one just read.
    fn confirm(&mut self, entry: Verified) -> Option<Location> {
        let item = self.items.iter_mut().find(|item| item.id == entry.id)?;
        item.identity = item.identity.take().or(entry.identity);
        Some(entry.location)
    }
}

impl Item {
    /// Records what measuring found, and answers the size it adds to the total.
    fn take_measurement(&mut self, result: Measured) -> Option<Size> {
        self.identity = self.identity.take().or(result.identity);
        self.entry.child_count = match result.children {
            Some(count) => MetadataValue::Known(count),
            None if self.folder => MetadataValue::Unknown,
            None => self.entry.child_count.clone(),
        };
        let size = result.size?;
        self.size = Some(size);
        if plain_file(&self.entry) && !size.incomplete {
            self.entry.size = MetadataValue::Known(size.bytes());
        }
        Some(size)
    }
}

impl Drop for Shelf {
    fn drop(&mut self) {
        self.cancel_pending_adds();
        self.stop_measurement();
    }
}
