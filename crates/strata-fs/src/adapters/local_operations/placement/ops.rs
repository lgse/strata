// SPDX-License-Identifier: MIT

use std::{
    ffi::{OsStr, OsString},
    ops::ControlFlow,
    os::fd::{AsFd, BorrowedFd, OwnedFd},
    path::Path,
};

use rustix::{
    fs::{AtFlags, Mode, OFlags, RenameFlags},
    io::Errno,
};

use super::{
    super::{
        fs_ops::{Entry, EntryStat, FsOps},
        leftovers::{self, Deadline, Refused},
        mount_profile,
    },
    PlaceError,
    mount::{Probed, probe_with},
};
use crate::{
    adapters::volume::{MountCapabilities, MountKey, learn_mount_capability, mount_capabilities},
    model::hidden_names::HiddenName,
    services::IdentityTraits,
};

/// A directory handle paired with an entry name, decoupled from OS file descriptors.
pub(in crate::adapters::local_operations) struct PlaceEntry<'a, D: Copy> {
    pub dir: D,
    pub name: &'a OsStr,
}

impl<D: Copy> Clone for PlaceEntry<'_, D> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<D: Copy> Copy for PlaceEntry<'_, D> {}

impl<'a, D: Copy> PlaceEntry<'a, D> {
    pub(in crate::adapters::local_operations) fn new(dir: D, name: &'a OsStr) -> Self {
        Self { dir, name }
    }
}

/// Narrow filesystem and mount-capability interface used by `placement::place`.
///
/// Production code adapts `&dyn FsOps` via [`OpsFs`]; verification tests run the
/// same production `placement::place` code against an in-memory adversarial model.
pub(in crate::adapters::local_operations) trait PlacementFs {
    type Dir<'a>: Copy;
    type OwnedDir;
    type CreatedFile;
    type Pin;
    type MountId: Copy;

    fn borrow_dir(owned: &Self::OwnedDir) -> Self::Dir<'_>;

    fn rename(
        &self,
        from: PlaceEntry<'_, Self::Dir<'_>>,
        to: PlaceEntry<'_, Self::Dir<'_>>,
        flags: RenameFlags,
    ) -> Result<(), Errno>;
    fn link(
        &self,
        from: PlaceEntry<'_, Self::Dir<'_>>,
        to: PlaceEntry<'_, Self::Dir<'_>>,
    ) -> Result<(), Errno>;
    fn unlink(&self, at: PlaceEntry<'_, Self::Dir<'_>>, flags: AtFlags) -> Result<(), Errno>;
    fn mkdir(&self, at: PlaceEntry<'_, Self::Dir<'_>>, mode: Mode) -> Result<(), Errno>;
    fn symlink(&self, target: &OsStr, at: PlaceEntry<'_, Self::Dir<'_>>) -> Result<(), Errno>;
    fn readlink(&self, at: PlaceEntry<'_, Self::Dir<'_>>) -> Result<OsString, Errno>;
    fn stat(&self, at: PlaceEntry<'_, Self::Dir<'_>>, force_sync: bool)
    -> Result<EntryStat, Errno>;
    fn stat_dir(&self, dir: Self::Dir<'_>) -> Result<EntryStat, Errno>;
    fn stat_file(&self, file: &Self::CreatedFile) -> Result<EntryStat, Errno>;
    fn pin_entry(&self, at: PlaceEntry<'_, Self::Dir<'_>>) -> Result<Self::Pin, Errno>;
    fn stat_pin(&self, pin: &Self::Pin) -> Result<EntryStat, Errno>;
    fn open_parent(&self, dir: Self::Dir<'_>) -> Result<Self::OwnedDir, Errno>;
    fn create_exclusive(
        &self,
        at: PlaceEntry<'_, Self::Dir<'_>>,
        mode: Mode,
    ) -> Result<Self::CreatedFile, Errno>;
    fn dir_is_empty(&self, dir: PlaceEntry<'_, Self::Dir<'_>>) -> Result<bool, Errno>;
    fn dir_contains_name(&self, dir: Self::Dir<'_>, name: &OsStr) -> Result<bool, Errno>;
    fn fresh_hidden_name(&self, hidden: HiddenName, attempt: usize) -> OsString;

    fn mount_id(&self, dir: Self::Dir<'_>) -> Self::MountId;
    fn mount_capabilities(&self, key: Self::MountId) -> MountCapabilities;
    fn known_mount(&self, dir: Self::Dir<'_>, key: Self::MountId) -> MountCapabilities;
    fn identity_at(&self, dir: Self::Dir<'_>) -> IdentityTraits;
    fn learn_mount_capability(
        &self,
        key: Self::MountId,
        learn: &mut dyn FnMut(&mut MountCapabilities),
    );
    fn probe_mount(
        &self,
        dir: Self::Dir<'_>,
        renames: bool,
        links: bool,
        folders: bool,
    ) -> Result<Probed, Errno>
    where
        Self: Sized,
    {
        probe_with(self, dir, renames, links, folders)
    }
}

/// Extension of [`PlacementFs`] for set-aside, exchange, and case-only rename protocols.
pub(in crate::adapters::local_operations) trait AsideFs:
    PlacementFs
{
    fn open_beneath(&self, dir: Self::Dir<'_>, name: &OsStr) -> Result<Self::OwnedDir, PlaceError>;
    fn open_dir(&self, at: PlaceEntry<'_, Self::Dir<'_>>) -> Result<Self::OwnedDir, Errno>;
    fn chmod_dir(&self, dir: Self::Dir<'_>, mode: u32) -> Result<(), Errno>;
    fn remove_originals_dir(
        &self,
        dir: Self::Dir<'_>,
        name: &OsStr,
        held: Self::Dir<'_>,
    ) -> Result<(), Refused>;
    fn exchange_fs_allowed(&self, dir: Self::Dir<'_>) -> bool;
    fn visit_dir_names(
        &self,
        dir: Self::Dir<'_>,
        visit: &mut dyn FnMut(&OsStr) -> ControlFlow<()>,
    ) -> Result<(), Errno>;
}

#[derive(Clone, Copy)]
pub(super) struct OpsFs<'a>(pub(super) &'a dyn FsOps);

impl<'a> From<Entry<'a>> for PlaceEntry<'a, BorrowedFd<'a>> {
    fn from(entry: Entry<'a>) -> Self {
        Self {
            dir: entry.dir,
            name: entry.name,
        }
    }
}

fn raw<'a>(dir: BorrowedFd<'a>, name: &'a OsStr) -> Entry<'a> {
    Entry { dir, name }
}

impl PlacementFs for OpsFs<'_> {
    type Dir<'a> = BorrowedFd<'a>;
    type OwnedDir = OwnedFd;
    type CreatedFile = OwnedFd;
    type Pin = OwnedFd;
    type MountId = MountKey;

    fn borrow_dir(owned: &Self::OwnedDir) -> Self::Dir<'_> {
        owned.as_fd()
    }

    fn rename(
        &self,
        from: PlaceEntry<'_, BorrowedFd<'_>>,
        to: PlaceEntry<'_, BorrowedFd<'_>>,
        flags: RenameFlags,
    ) -> Result<(), Errno> {
        self.0
            .rename(raw(from.dir, from.name), raw(to.dir, to.name), flags)
    }

    fn link(
        &self,
        from: PlaceEntry<'_, BorrowedFd<'_>>,
        to: PlaceEntry<'_, BorrowedFd<'_>>,
    ) -> Result<(), Errno> {
        self.0.link(raw(from.dir, from.name), raw(to.dir, to.name))
    }

    fn unlink(&self, at: PlaceEntry<'_, BorrowedFd<'_>>, flags: AtFlags) -> Result<(), Errno> {
        self.0.unlink(raw(at.dir, at.name), flags)
    }

    fn mkdir(&self, at: PlaceEntry<'_, BorrowedFd<'_>>, mode: Mode) -> Result<(), Errno> {
        self.0.mkdir(raw(at.dir, at.name), mode)
    }

    fn symlink(&self, target: &OsStr, at: PlaceEntry<'_, BorrowedFd<'_>>) -> Result<(), Errno> {
        self.0.symlink(target, raw(at.dir, at.name))
    }

    fn readlink(&self, at: PlaceEntry<'_, BorrowedFd<'_>>) -> Result<OsString, Errno> {
        self.0.readlink(raw(at.dir, at.name))
    }

    fn stat(
        &self,
        at: PlaceEntry<'_, BorrowedFd<'_>>,
        force_sync: bool,
    ) -> Result<EntryStat, Errno> {
        self.0.stat(raw(at.dir, at.name), force_sync)
    }

    fn stat_dir(&self, dir: BorrowedFd<'_>) -> Result<EntryStat, Errno> {
        self.0.stat_fd(dir)
    }

    fn stat_file(&self, file: &OwnedFd) -> Result<EntryStat, Errno> {
        self.0.stat_fd(file.as_fd())
    }

    fn pin_entry(&self, at: PlaceEntry<'_, BorrowedFd<'_>>) -> Result<OwnedFd, Errno> {
        self.0.open_at(
            raw(at.dir, at.name),
            OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
            None,
        )
    }

    fn stat_pin(&self, pin: &OwnedFd) -> Result<EntryStat, Errno> {
        self.0.stat_fd(pin.as_fd())
    }

    fn open_parent(&self, dir: BorrowedFd<'_>) -> Result<OwnedFd, Errno> {
        self.0.open_parent(dir)
    }

    fn create_exclusive(
        &self,
        at: PlaceEntry<'_, BorrowedFd<'_>>,
        mode: Mode,
    ) -> Result<OwnedFd, Errno> {
        self.0.create_exclusive(raw(at.dir, at.name), mode)
    }

    fn dir_is_empty(&self, dir: PlaceEntry<'_, BorrowedFd<'_>>) -> Result<bool, Errno> {
        self.0
            .names(raw(dir.dir, dir.name))
            .map(|names| names.is_empty())
    }

    fn dir_contains_name(&self, dir: BorrowedFd<'_>, name: &OsStr) -> Result<bool, Errno> {
        self.0
            .names(raw(dir, OsStr::new(".")))
            .map(|names| names.iter().any(|entry| entry == name))
    }

    fn fresh_hidden_name(&self, hidden: HiddenName, _attempt: usize) -> OsString {
        hidden.fresh()
    }

    fn mount_id(&self, dir: BorrowedFd<'_>) -> MountKey {
        self.0.mount_key(dir)
    }

    fn mount_capabilities(&self, key: MountKey) -> MountCapabilities {
        mount_capabilities(key)
    }

    fn known_mount(&self, dir: BorrowedFd<'_>, key: MountKey) -> MountCapabilities {
        mount_profile::known(self.0, dir, key)
    }

    fn identity_at(&self, dir: BorrowedFd<'_>) -> IdentityTraits {
        mount_profile::identity_at(self.0, dir)
    }

    fn learn_mount_capability(&self, key: MountKey, learn: &mut dyn FnMut(&mut MountCapabilities)) {
        learn_mount_capability(key, |capabilities| learn(capabilities));
    }
}

impl AsideFs for OpsFs<'_> {
    fn open_beneath(&self, dir: BorrowedFd<'_>, name: &OsStr) -> Result<OwnedFd, PlaceError> {
        super::aside::open_beneath(self.0, dir, Path::new(name))
    }

    fn open_dir(&self, at: PlaceEntry<'_, BorrowedFd<'_>>) -> Result<OwnedFd, Errno> {
        self.0.open_dir(raw(at.dir, at.name))
    }

    fn chmod_dir(&self, dir: BorrowedFd<'_>, mode: u32) -> Result<(), Errno> {
        self.0.chmod_fd(dir, mode)
    }

    fn remove_originals_dir(
        &self,
        dir: BorrowedFd<'_>,
        name: &OsStr,
        held: BorrowedFd<'_>,
    ) -> Result<(), Refused> {
        leftovers::remove_held_folder(self.0, raw(dir, name), held, &Deadline::default(), &|| {
            false
        })
    }

    fn exchange_fs_allowed(&self, dir: BorrowedFd<'_>) -> bool {
        super::exchange::fs_supports_exchange(self.0, dir)
    }

    fn visit_dir_names(
        &self,
        dir: BorrowedFd<'_>,
        visit: &mut dyn FnMut(&OsStr) -> ControlFlow<()>,
    ) -> Result<(), Errno> {
        let names = self.0.names(raw(dir, OsStr::new(".")))?;
        for name in &names {
            if visit(name).is_break() {
                break;
            }
        }
        Ok(())
    }
}
