// SPDX-License-Identifier: MIT

#[cfg(test)]
pub(super) mod tests;

use std::{
    collections::HashMap,
    ffi::{OsStr, OsString},
    future::Future,
    io::ErrorKind,
    os::{fd::OwnedFd, unix::fs::MetadataExt},
    path::{Path, PathBuf},
    pin::Pin,
    sync::{LazyLock, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use gio::prelude::*;

use super::{
    delete_blocker::reported_trash_child,
    local_operations::Deadline,
    volume::{MountTable, TrashMountKey as MountKey, is_fuse_fs_type},
};
use crate::services::{ExpectedSource, ItemIdentity};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum TrashFailure {
    /// The location cannot hold a Trash; a confirmed permanent delete is the alternative.
    Unsupported(UnsupportedReason),
    Cancelled,
    NotFound,
    ReadOnly,
    NoSpace,
    Other,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UnsupportedReason {
    /// GIO itself returned `NOT_SUPPORTED`.
    Reported,
    /// A FUSE mount refused a step of the freedesktop trash protocol.
    FuseRefused,
}

#[derive(Debug)]
pub(crate) struct TrashError {
    pub(crate) failure: TrashFailure,
    pub(crate) error: glib::Error,
    /// Path relative to the requested target, never the target itself.
    pub(crate) child: Option<PathBuf>,
    /// The mount refused the Trash protocol, confirmed or not, so trash folders it just
    /// created are leftovers.
    pub(crate) refused: bool,
}

impl TrashError {
    /// A failed permanent delete has no Trash fallback to offer.
    pub(crate) fn permanent(error: glib::Error) -> Self {
        let failure = if error.matches(gio::IOErrorEnum::Cancelled) {
            TrashFailure::Cancelled
        } else {
            TrashFailure::Other
        };
        Self {
            failure,
            error,
            child: None,
            refused: false,
        }
    }

    /// The same failure as seen from the folder that holds `name`.
    pub(crate) fn below(self, name: PathBuf) -> Self {
        let child = Some(match &self.child {
            Some(child) => name.join(child),
            None => name,
        });
        Self { child, ..self }
    }

    pub(crate) fn is_unsupported(&self) -> bool {
        matches!(self.failure, TrashFailure::Unsupported(_))
    }

    fn is_unconfirmed_refusal(&self) -> bool {
        self.refused && !self.is_unsupported()
    }
}

/// Classifies without the FUSE check.
impl From<glib::Error> for TrashError {
    fn from(error: glib::Error) -> Self {
        Self {
            failure: decide(&error, None, None),
            error,
            child: None,
            refused: false,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct TrashTarget<'a> {
    pub file: &'a gio::File,
    pub expected: Option<&'a ExpectedSource>,
}

pub(crate) trait TrashEnvironment {
    fn mounts(&self) -> MountTable;
    /// Only stat-ed off the main thread.
    fn home(&self) -> PathBuf;
    fn trash(
        &self,
        target: TrashTarget<'_>,
        cancellable: &gio::Cancellable,
        deadline: &Deadline,
    ) -> Pin<Box<dyn Future<Output = Result<Option<ItemIdentity>, glib::Error>>>>;
}

pub(crate) struct SystemTrash;

impl TrashEnvironment for SystemTrash {
    fn mounts(&self) -> MountTable {
        super::volume::mount_watch::latest()
    }

    fn home(&self) -> PathBuf {
        glib::home_dir()
    }

    fn trash(
        &self,
        target: TrashTarget<'_>,
        cancellable: &gio::Cancellable,
        deadline: &Deadline,
    ) -> Pin<Box<dyn Future<Output = Result<Option<ItemIdentity>, glib::Error>>>> {
        let (file, expected) = (target.file.clone(), target.expected.cloned());
        let (cancellable, deadline) = (cancellable.clone(), deadline.clone());
        Box::pin(async move {
            super::local_operations::trash::trash_target(&file, expected, &cancellable, &deadline)
                .await
        })
    }
}

pub(crate) async fn trash_with_cleanup(
    file: &gio::File,
    cancellable: &gio::Cancellable,
) -> Result<Option<ItemIdentity>, TrashError> {
    trash_with_cleanup_in(&SystemTrash, file, cancellable).await
}

pub(crate) async fn trash_with_cleanup_in(
    environment: &dyn TrashEnvironment,
    file: &gio::File,
    cancellable: &gio::Cancellable,
) -> Result<Option<ItemIdentity>, TrashError> {
    let mut leftovers = LeftoverWatch::observe(environment, native_path(file)).await;
    let target = TrashTarget {
        file,
        expected: None,
    };
    let result = attempt(environment, target, cancellable, &Deadline::default()).await;
    if let Some(path) = native_path(file) {
        leftovers.note(&path, result.as_ref().err());
    }
    leftovers.clean_up().await;
    result
}

/// Trashes and classifies without cleanup; batch callers own one [`LeftoverWatch`].
pub(crate) async fn attempt(
    environment: &dyn TrashEnvironment,
    target: TrashTarget<'_>,
    cancellable: &gio::Cancellable,
    deadline: &Deadline,
) -> Result<Option<ItemIdentity>, TrashError> {
    let error = match environment.trash(target, cancellable, deadline).await {
        Ok(identity) => return Ok(identity),
        Err(error) => error,
    };
    let file = target.file;
    let child = refused_child(file, &error).await;
    // A refusal to remove a child is not a refusal of the Trash protocol.
    let (decided, mount) = if child.is_some() {
        (TrashFailure::Other, None)
    } else {
        classify(environment, file, &error).await
    };
    let refused = matches!(decided, TrashFailure::Unsupported(_));
    let failure = settled(decided, mount.as_ref(), &error);
    Err(TrashError {
        failure,
        error,
        child,
        refused,
    })
}

async fn refused_child(file: &gio::File, error: &glib::Error) -> Option<PathBuf> {
    let path = native_path(file)?;
    let error = error.clone();
    gio::spawn_blocking(move || reported_trash_child(&path, &error))
        .await
        .ok()
        .flatten()
}

/// Blocking counterpart of [`trash_with_cleanup`] for worker threads.
pub(crate) fn verified_with_cleanup(
    path: &Path,
    attempt: impl FnOnce() -> Result<(), glib::Error>,
) -> Result<(), TrashError> {
    verified_with_cleanup_in(
        &super::volume::mount_watch::latest(),
        &glib::home_dir(),
        path,
        attempt,
    )
}

fn verified_with_cleanup_in(
    mounts: &MountTable,
    home: &Path,
    path: &Path,
    attempt: impl FnOnce() -> Result<(), glib::Error>,
) -> Result<(), TrashError> {
    let mount = path
        .parent()
        .and_then(|parent| resolved_mount(mounts, parent))
        .filter(|mount| is_fuse_fs_type(&mount.fs_type))
        .filter(|_| {
            let parent_device = path
                .parent()
                .and_then(|parent| std::fs::metadata(parent).ok())
                .map(|metadata| metadata.dev());
            let home_device = std::fs::metadata(home).ok().map(|metadata| metadata.dev());
            parent_device.is_some() && parent_device != home_device
        });
    let snapshot = mount
        .as_ref()
        .map(|mount| TrashDirSnapshot::take(&mount.mount_point));
    let error = match attempt() {
        Ok(()) => {
            if let Some(mount) = &mount {
                forget_refusals(mount);
            }
            return Ok(());
        }
        Err(error) => error,
    };
    if let Some(child) = reported_trash_child(path, &error) {
        return Err(TrashError {
            failure: TrashFailure::Other,
            error,
            child: Some(child),
            refused: false,
        });
    }
    let facts = mount
        .as_ref()
        .map(|mount| FuseFacts::gather(path, &mount.mount_point, home));
    let decided = decide(
        &error,
        mount.as_ref().map(|mount| mount.fs_type.as_str()),
        facts,
    );
    let refused = matches!(decided, TrashFailure::Unsupported(_));
    let error = TrashError {
        failure: settled(decided, mount.as_ref(), &error),
        error,
        child: None,
        refused,
    };
    if let (true, Some(snapshot)) = (refused, snapshot) {
        snapshot.remove_created();
    }
    if let (true, Some(mount)) = (error.is_unconfirmed_refusal(), mount) {
        count_refusal(mount);
    }
    Err(error)
}

fn native_path(file: &gio::File) -> Option<PathBuf> {
    file.has_uri_scheme("file").then(|| file.path()).flatten()
}

async fn classify(
    environment: &dyn TrashEnvironment,
    file: &gio::File,
    error: &glib::Error,
) -> (TrashFailure, Option<MountKey>) {
    let class = error_class(error);
    let needs_mount = matches!(
        class,
        ErrorClass::Refusal { .. } | ErrorClass::Settled(TrashFailure::Unsupported(_))
    );
    let Some(path) = native_path(file).filter(|_| needs_mount) else {
        return (decide(error, None, None), None);
    };
    let mounts = environment.mounts();
    let home = environment.home();
    let probed = gio::spawn_blocking(move || {
        let mount = resolved_mount(&mounts, path.parent()?)
            .filter(|mount| is_fuse_fs_type(&mount.fs_type))?;
        let facts = FuseFacts::gather(&path, &mount.mount_point, &home);
        // A failure in the home Trash says nothing about the rest of the mount.
        if facts.same_device_as_home {
            return None;
        }
        let is_refusal = matches!(class, ErrorClass::Refusal { .. });
        Some((mount, is_refusal.then_some(facts)))
    })
    .await
    .ok()
    .flatten();
    let (mount, facts) = probed.map_or((None, None), |(mount, facts)| (Some(mount), facts));
    let fs_type = mount.as_ref().map(|mount| mount.fs_type.as_str());
    (decide(error, fs_type, facts), mount)
}

/// Blocking: follows symlinks so an alias reaches the real mount.
fn resolved_mount(mounts: &MountTable, directory: &Path) -> Option<MountKey> {
    mounts.mount_for(&std::fs::canonicalize(directory).ok()?)
}

/// What a quick, non-creating look at the mount says about a trash refusal.
#[derive(Clone, Copy, Debug)]
pub(super) struct FuseFacts {
    /// GIO used the home Trash, so the failure isn't about this volume.
    pub(super) same_device_as_home: bool,
    /// The item is still in place, so no rename happened.
    pub(super) item_present: bool,
    /// A disconnected mount fails here with `ENOTCONN` or `EIO`.
    pub(super) mount_reachable: bool,
    /// A permanent delete is a real alternative, not another permission error.
    pub(super) parent_writable: bool,
}

impl FuseFacts {
    fn gather(path: &Path, mount_point: &Path, home: &Path) -> Self {
        let parent = path
            .parent()
            .and_then(|parent| std::fs::metadata(parent).ok());
        let item = std::fs::symlink_metadata(path).ok();
        let home_device = std::fs::metadata(home).ok().map(|metadata| metadata.dev());
        Self {
            same_device_as_home: parent
                .as_ref()
                .is_some_and(|parent| Some(parent.dev()) == home_device),
            item_present: item.is_some(),
            mount_reachable: std::fs::metadata(mount_point).is_ok(),
            parent_writable: path.parent().is_some_and(|directory| {
                parent
                    .as_ref()
                    .zip(item.as_ref())
                    .is_some_and(|(parent, item)| may_remove_from(parent, item))
                    && rustix::fs::access(directory, rustix::fs::Access::WRITE_OK).is_ok()
            }),
        }
    }

    fn confirm_refusal(self) -> bool {
        !self.same_device_as_home
            && self.item_present
            && self.mount_reachable
            && self.parent_writable
    }
}

fn may_remove_from(parent: &std::fs::Metadata, item: &std::fs::Metadata) -> bool {
    let uid = rustix::process::geteuid().as_raw();
    let gid = rustix::process::getegid().as_raw();
    let mode = parent.mode();
    let in_group = parent.gid() == gid
        || rustix::process::getgroups()
            .is_ok_and(|groups| groups.iter().any(|group| group.as_raw() == parent.gid()));
    let writable = uid == 0
        || if parent.uid() == uid {
            mode & 0o200 != 0
        } else if in_group {
            mode & 0o020 != 0
        } else {
            mode & 0o002 != 0
        };
    writable && sticky_allows(parent, item)
}

pub(super) fn sticky_allows(parent: &std::fs::Metadata, item: &std::fs::Metadata) -> bool {
    let uid = rustix::process::geteuid().as_raw();
    sticky_lets(uid, parent.mode(), [parent.uid(), item.uid()])
}

fn sticky_lets(uid: u32, parent_mode: u32, owners: [u32; 2]) -> bool {
    parent_mode & 0o1000 == 0 || uid == 0 || owners.contains(&uid)
}

#[derive(Clone, Copy)]
enum ErrorClass {
    Settled(TrashFailure),
    /// Errors a FUSE backend returns when it lacks a step of the trash protocol.
    /// `Io::Failed` and `File::Failed` are `ambiguous`: GLib's bucket for every unmapped
    /// errno, so one of them does not prove the backend lacks Trash.
    Refusal {
        ambiguous: bool,
    },
    Other,
}

fn error_class(error: &glib::Error) -> ErrorClass {
    use gio::IOErrorEnum as Io;
    use glib::FileError as File;
    if let Some(code) = error.kind::<Io>() {
        return match code {
            Io::Cancelled => ErrorClass::Settled(TrashFailure::Cancelled),
            Io::NotSupported => {
                ErrorClass::Settled(TrashFailure::Unsupported(UnsupportedReason::Reported))
            }
            Io::NotFound => ErrorClass::Settled(TrashFailure::NotFound),
            Io::ReadOnly => ErrorClass::Settled(TrashFailure::ReadOnly),
            Io::NoSpace => ErrorClass::Settled(TrashFailure::NoSpace),
            Io::PermissionDenied | Io::InvalidArgument => ErrorClass::Refusal { ambiguous: false },
            Io::Failed => ErrorClass::Refusal { ambiguous: true },
            _ => ErrorClass::Other,
        };
    }
    // GLib writes the `.trashinfo` file with g_file_set_contents, which reports G_FILE_ERROR.
    match error.kind::<File>() {
        Some(File::Nospc) => ErrorClass::Settled(TrashFailure::NoSpace),
        Some(File::Noent) => ErrorClass::Settled(TrashFailure::NotFound),
        Some(File::Rofs) => ErrorClass::Settled(TrashFailure::ReadOnly),
        Some(File::Acces | File::Perm | File::Inval | File::Nosys) => {
            ErrorClass::Refusal { ambiguous: false }
        }
        Some(File::Failed) => ErrorClass::Refusal { ambiguous: true },
        _ => ErrorClass::Other,
    }
}

/// `facts` is `None` when the item isn't native or the mount isn't FUSE.
pub(super) fn decide(
    error: &glib::Error,
    fs_type: Option<&str>,
    facts: Option<FuseFacts>,
) -> TrashFailure {
    match error_class(error) {
        ErrorClass::Settled(failure) => failure,
        ErrorClass::Refusal { .. }
            if fs_type.is_some_and(is_fuse_fs_type)
                && facts.is_some_and(FuseFacts::confirm_refusal) =>
        {
            TrashFailure::Unsupported(UnsupportedReason::FuseRefused)
        }
        ErrorClass::Refusal { .. } | ErrorClass::Other => TrashFailure::Other,
    }
}

/// Process-wide and in memory: both windows share it, and a remount gets a new key.
static UNSUPPORTED: LazyLock<Mutex<HashMap<MountKey, UnsupportedReason>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn unsupported_mounts() -> MutexGuard<'static, HashMap<MountKey, UnsupportedReason>> {
    UNSUPPORTED.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How long an ambiguous refusal waits for another operation to confirm it.
const REFUSAL_CONFIRMATION: Duration = Duration::from_secs(60);

static UNCONFIRMED: LazyLock<Mutex<HashMap<MountKey, Instant>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn unconfirmed_refusals() -> MutexGuard<'static, HashMap<MountKey, Instant>> {
    UNCONFIRMED.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Only FUSE mounts are recorded; GIO's own probe is accurate elsewhere.
pub fn record_unsupported(mount: MountKey, reason: UnsupportedReason) {
    if is_fuse_fs_type(&mount.fs_type) {
        unsupported_mounts().insert(mount, reason);
    }
}

/// A clear refusal is recorded at once. An ambiguous one removes nothing without Trash unless
/// the mount was already known to lack it, so a transient errno never costs a file.
fn settled(failure: TrashFailure, mount: Option<&MountKey>, error: &glib::Error) -> TrashFailure {
    let (TrashFailure::Unsupported(reason), Some(mount)) = (failure, mount) else {
        return failure;
    };
    if !matches!(error_class(error), ErrorClass::Refusal { ambiguous: true }) {
        record_unsupported(mount.clone(), reason);
        return failure;
    }
    if unsupported_mounts().contains_key(mount) {
        failure
    } else {
        TrashFailure::Other
    }
}

/// A batch counts once, because one outage refuses every item in it.
fn count_refusal(mount: MountKey) {
    let now = Instant::now();
    let repeated = unconfirmed_refusals()
        .insert(mount.clone(), now)
        .is_some_and(|last| now.duration_since(last) <= REFUSAL_CONFIRMATION);
    if repeated {
        record_unsupported(mount, UnsupportedReason::FuseRefused);
    }
}

/// A trash that worked proves the mount has one, whatever earlier refusals suggested.
fn forget_refusals(mount: &MountKey) {
    unconfirmed_refusals().remove(mount);
    unsupported_mounts().remove(mount);
}

/// Lexical, so it never touches the mount; an alias through a symlink misses.
pub fn unsupported_reason_for(path: &Path) -> Option<(MountKey, UnsupportedReason)> {
    if unsupported_mounts().is_empty() {
        return None;
    }
    unsupported_reason_in(&super::volume::mount_watch::latest(), path)
}

/// Blocking: resolves symlinks first, for worker threads already reading `directory`.
pub(crate) fn unsupported_reason_for_directory(directory: &Path) -> Option<UnsupportedReason> {
    if unsupported_mounts().is_empty() {
        return None;
    }
    let directory = std::fs::canonicalize(directory).ok()?;
    unsupported_reason_in(&super::volume::mount_watch::latest(), &directory)
        .map(|(_, reason)| reason)
}

pub(super) fn unsupported_reason_in(
    mounts: &MountTable,
    path: &Path,
) -> Option<(MountKey, UnsupportedReason)> {
    let mount = mounts.mount_for(path)?;
    let reason = *unsupported_mounts().get(&mount)?;
    Some((mount, reason))
}

pub fn forget_all() {
    unsupported_mounts().clear();
    unconfirmed_refusals().clear();
}

pub(crate) struct LeftoverWatch {
    parents: HashMap<PathBuf, MountKey>,
    watched: HashMap<MountKey, WatchedMount>,
}

struct WatchedMount {
    snapshot: TrashDirSnapshot,
    refused: bool,
    unconfirmed: bool,
    trashed: bool,
}

impl LeftoverWatch {
    pub(crate) async fn observe(
        environment: &dyn TrashEnvironment,
        paths: impl IntoIterator<Item = PathBuf>,
    ) -> Self {
        let mounts = environment.mounts();
        let mut parents: Vec<PathBuf> = paths
            .into_iter()
            .filter_map(|path| path.parent().map(Path::to_owned))
            .collect();
        parents.sort();
        parents.dedup();
        if parents.is_empty() {
            return Self {
                parents: HashMap::new(),
                watched: HashMap::new(),
            };
        }
        let home = environment.home();
        gio::spawn_blocking(move || {
            let home_device = std::fs::metadata(home).ok().map(|metadata| metadata.dev());
            let mut watch = Self {
                parents: HashMap::new(),
                watched: HashMap::new(),
            };
            for parent in parents {
                let Some(mount) = resolved_mount(&mounts, &parent)
                    .filter(|mount| is_fuse_fs_type(&mount.fs_type))
                else {
                    continue;
                };
                let on_home = std::fs::metadata(&parent)
                    .map_or(true, |metadata| Some(metadata.dev()) == home_device);
                if on_home {
                    continue;
                }
                watch
                    .watched
                    .entry(mount.clone())
                    .or_insert_with(|| WatchedMount {
                        snapshot: TrashDirSnapshot::take(&mount.mount_point),
                        refused: false,
                        unconfirmed: false,
                        trashed: false,
                    });
                watch.parents.insert(parent, mount);
            }
            watch
        })
        .await
        .unwrap_or_else(|_| Self {
            parents: HashMap::new(),
            watched: HashMap::new(),
        })
    }

    /// `error` is `None` for a successful trash.
    pub(crate) fn note(&mut self, path: &Path, error: Option<&TrashError>) {
        let Some((mount, watched)) = path
            .parent()
            .and_then(|parent| self.parents.get(parent))
            .and_then(|mount| Some((mount, self.watched.get_mut(mount)?)))
        else {
            return;
        };
        match error {
            None => {
                watched.trashed = true;
                forget_refusals(mount);
            }
            Some(error) => {
                watched.refused |= error.refused;
                watched.unconfirmed |= error.is_unconfirmed_refusal();
            }
        }
    }

    pub(crate) async fn clean_up(self) {
        let mut snapshots = Vec::new();
        for (mount, watched) in self.watched {
            if !watched.refused || watched.trashed {
                continue;
            }
            if watched.unconfirmed {
                count_refusal(mount);
            }
            snapshots.push(watched.snapshot);
        }
        if snapshots.is_empty() {
            return;
        }
        let _ = gio::spawn_blocking(move || {
            for snapshot in snapshots {
                snapshot.remove_created();
            }
        })
        .await;
    }
}

fn trash_dir_candidates() -> [(Option<&'static str>, OsString); 2] {
    let uid = rustix::process::getuid().as_raw().to_string();
    [
        (None, format!(".Trash-{uid}").into()),
        (Some(".Trash"), uid.into()),
    ]
}

pub(super) struct TrashDirSnapshot {
    root: PathBuf,
    existed: [bool; 2],
}

impl TrashDirSnapshot {
    pub(super) fn take(root: &Path) -> Self {
        let existed = trash_dir_candidates().map(|(parent, name)| {
            let mut path = root.to_owned();
            path.extend(parent);
            path.push(name);
            // Only a definite absence lets cleanup claim the folder later.
            !std::fs::symlink_metadata(path).is_err_and(|error| error.kind() == ErrorKind::NotFound)
        });
        Self {
            root: root.to_owned(),
            existed,
        }
    }

    pub(super) fn remove_created(&self) {
        for ((parent, name), existed) in trash_dir_candidates().into_iter().zip(self.existed) {
            if existed {
                continue;
            }
            if let Err(error) = remove_empty_trash_dir(&self.root, parent, &name) {
                tracing::debug!(
                    root = %self.root.display(),
                    name = %name.to_string_lossy(),
                    error,
                    "left trash folder in place"
                );
            }
        }
    }
}

/// Never recursive: removes only empty `files`/`info` and then the folder itself.
fn remove_empty_trash_dir(root: &Path, parent: Option<&str>, name: &OsStr) -> Result<(), String> {
    use rustix::{
        fs::{AtFlags, Mode, OFlags},
        io::Errno,
    };
    let root = rustix::fs::open(
        root,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(|error| error.to_string())?;
    let parent = match parent {
        Some(parent) => {
            let parent = OsStr::new(parent);
            match super::local_operations::open_local_child_directory(&root, parent) {
                Ok(parent) => parent,
                Err(_)
                    if rustix::fs::statat(&root, parent, AtFlags::SYMLINK_NOFOLLOW)
                        .is_err_and(|error| error == Errno::NOENT) =>
                {
                    return Ok(());
                }
                Err(error) => return Err(error),
            }
        }
        None => root,
    };
    let candidate = match super::local_operations::open_local_child_directory(&parent, name) {
        Ok(candidate) => candidate,
        Err(_)
            if rustix::fs::statat(&parent, name, AtFlags::SYMLINK_NOFOLLOW)
                .is_err_and(|error| error == Errno::NOENT) =>
        {
            return Ok(());
        }
        Err(error) => return Err(error),
    };
    let children = ["files", "info"];
    for child in children {
        match super::local_operations::open_local_child_directory(&candidate, OsStr::new(child)) {
            Ok(directory) if !directory_is_empty(&directory)? => {
                return Err(format!("{child} is not empty"));
            }
            Ok(_) => {}
            Err(_)
                if rustix::fs::statat(&candidate, child, AtFlags::SYMLINK_NOFOLLOW)
                    .is_err_and(|error| error == Errno::NOENT) => {}
            Err(error) => return Err(error),
        }
    }
    for child in children {
        match rustix::fs::unlinkat(&candidate, child, AtFlags::REMOVEDIR) {
            Ok(()) | Err(Errno::NOENT) => {}
            Err(error) => return Err(error.to_string()),
        }
    }
    rustix::fs::unlinkat(&parent, name, AtFlags::REMOVEDIR).map_err(|error| error.to_string())
}

fn directory_is_empty(directory: &OwnedFd) -> Result<bool, String> {
    for entry in rustix::fs::Dir::read_from(directory).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        if entry.file_name() != c"." && entry.file_name() != c".." {
            return Ok(false);
        }
    }
    Ok(true)
}
