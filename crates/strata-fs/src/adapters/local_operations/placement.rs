// SPDX-License-Identifier: MIT

use std::{
    cell::Cell,
    ffi::{OsStr, OsString},
    ops::ControlFlow,
    os::fd::{AsFd, BorrowedFd, OwnedFd},
    path::Path,
    sync::Arc,
};

use rustix::{
    fs::{AtFlags, FileType, Mode, OFlags, RenameFlags, ResolveFlags},
    io::Errno,
};

use super::{
    fs_ops::{Entry, EntryStat, FsOps, OffMain},
    leftovers::{self, Deadline, Refused},
    mount_profile,
    names::fix::units,
    native_fs::{self, LocalFileIdentity, Recorded},
};
use crate::{
    adapters::volume::{LONGEST_NAME_NTFS_3G_RENAMES_OVER, MountCapabilities},
    model::hidden_names::HiddenName,
    services::{Attributes, InodeNumbers},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Placed {
    Renamed,
    Linked,
    ReservedDirectory,
    RecreatedSymlink,
    OverReservedFile,
    /// A plain rename to a name found free.
    AfterCheck,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum PlaceError {
    Exists,
    CrossDevice,
    Unsupported,
    InvalidName,
    IntoItself,
    Changed,
    /// The outcome could not be proven, so both names were kept.
    Unconfirmed,
    Io(Errno),
}

impl PlaceError {
    pub(super) fn refuses_name(self) -> bool {
        matches!(
            self,
            Self::InvalidName | Self::Io(Errno::NAMETOOLONG | Errno::ILSEQ | Errno::BADMSG)
        )
    }
}

/// The kernel's own "not supported", which NFS lets reach userspace.
pub(super) const ENOTSUPP: Errno = Errno::from_raw_os_error(524);

const NAME_ATTEMPTS: usize = 8;
/// Bounds "name (n)" numbering, so a fault reported as `Exists` cannot loop forever.
pub(super) const NUMBERED_NAME_ATTEMPTS: u64 = 10_000;

fn is_unsupported(error: Errno) -> bool {
    matches!(error, Errno::NOSYS | Errno::OPNOTSUPP | ENOTSUPP)
}

fn may_have_lost_reply(error: Errno) -> bool {
    matches!(
        error,
        Errno::NOENT | Errno::IO | Errno::INTR | Errno::TIMEDOUT | Errno::STALE
    )
}

fn at<'a>(dir: BorrowedFd<'a>, name: &'a OsStr) -> Entry<'a> {
    Entry { dir, name }
}

mod aside;
mod exchange;
mod mount;
mod ops;
mod rename;
mod rungs;

pub(super) use aside::*;
pub(super) use exchange::*;
use mount::Mount;
pub(super) use mount::{Feasibility, can_set_aside, links_hold, stages_folders};
#[cfg(test)]
pub(super) use mount::{Probed, probe};
pub(super) use ops::{AsideFs, OpsFs, PlaceEntry, PlacementFs};
pub(super) use rename::*;

pub(super) fn place(
    fs: &dyn FsOps,
    from: Entry<'_>,
    to: Entry<'_>,
    expected: Option<LocalFileIdentity>,
) -> Result<Placed, PlaceError> {
    place_with(&OpsFs(fs), from.into(), to.into(), expected)
}

struct ExpectedTarget<'a, P> {
    identity: LocalFileIdentity,
    attributes: Option<Attributes>,
    link_target: Option<&'a OsStr>,
    pin: Option<&'a P>,
}

impl<P> Clone for ExpectedTarget<'_, P> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<P> Copy for ExpectedTarget<'_, P> {}

fn symlink_target_if_renewed<F: PlacementFs>(
    fs: &F,
    from: PlaceEntry<'_, F::Dir<'_>>,
    to_dir: F::Dir<'_>,
    current: &EntryStat,
) -> Option<OsString> {
    (current.kind == FileType::Symlink && fs.identity_at(to_dir).numbers == InodeNumbers::Renewed)
        .then(|| fs.readlink(from).ok())
        .flatten()
}

fn pin_if_unproven<F: PlacementFs>(
    fs: &F,
    entry: PlaceEntry<'_, F::Dir<'_>>,
    to_dir: F::Dir<'_>,
    current: &EntryStat,
) -> Result<Option<F::Pin>, PlaceError> {
    let traits = fs.identity_at(to_dir);
    let unproven = current.identity.birth.is_none_or(|birth| birth == (0, 0))
        || (current.is_directory() && !traits.folder_births);
    if traits.numbers != InodeNumbers::Renewed || !unproven {
        return Ok(None);
    }
    let Ok(pin) = fs.pin_entry(entry) else {
        return Ok(None);
    };
    let Ok(pinned) = fs.stat_pin(&pin) else {
        return Ok(None);
    };
    if pinned.identity == current.identity {
        Ok(Some(pin))
    } else {
        Err(PlaceError::Changed)
    }
}

fn place_with<F: PlacementFs>(
    fs: &F,
    from: PlaceEntry<'_, F::Dir<'_>>,
    to: PlaceEntry<'_, F::Dir<'_>>,
    expected: Option<LocalFileIdentity>,
) -> Result<Placed, PlaceError> {
    let mut attributes = None;
    let mut link_target = None;
    let mut pin = None;
    if let Some(expected) = expected
        && let Ok(current) = fs.stat(from, false)
    {
        if current.identity != expected {
            return Err(PlaceError::Changed);
        }
        attributes = current.kept_attributes();
        link_target = symlink_target_if_renewed(fs, from, to.dir, &current);
        pin = pin_if_unproven(fs, from, to.dir, &current)?;
    }
    verified(
        fs,
        to,
        expected.map(|identity| ExpectedTarget {
            identity,
            attributes,
            link_target: link_target.as_deref(),
            pin: pin.as_ref(),
        }),
        ladder(fs, from, to, expected),
    )
    .map(|(placed, _)| placed)
}

pub(super) fn place_staged(
    fs: &dyn FsOps,
    from: Entry<'_>,
    to: Entry<'_>,
    expected: LocalFileIdentity,
) -> Result<Placed, PlaceError> {
    ladder(&OpsFs(fs), from.into(), to.into(), Some(expected))
}

pub(super) fn publish_staged(
    fs: &dyn FsOps,
    from: Entry<'_>,
    to: Entry<'_>,
    expected: LocalFileIdentity,
) -> Result<Placed, PlaceError> {
    publish_staged_with(&OpsFs(fs), from.into(), to.into(), expected)
}

fn publish_staged_with<F: PlacementFs>(
    fs: &F,
    from: PlaceEntry<'_, F::Dir<'_>>,
    to: PlaceEntry<'_, F::Dir<'_>>,
    expected: LocalFileIdentity,
) -> Result<Placed, PlaceError> {
    first_placement(Placing { fs, from, to }, Some(expected), true)
}

fn verified<F: PlacementFs>(
    fs: &F,
    to: PlaceEntry<'_, F::Dir<'_>>,
    expected: Option<ExpectedTarget<'_, F::Pin>>,
    placed: Result<Placed, PlaceError>,
) -> Result<(Placed, Option<LocalFileIdentity>), PlaceError> {
    let placed = placed?;
    let Some(expected) = expected else {
        return Ok((placed, None));
    };
    if placed == Placed::RecreatedSymlink {
        return Ok((placed, None));
    }
    let Ok(current) = fs.stat(to, false) else {
        return Err(PlaceError::Unconfirmed);
    };
    if let Some(pin) = expected.pin {
        let Ok(pinned) = fs.stat_pin(pin) else {
            return Err(PlaceError::Unconfirmed);
        };
        if pinned.identity != current.identity {
            return Err(PlaceError::Unconfirmed);
        }
        if current.is_directory() {
            return Ok((placed, Some(current.identity)));
        }
    }
    let traits = fs.identity_at(to.dir);
    let checked = match expected.pin {
        Some(_) => expected.attributes,
        None => native_fs::checked_attributes(expected.identity, expected.attributes, &current),
    };
    let unchanged =
        if expected.identity.kind == FileType::Symlink && traits.numbers == InodeNumbers::Renewed {
            match expected.link_target {
                Some(target) => {
                    native_fs::unchanged(traits, expected.identity, checked, &current)
                        && fs.readlink(to).ok().as_deref() == Some(target)
                }
                None => current.identity == expected.identity,
            }
        } else {
            native_fs::unchanged(traits, expected.identity, checked, &current)
        };
    if unchanged {
        Ok((placed, Some(current.identity)))
    } else {
        Err(PlaceError::Unconfirmed)
    }
}

fn ladder<F: PlacementFs>(
    fs: &F,
    from: PlaceEntry<'_, F::Dir<'_>>,
    to: PlaceEntry<'_, F::Dir<'_>>,
    expected: Option<LocalFileIdentity>,
) -> Result<Placed, PlaceError> {
    first_placement(Placing { fs, from, to }, expected, false)
}

fn stat_source<F: PlacementFs>(
    fs: &F,
    from: PlaceEntry<'_, F::Dir<'_>>,
) -> Result<EntryStat, PlaceError> {
    fs.stat(from, true).map_err(PlaceError::Io)
}

fn exists<F: PlacementFs>(fs: &F, entry: PlaceEntry<'_, F::Dir<'_>>) -> Result<bool, PlaceError> {
    match fs.stat(entry, false) {
        Ok(_) => Ok(true),
        Err(Errno::NOENT) => Ok(false),
        Err(error) => Err(PlaceError::Io(error)),
    }
}

fn link_reply_was_lost<F: PlacementFs>(
    fs: &F,
    to: PlaceEntry<'_, F::Dir<'_>>,
    source: &EntryStat,
) -> bool {
    fs.stat(to, true)
        .is_ok_and(|target| target.identity == source.identity && target.nlink == source.nlink + 1)
        && fs.dir_contains_name(to.dir, to.name).is_ok_and(|has| has)
}

pub(super) fn try_remove_if_unchanged(
    fs: &dyn FsOps,
    entry: Entry<'_>,
    identity: LocalFileIdentity,
    attributes: Option<Attributes>,
    flags: AtFlags,
) -> Result<bool, Errno> {
    try_remove_if_unchanged_with(&OpsFs(fs), entry.into(), identity, attributes, flags)
}

pub(super) fn remove_if_unchanged(
    fs: &dyn FsOps,
    entry: Entry<'_>,
    identity: LocalFileIdentity,
    attributes: Option<Attributes>,
    flags: AtFlags,
) -> bool {
    try_remove_if_unchanged(fs, entry, identity, attributes, flags).unwrap_or(false)
}

fn remove_if_unchanged_with<F: PlacementFs>(
    fs: &F,
    entry: PlaceEntry<'_, F::Dir<'_>>,
    identity: LocalFileIdentity,
    attributes: Option<Attributes>,
    flags: AtFlags,
) -> bool {
    try_remove_if_unchanged_with(fs, entry, identity, attributes, flags).unwrap_or(false)
}

fn try_remove_if_unchanged_with<F: PlacementFs>(
    fs: &F,
    entry: PlaceEntry<'_, F::Dir<'_>>,
    identity: LocalFileIdentity,
    attributes: Option<Attributes>,
    flags: AtFlags,
) -> Result<bool, Errno> {
    let recorded = Recorded {
        identity,
        attributes,
    };
    let current = match fs.stat(entry, true) {
        Ok(current) => current,
        Err(Errno::NOENT) => return Ok(false),
        Err(error) => return Err(error),
    };
    let removable = native_fs::removable(
        recorded,
        &current,
        || fs.identity_at(entry.dir),
        flags.contains(AtFlags::REMOVEDIR),
    );
    if !removable {
        return Ok(false);
    }
    match fs.unlink(entry, flags) {
        Ok(()) | Err(Errno::NOENT) => Ok(true),
        Err(error) => Err(error),
    }
}

fn placeholder_is_ours<F: PlacementFs>(
    fs: &F,
    to: PlaceEntry<'_, F::Dir<'_>>,
    placeholder: LocalFileIdentity,
) -> bool {
    fs.stat(to, true)
        .is_ok_and(|current| current.identity == placeholder)
        && fs.dir_is_empty(to).is_ok_and(|empty| empty)
}

fn remove_placeholder<F: PlacementFs>(
    fs: &F,
    to: PlaceEntry<'_, F::Dir<'_>>,
    placeholder: LocalFileIdentity,
) -> bool {
    placeholder_is_ours(fs, to, placeholder) && fs.unlink(to, AtFlags::REMOVEDIR).is_ok()
}

pub(super) fn contains(
    fs: &dyn FsOps,
    ancestor: LocalFileIdentity,
    dir: BorrowedFd<'_>,
) -> Option<bool> {
    contains_with(&OpsFs(fs), ancestor, dir)
}

fn contains_with<F: PlacementFs>(
    fs: &F,
    ancestor: LocalFileIdentity,
    dir: F::Dir<'_>,
) -> Option<bool> {
    let mut current = fs.stat_dir(dir).ok()?;
    if current.identity == ancestor {
        return Some(true);
    }
    let mut handle = fs.open_parent(dir).ok()?;
    for _ in 0..4096 {
        let parent = fs.stat_dir(F::borrow_dir(&handle)).ok()?;
        if parent.identity == ancestor {
            return Some(true);
        }
        if parent.identity == current.identity {
            return Some(false);
        }
        current = parent;
        handle = fs.open_parent(F::borrow_dir(&handle)).ok()?;
    }
    None
}

pub(super) fn left_by_lost_reply(
    fs: &dyn FsOps,
    entry: Entry<'_>,
    fresh: impl FnOnce(&EntryStat) -> bool,
) -> Option<LocalFileIdentity> {
    fs.stat(entry, true)
        .ok()
        .filter(fresh)
        .map(|stat| stat.identity)
}

pub(super) fn reserve_hidden_name<T>(
    hidden: HiddenName,
    mut attempt: impl FnMut(&OsStr) -> Result<T, PlaceError>,
) -> Result<(OsString, T), PlaceError> {
    for name in std::iter::repeat_with(|| hidden.fresh()).take(NAME_ATTEMPTS) {
        match attempt(&name) {
            Err(PlaceError::Exists) => continue,
            result => return result.map(|value| (name, value)),
        }
    }
    Err(PlaceError::Exists)
}

pub(super) fn creation_error(error: Errno) -> PlaceError {
    match error {
        Errno::EXIST => PlaceError::Exists,
        Errno::INVAL => PlaceError::InvalidName,
        error => PlaceError::Io(error),
    }
}

pub(super) fn file_creation_error(error: Errno) -> PlaceError {
    match error {
        Errno::ISDIR => PlaceError::Exists,
        error => creation_error(error),
    }
}

/// An entry being placed, and the name it goes to.
struct Placing<'fs, 'fn_, 'fd, 'tn, 'td, F: PlacementFs> {
    fs: &'fs F,
    from: PlaceEntry<'fn_, F::Dir<'fd>>,
    to: PlaceEntry<'tn, F::Dir<'td>>,
}

impl<F: PlacementFs> Clone for Placing<'_, '_, '_, '_, '_, F> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<F: PlacementFs> Copy for Placing<'_, '_, '_, '_, '_, F> {}

fn first_placement<F: PlacementFs>(
    placing: Placing<'_, '_, '_, '_, '_, F>,
    expected: Option<LocalFileIdentity>,
    require_private_stage: bool,
) -> Result<Placed, PlaceError> {
    let Placing { fs, from, to } = placing;
    let error = match fs.rename(from, to, RenameFlags::NOREPLACE) {
        Ok(()) => return Ok(Placed::Renamed),
        Err(Errno::EXIST | Errno::NOTEMPTY) => return Err(PlaceError::Exists),
        Err(Errno::XDEV) => return Err(PlaceError::CrossDevice),
        Err(error) => error,
    };
    if require_private_stage {
        match fs.stat(from, false) {
            Ok(current) if Some(current.identity) == expected => {}
            Ok(_) => return Err(PlaceError::Changed),
            Err(Errno::NOENT) => return Err(PlaceError::Unconfirmed),
            Err(error) => return Err(PlaceError::Io(error)),
        }
    }
    rungs::fallback(placing, expected, error)
}

fn resolve<F: PlacementFs>(
    placing: &Placing<'_, '_, '_, '_, '_, F>,
    identity: Option<LocalFileIdentity>,
    error: Errno,
) -> Result<(), PlaceError> {
    let Placing { fs, from, to } = *placing;
    let Some(identity) = identity else {
        return Err(PlaceError::Io(error));
    };
    match (fs.stat(from, true), fs.stat(to, true)) {
        (Err(Errno::NOENT), Ok(target)) if target.identity == identity => Ok(()),
        (Ok(source), Err(Errno::NOENT)) if source.identity == identity => {
            Err(PlaceError::Io(error))
        }
        (Ok(source), Ok(target)) if source.identity == identity && target.identity != identity => {
            Err(PlaceError::Io(error))
        }
        _ => Err(PlaceError::Unconfirmed),
    }
}
