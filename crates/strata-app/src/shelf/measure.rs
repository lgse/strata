// SPDX-License-Identifier: MIT

use std::{os::unix::fs::MetadataExt, path::Path};

use gio::prelude::*;
use strata_components::contract::EntryId;
use strata_core::{
    i18n::{file_size, tr},
    model::{Location, MetadataValue},
};
use strata_fs::adapters::{
    directory_summary::summarize_directory, gio_file_for_location, query_file_entry,
};

use super::{Shelf, add, take_out};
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

/// Identity captured without following symlinks, so a source replaced at the same path is
/// detected before displaying stale metadata or transferring the replacement.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum SourceIdentity {
    Local {
        dev: u64,
        ino: u64,
        kind: SourceKind,
    },
    Remote {
        id: String,
        kind: SourceKind,
    },
}

impl SourceIdentity {
    pub(super) fn capture_local(path: &Path) -> Option<Self> {
        let metadata = std::fs::symlink_metadata(path).ok()?;
        let kind = SourceKind::from_file_type(metadata.file_type());
        Some(Self::from_metadata(&metadata, kind))
    }

    fn from_metadata(metadata: &std::fs::Metadata, kind: SourceKind) -> Self {
        Self::Local {
            dev: metadata.dev(),
            ino: metadata.ino(),
            kind,
        }
    }
}

fn matches_identity(expected: Option<&SourceIdentity>, current: Option<&SourceIdentity>) -> bool {
    match expected {
        Some(expected) => current == Some(expected),
        None => true,
    }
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
    let path = path.to_path_buf();
    let result = gio::spawn_blocking(move || std::fs::symlink_metadata(path)).await;
    match result {
        Ok(Ok(metadata)) => {
            let kind = SourceKind::from_file_type(metadata.file_type());
            let identity = Some(SourceIdentity::from_metadata(&metadata, kind));
            let size = (kind == SourceKind::File).then_some(metadata.len());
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

#[derive(Clone, Copy, Default)]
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
            if !matches_identity(expected, identity.as_ref()) {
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
        let mut entries = Vec::with_capacity(locations.len());
        for location in locations {
            if let Ok(entry) = query_file_entry(location).await {
                entries.push(entry);
            }
        }
        if !entries.is_empty()
            && let Some(later) = later.upgrade()
        {
            later.then(move |app, _| {
                app.shelf.prune_pending_adds();
                if generation != app.shelf.add_generation {
                    return false;
                }
                add(app, entries).added > 0
            });
        }
    });
    shelf.pending_adds.push(handle);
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
                    let stale = !matches_identity(target.expected.as_ref(), identity.as_ref());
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
    let mut stale_ids = Vec::new();
    let mut valid = Vec::new();
    for entry in checked {
        if entry.stale {
            stale_ids.push(entry.id);
            continue;
        }
        if let Some(item) = app.shelf.items.iter_mut().find(|item| item.id == entry.id) {
            if item.identity.is_none() {
                item.identity = entry.identity;
            }
            valid.push(entry.location);
        }
    }
    let removed = !stale_ids.is_empty() && take_out(app, &stale_ids) > 0;
    let started = !valid.is_empty();
    if started {
        on_ready(app, valid);
    }
    removed || started
}

/// Checks every shelf item's identity without following symlinks, removes missing or replaced
/// rows, and runs `on_ready` with only the items that are still on the shelf and unchanged.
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

/// Verifies every shelf item without following symlinks and transfers the valid items into
/// `destination`.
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
            if item.folder {
                item.entry.child_count = MetadataValue::Unknown;
            } else if !item.entry.is_symbolic_link() {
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
            continue;
        }
        let Some(item) = shelf.items.iter_mut().find(|item| item.id == id) else {
            continue;
        };
        if let Some(size) = result.size {
            item.size = Some(size);
            if !item.folder && !item.entry.is_symbolic_link() && !size.incomplete {
                item.entry.size = MetadataValue::Known(size.bytes());
            }
            shelf.total.include(size);
        }
        if item.identity.is_none() {
            item.identity = result.identity;
        }
        if let Some(count) = result.children {
            item.entry.child_count = MetadataValue::Known(count);
        }
    }
    shelf.measurement = None;
    shelf.sync_rows();
    if !missing.is_empty() {
        take_out(app, &missing);
    }
    true
}

impl Drop for Shelf {
    fn drop(&mut self) {
        self.cancel_pending_adds();
        self.stop_measurement();
    }
}
