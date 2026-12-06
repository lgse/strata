// SPDX-License-Identifier: MIT

use std::{
    ffi::{OsStr, OsString},
    os::fd::{AsFd, OwnedFd},
};

use super::{
    super::{
        fs_ops::{Entry, EntryStat, fs},
        leftovers,
        mount_profile::identity_at,
        native_fs::{self, Recorded, os_error_detail, os_error_text, retry_local_open},
    },
    error::LocalDeleteError,
};
use crate::model::hidden_names;

pub(in crate::adapters::local_operations) enum LocalDeleteStep {
    Removed,
    Leftover,
    Directory {
        handle: OwnedFd,
        children: Vec<OsString>,
    },
}

pub(super) fn ensure_expected_local_identity<Fd: AsFd>(
    parent: &Fd,
    name: &OsStr,
    current: &EntryStat,
    expected: Option<Recorded>,
) -> Result<(), String> {
    let unchanged = |expected: Recorded| {
        native_fs::removable(
            expected,
            current,
            || identity_at(fs(), parent.as_fd()),
            hidden_names::classify(name).is_some(),
        )
    };
    if expected.is_some_and(|expected| !unchanged(expected)) {
        return Err(rust_i18n::t!(
            "%{name} changed while the operation was in progress",
            name = name.to_string_lossy()
        )
        .into_owned());
    }
    Ok(())
}

/// Check the name too: an open descriptor can outlive a rename.
pub(in crate::adapters::local_operations) fn ensure_local_delete_target_unchanged<
    ParentFd: AsFd,
    TargetFd: AsFd,
>(
    parent: &ParentFd,
    name: &OsStr,
    target: &TargetFd,
) -> Result<(), String> {
    let named = fs()
        .stat(Entry::new(parent, name), false)
        .map_err(|error| changed_while_deleting(name, error))?;
    let opened = fs()
        .stat_fd(target.as_fd())
        .map_err(|error| recheck_failed(name, error))?;
    if named.identity != opened.identity {
        return Err(rust_i18n::t!(
            "%{name} changed while it was being deleted",
            name = name.to_string_lossy()
        )
        .into_owned());
    }
    Ok(())
}

fn changed_while_deleting(name: &OsStr, error: rustix::io::Errno) -> String {
    rust_i18n::t!(
        "%{name} changed while it was being deleted: %{error}",
        name = name.to_string_lossy(),
        error = os_error_detail(error)
    )
    .into_owned()
}

fn recheck_failed(name: &OsStr, error: rustix::io::Errno) -> String {
    rust_i18n::t!(
        "Could not recheck %{name}: %{error}",
        name = name.to_string_lossy(),
        error = os_error_detail(error)
    )
    .into_owned()
}

pub(in crate::adapters::local_operations) fn open_local_delete_target<Fd: AsFd>(
    parent: &Fd,
    name: &OsStr,
    expected: Option<Recorded>,
    in_deleted_folder: bool,
) -> Result<LocalDeleteStep, LocalDeleteError> {
    let is_leftover = || in_deleted_folder && leftovers::is_leftover(fs(), parent.as_fd(), name);
    let stat = match fs().stat(Entry::new(parent, name), false) {
        Ok(stat) => stat,
        Err(rustix::io::Errno::NOENT) if is_leftover() => return Ok(LocalDeleteStep::Leftover),
        Err(error) => return Err(inspect_failed(name, error).into()),
    };
    ensure_expected_local_identity(parent, name, &stat, expected)?;
    if stat.is_directory() {
        return open_directory_target(parent, name, expected, in_deleted_folder);
    }
    if is_leftover() {
        return Ok(LocalDeleteStep::Leftover);
    }
    fs().unlink(Entry::new(parent, name), rustix::fs::AtFlags::empty())
        .map_err(|error| LocalDeleteError::refused(name, os_error_detail(error)))?;
    Ok(LocalDeleteStep::Removed)
}

fn open_directory_target<Fd: AsFd>(
    parent: &Fd,
    name: &OsStr,
    expected: Option<Recorded>,
    in_deleted_folder: bool,
) -> Result<LocalDeleteStep, LocalDeleteError> {
    let handle = open_pinned_directory(parent, name)?;
    let opened = fs()
        .stat_fd(handle.as_fd())
        .map_err(|error| recheck_failed(name, error))?;
    let list = || fs().names(Entry::new(&handle, OsStr::new(".")));
    // A subvolume is no mount, so only its device number tells it apart. One the user picked
    // is theirs to delete; one met on the way down is not, unless it is empty, as the folder
    // a btrfs snapshot keeps in place of a nested subvolume is.
    if in_deleted_folder {
        let parent_stat = fs()
            .stat_fd(parent.as_fd())
            .map_err(|error| recheck_failed(name, error))?;
        if opened.identity.device != parent_stat.identity.device
            && !list().is_ok_and(|children| children.is_empty())
        {
            return Err(LocalDeleteError::refused(name, separate_volume()));
        }
    }
    ensure_expected_local_identity(parent, name, &opened, expected)?;
    let children = list().map_err(os_error_text)?;
    Ok(LocalDeleteStep::Directory { handle, children })
}

fn inspect_failed(name: &OsStr, error: rustix::io::Errno) -> String {
    rust_i18n::t!(
        "Could not inspect %{name}: %{error}",
        name = name.to_string_lossy(),
        error = os_error_detail(error)
    )
    .into_owned()
}

/// Reject symlinks swapped in after the type check, including intermediate components,
/// and refuse to cross mount boundaries.
///
/// The pin is `O_PATH`, which opens nothing on the server: an SMB server only marks a folder
/// that this client still has open as pending deletion, and keeps listing it until the handle
/// closes. Its children are read through a descriptor of their own, closed at once.
fn open_pinned_directory<Fd: AsFd>(parent: &Fd, name: &OsStr) -> Result<OwnedFd, LocalDeleteError> {
    retry_local_open(|| {
        fs().open_at(
            Entry::new(parent, name),
            rustix::fs::OFlags::PATH | rustix::fs::OFlags::DIRECTORY | rustix::fs::OFlags::CLOEXEC,
            rustix::fs::Mode::empty(),
            Some(
                rustix::fs::ResolveFlags::BENEATH
                    | rustix::fs::ResolveFlags::NO_SYMLINKS
                    | rustix::fs::ResolveFlags::NO_MAGICLINKS
                    | rustix::fs::ResolveFlags::NO_XDEV,
            ),
        )
    })
    .map_err(|error| match error {
        rustix::io::Errno::XDEV => LocalDeleteError::refused(name, separate_volume()),
        error => changed_while_deleting(name, error).into(),
    })
}

fn separate_volume() -> String {
    crate::i18n::tr("The folder is a mount point or a separate volume")
}
