// SPDX-License-Identifier: MIT

#[cfg(kani)]
mod kani_proofs;

use std::{
    ffi::OsStr,
    os::fd::{AsFd, BorrowedFd, OwnedFd},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use rustix::{fs::Mode, io::Errno};

use super::{Mount, data::kernel, stage};
use crate::adapters::{
    local_operations::{
        fs_ops::{Entry, FsOps, OffMain},
        io_error,
        native_fs::{open_local_parent_directory, os_error_detail},
    },
    volume::{Family, FuseFormat, MountKey},
};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct Plan {
    each_file: bool,
    sync_fs: bool,
    sync_dir: bool,
}

impl Plan {
    fn of_parts(family: Family, fuse_format: Option<FuseFormat>, kernel: (u32, u32, u32)) -> Self {
        let mut plan = match family {
            Family::Fat | Family::Ntfs3 => Self {
                sync_fs: true,
                sync_dir: true,
                ..Self::default()
            },
            // Without FUSE_SYNCFS, `syncfs` writes back the device's cache
            // but flushes nothing. ntfs-3g and exfat-fuse sync and flush their
            // whole device for a folder's `fsync`, which reaches every file.
            Family::Fuse if fuse_format.is_some() => Self {
                sync_fs: true,
                sync_dir: true,
                ..Self::default()
            },
            // Other daemons are reached by a file's `fsync`, and by a
            // folder's for the names published after the files were synced.
            Family::Fuse => Self {
                each_file: true,
                sync_dir: true,
                ..Self::default()
            },
            // Only a file's `fsync` reaches the server, as an SMB FLUSH.
            Family::Smb => Self {
                each_file: true,
                ..Self::default()
            },
            Family::Other => Self {
                each_file: true,
                sync_fs: true,
                ..Self::default()
            },
            _ => Self {
                sync_fs: true,
                ..Self::default()
            },
        };
        // Before Linux 5.8, `syncfs` reports no writeback errors.
        if kernel < (5, 8, 0) {
            plan.each_file = true;
        }
        plan
    }

    fn of(mount: &Mount) -> Self {
        Self::of_parts(mount.family, mount.fuse_format, kernel())
    }

    fn reach_with<S: BarrierSync>(self, removable: bool, sync: &mut S) -> Result<(), S::Error> {
        // FAT and ntfs3 report lost renames only from the folder's fsync, and their
        // sync_fs leaves the device cache unflushed, so the folder is synced around it.
        if self.sync_dir && self.sync_fs {
            sync.sync_dir()?;
        }
        if self.sync_fs {
            sync.sync_fs()?;
        }
        if self.sync_dir || removable {
            sync.sync_dir()?;
        }
        Ok(())
    }
}

trait BarrierSync {
    type Error;

    fn sync_dir(&mut self) -> Result<(), Self::Error>;
    fn sync_fs(&mut self) -> Result<(), Self::Error>;
}

struct RealBarrierSync<'a> {
    fs: &'a dyn FsOps,
    dir: BorrowedFd<'a>,
}

impl BarrierSync for RealBarrierSync<'_> {
    type Error = Errno;

    fn sync_dir(&mut self) -> Result<(), Errno> {
        self.fs.sync_dir(self.dir)
    }

    fn sync_fs(&mut self) -> Result<(), Errno> {
        self.fs.sync_fs(self.dir)
    }
}

trait OpenBarrierFs {
    type Dir;
    type Fd;
    type PinError;

    fn pin(&self, folder: &Self::Dir) -> Result<Self::Fd, Self::PinError>;
    fn mount_key(&self, fd: &Self::Fd) -> MountKey;
    fn mount_info(&self, fd: &Self::Fd) -> (Family, Plan);
    fn open_dir(&self, fd: &Self::Fd) -> Result<Self::Fd, Errno>;
    fn open_tmpfile(&self, fd: &Self::Fd) -> Result<Self::Fd, Errno>;
}

#[derive(Debug, Eq, PartialEq)]
enum OpenFdError<P> {
    Pin(P),
    Open(Errno),
}

fn open_barrier_fd_with<F: OpenBarrierFs>(
    fs: &F,
    ancestors: impl IntoIterator<Item = F::Dir>,
) -> Result<F::Fd, OpenFdError<F::PinError>> {
    let mut first: Option<(MountKey, Family, Plan, F::Fd)> = None;
    for folder in ancestors {
        let pinned = fs.pin(&folder).map_err(OpenFdError::Pin)?;
        let here = fs.mount_key(&pinned);
        let (family, plan) = match &first {
            Some((key, _, _, _)) if *key != here => break,
            Some((_, family, plan, _)) => (*family, *plan),
            None => fs.mount_info(&pinned),
        };
        // Only flushing a folder or its filesystem reads it.
        if !plan.sync_fs && !plan.sync_dir {
            return Ok(pinned);
        }
        match fs.open_dir(&pinned) {
            Ok(dir) => return Ok(dir),
            // A mount that requires `fsync` on the target directory cannot
            // substitute an ancestor fd, which would sync the wrong folder.
            Err(Errno::ACCESS) if plan.sync_dir => return Err(OpenFdError::Open(Errno::ACCESS)),
            Err(Errno::ACCESS) => {}
            Err(error) => return Err(OpenFdError::Open(error)),
        }
        if first.is_none() {
            first = Some((here, family, plan, pinned));
        }
    }
    // Where no folder of the mount can be read, the destination still
    // takes an unnamed file, which `syncfs` accepts.
    if let Some((_, family, plan, pinned)) = &first
        && !plan.sync_dir
        && stage::tmpfile_allowed(*family)
        && let Ok(file) = fs.open_tmpfile(pinned)
    {
        return Ok(file);
    }
    Err(OpenFdError::Open(Errno::ACCESS))
}

struct RealOpenBarrierFs<'a>(&'a dyn FsOps);

impl<'a> OpenBarrierFs for RealOpenBarrierFs<'a> {
    type Dir = &'a Path;
    type Fd = OwnedFd;
    type PinError = String;

    fn pin(&self, folder: &Self::Dir) -> Result<Self::Fd, Self::PinError> {
        open_local_parent_directory(folder)
    }

    fn mount_key(&self, fd: &Self::Fd) -> MountKey {
        self.0.mount_key(fd.as_fd())
    }

    fn mount_info(&self, fd: &Self::Fd) -> (Family, Plan) {
        let mount = Mount::new(self.0, fd.as_fd());
        (mount.family, Plan::of(&mount))
    }

    fn open_dir(&self, fd: &Self::Fd) -> Result<Self::Fd, Errno> {
        self.0.open_dir(Entry {
            dir: fd.as_fd(),
            name: OsStr::new("."),
        })
    }

    fn open_tmpfile(&self, fd: &Self::Fd) -> Result<Self::Fd, Errno> {
        self.0.open_tmpfile(fd.as_fd(), Mode::from_raw_mode(0o600))
    }
}

pub(super) fn each_file(mount: &Mount) -> bool {
    Plan::of(mount).each_file
}

static OPENED: AtomicU64 = AtomicU64::new(0);

pub(in crate::adapters::local_operations) struct Barrier {
    dir: OffMain<OwnedFd>,
    pub path: PathBuf,
    pub key: MountKey,
    plan: Plan,
    opened: u64,
}

impl Barrier {
    pub(super) fn open(fs: &dyn FsOps, path: &Path) -> Result<Self, glib::Error> {
        let could_not_open = |error: Errno| {
            io_error(rust_i18n::t!(
                "Could not safely open %{path}: %{error}",
                path = path.display(),
                error = os_error_detail(error)
            ))
        };
        let fd =
            open_barrier_fd_with(&RealOpenBarrierFs(fs), path.ancestors()).map_err(|error| {
                match error {
                    OpenFdError::Pin(message) => io_error(message),
                    OpenFdError::Open(errno) => could_not_open(errno),
                }
            })?;
        Ok(Self::opened(fs, fd, path.to_path_buf()))
    }

    pub(super) fn at(fs: &dyn FsOps, dir: BorrowedFd<'_>, path: PathBuf) -> Result<Self, Errno> {
        let dir = fs.open_dir(Entry {
            dir,
            name: OsStr::new("."),
        })?;
        Ok(Self::opened(fs, dir, path))
    }

    fn opened(fs: &dyn FsOps, dir: OwnedFd, path: PathBuf) -> Self {
        let mount = Mount::new(fs, dir.as_fd());
        Self {
            dir: OffMain::new(dir),
            path,
            key: mount.key,
            plan: Plan::of(&mount),
            opened: OPENED.fetch_add(1, Ordering::Relaxed),
        }
    }

    pub(in crate::adapters::local_operations) fn syncs_each_file(&self) -> bool {
        self.plan.each_file
    }

    pub(in crate::adapters::local_operations) fn flushes(&self) -> bool {
        self.plan.sync_fs || self.plan.sync_dir
    }

    /// Whether `self` and `other` cover the same durability target so the
    /// earlier barrier can replace the later one without dropping a folder fsync.
    pub(in crate::adapters::local_operations) fn covers_same_target(&self, other: &Self) -> bool {
        self.key == other.key
            && (!(self.plan.sync_dir || other.plan.sync_dir) || self.path == other.path)
    }

    /// Whether this was opened first, so it reports every error `other` would.
    pub(in crate::adapters::local_operations) fn precedes(&self, other: &Self) -> bool {
        self.opened < other.opened
    }

    pub(super) fn reach(&self, fs: &dyn FsOps, removable: bool) -> Result<(), Errno> {
        let mut sync = RealBarrierSync {
            fs,
            dir: self.dir.as_fd(),
        };
        self.plan.reach_with(removable, &mut sync)
    }
}
