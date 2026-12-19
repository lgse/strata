// SPDX-License-Identifier: MIT

use std::{
    ffi::OsStr,
    io::Read,
    os::{
        fd::{AsFd, BorrowedFd},
        unix::ffi::OsStrExt,
    },
    path::{Path, PathBuf},
};

use gio::prelude::*;
use rustix::{
    fs::{Mode, OFlags},
    io::Errno,
};

use super::{
    await_cancellable, cancelled_local_operation,
    deferred_close::{self, WaitCancelled},
    fs_ops::{Entry, EntryStat, fs},
    holders, io_error,
    leftovers::Deadline,
    mount_profile::{identity_at, known_mount},
    native_fs::{
        self, Pinned, identity_at_path, open_local_parent_directory, os_error_text,
        trashed_identity,
    },
    probes, run_blocking, translated_io_error,
};
use crate::{
    adapters::{
        trash_restore::{decode_trashinfo_path_bytes, trash_root_from_files_path},
        trash_support::{TrashError, TrashFailure},
        volume::{SillyNames, mount_watch},
    },
    model::hidden_names::ForeignLeftover,
    services::{ExpectedSource, IdentityTraits, ItemIdentity, Proof},
};

const NOT_MOVED_REASON: &str = "Trash reported success, but the item was not moved";
pub(super) const MAX_TRASHINFO_BYTES: usize = 64 * 1024;

#[cfg(test)]
pub(super) async fn trash_entry(
    file: &gio::File,
    cancellable: &gio::Cancellable,
    deadline: &Deadline,
) -> Result<Option<ItemIdentity>, glib::Error> {
    trash_target(file, None, cancellable, deadline).await
}

pub(in crate::adapters) async fn trash_target(
    file: &gio::File,
    expected: Option<ExpectedSource>,
    cancellable: &gio::Cancellable,
    deadline: &Deadline,
) -> Result<Option<ItemIdentity>, glib::Error> {
    if let Some(path) = file.path().filter(|_| file.is_native()) {
        let (cancellable, deadline) = (cancellable.clone(), deadline.clone());
        return run_blocking(move || {
            trash_local_blocking(&path, expected.as_ref(), &cancellable, &deadline)
        })
        .await;
    }
    if let Some(expected) = expected {
        // GIO has no conditional trash. Check the remote ID at dispatch.
        if expected.key.uri_value().is_none()
            || !file.equal(&crate::adapters::gio_file_for_location(&expected.key))
        {
            return Err(probes::source_error());
        }
        let current = probes::sources(std::slice::from_ref(&expected.key), cancellable).await;
        cancellable.set_error_if_cancelled()?;
        if !matches!(current.as_slice(), [Ok(source)] if expected.proof(&source.expected) == Proof::Same)
        {
            return Err(probes::source_error());
        }
    }
    await_cancellable(file, cancellable, |file, cancellable, result| {
        file.trash_async(glib::Priority::DEFAULT, Some(cancellable), move |output| {
            result.resolve(output)
        });
    })
    .await
    .map(|()| None)
}

fn trash_local_blocking(
    path: &Path,
    expected: Option<&ExpectedSource>,
    cancellable: &gio::Cancellable,
    deadline: &Deadline,
) -> Result<Option<ItemIdentity>, glib::Error> {
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(errno_error(Errno::INVAL));
    };
    let parent = open_local_parent_directory(parent).map_err(io_error)?;
    let at = Entry::new(&parent, name);
    let stat = fs().stat(at, expected.is_some()).map_err(errno_error)?;
    let held = Held::take(at, stat, expected);
    if expected.is_some_and(|old| !probes::matches_source(old, at, &held.stat)) {
        return Err(source_changed());
    }
    verify_trash(at, path, &held, cancellable, deadline)
}

fn source_changed() -> glib::Error {
    // A stale source isn't a refusal of the FUSE Trash protocol.
    glib::Error::new(
        gio::IOErrorEnum::WrongEtag,
        probes::source_error().message(),
    )
}

pub(super) fn trash_verified(
    at: Entry<'_>,
    path: &Path,
    stat: &EntryStat,
    cancellable: &gio::Cancellable,
) -> Result<Option<ItemIdentity>, TrashError> {
    let held = Held::take(at, *stat, None);
    if !native_fs::unchanged(
        held.traits,
        stat.identity,
        stat.file_attributes(),
        &held.stat,
    ) {
        return Err(TrashError {
            failure: TrashFailure::Other,
            error: translated_io_error("The target changed while the operation was in progress"),
            child: None,
            refused: false,
        });
    }
    let mut trashed = None;
    crate::adapters::trash_support::verified_with_cleanup(path, || {
        trashed = verify_trash(at, path, &held, cancellable, &Deadline::default())?;
        Ok(())
    })?;
    Ok(trashed)
}

struct Held<'a> {
    stat: EntryStat,
    pin: Pinned,
    traits: IdentityTraits,
    expected: Option<&'a ExpectedSource>,
}

impl<'a> Held<'a> {
    fn take(at: Entry<'_>, stat: EntryStat, expected: Option<&'a ExpectedSource>) -> Self {
        let (_, capabilities) = known_mount(fs(), at.dir);
        let traits = capabilities.identity;
        let (stat, pin) =
            if capabilities.silly_names == Some(SillyNames::Renamed(ForeignLeftover::Nfs)) {
                (stat, Pinned::at(fs(), at, &stat, traits))
            } else {
                Pinned::hold(fs(), at).unwrap_or_else(|| (stat, Pinned::default()))
            };
        Self {
            stat,
            pin,
            traits,
            expected,
        }
    }

    fn revalidate(&self, path: &Path) -> Result<(), glib::Error> {
        let Some(expected) = self.expected else {
            return Ok(());
        };
        // GIO resolves the path again, so the original parent fd alone cannot vouch
        // for the entry after an ancestor was renamed or a symlink retargeted.
        let parent = open_local_parent_directory(path.parent().ok_or_else(source_changed)?)
            .map_err(|_| source_changed())?;
        let at = Entry::new(&parent, path.file_name().ok_or_else(source_changed)?);
        let current = fs().stat(at, true).map_err(|_| source_changed())?;
        if !probes::matches_source(expected, at, &current)
            || self.pin.holds(fs(), &current) == Some(false)
        {
            return Err(source_changed());
        }
        Ok(())
    }
}

fn verify_trash(
    at: Entry<'_>,
    path: &Path,
    held: &Held<'_>,
    cancellable: &gio::Cancellable,
    deadline: &Deadline,
) -> Result<Option<ItemIdentity>, glib::Error> {
    let Held {
        stat, pin, traits, ..
    } = held;
    let trashed = deferred_close::retry_folder_rename(
        fs(),
        at,
        deadline,
        &|| cancellable.is_cancelled(),
        |error: &glib::Error| error.matches(gio::IOErrorEnum::PermissionDenied),
        || fs().trash(path, cancellable, &|| held.revalidate(path)),
    );
    let trashed = match trashed {
        Ok(Ok(trashed)) => trashed,
        Ok(Err(error)) => return Err(still_open(at, error)),
        Err(WaitCancelled) => return Err(cancelled_local_operation()),
    };
    let still_there = |current: &EntryStat| {
        pin.holds(fs(), current).unwrap_or_else(|| {
            native_fs::unchanged(*traits, stat.identity, stat.kept_attributes(), current)
        })
    };
    if !trashed
        || fs()
            .stat(at, false)
            .is_ok_and(|current| still_there(&current))
    {
        return Err(glib::Error::new(
            gio::IOErrorEnum::NotSupported,
            &crate::i18n::tr(NOT_MOVED_REASON),
        ));
    }
    Ok(match pin.location() {
        Some(location) if !in_trash(&location) => trashed_instead(path),
        _ => Some(trashed_identity(stat, identity_at(fs(), at.dir))),
    })
}

fn in_trash(location: &Path) -> bool {
    trash_root_from_files_path(location).is_some_and(|root| {
        let name = root.file_name().map(OsStr::as_bytes).unwrap_or_default();
        name == b"Trash"
            || name.starts_with(b".Trash-")
            || root.parent().and_then(Path::file_name) == Some(OsStr::new(".Trash"))
    })
}

fn trashed_instead(path: &Path) -> Option<ItemIdentity> {
    let uid = rustix::process::getuid().as_raw();
    let mut roots = vec![(glib::user_data_dir().join("Trash"), None)];
    if let Some(mount) = mount_watch::latest().mount_point_for(path) {
        roots.push((
            mount.join(".Trash").join(uid.to_string()),
            Some(mount.to_path_buf()),
        ));
        roots.push((
            mount.join(format!(".Trash-{uid}")),
            Some(mount.to_path_buf()),
        ));
    }
    trashed_instead_in(&roots, path)
}

pub(super) fn trashed_instead_in(
    roots: &[(PathBuf, Option<PathBuf>)],
    path: &Path,
) -> Option<ItemIdentity> {
    let mut newest: Option<(Vec<u8>, PathBuf)> = None;
    let mut tied = false;
    for (root, topdir) in roots {
        let info_root = root.join("info");
        let Ok(info_dir) = rustix::fs::open(
            &info_root,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        ) else {
            continue;
        };
        let Ok(infos) = std::fs::read_dir(&info_root) else {
            continue;
        };
        let files_root = root.join("files");
        let scan = TrashRootScan {
            info_dir: info_dir.as_fd(),
            files_root: &files_root,
            topdir: topdir.as_deref(),
            target: path,
        };
        for entry in infos.flatten() {
            let Some((date, candidate)) = scan.candidate(&entry.file_name()) else {
                continue;
            };
            match &newest {
                Some((newest_date, _)) if *newest_date > date => {}
                Some((newest_date, _)) if *newest_date == date => tied = true,
                _ => {
                    newest = Some((date, candidate));
                    tied = false;
                }
            }
        }
    }
    identity_at_path(&newest.filter(|_| !tied)?.1)
}

struct TrashRootScan<'a> {
    info_dir: BorrowedFd<'a>,
    files_root: &'a Path,
    topdir: Option<&'a Path>,
    target: &'a Path,
}

impl TrashRootScan<'_> {
    fn candidate(&self, entry_name: &OsStr) -> Option<(Vec<u8>, PathBuf)> {
        let file_name = entry_name.as_bytes().strip_suffix(b".trashinfo")?;
        if matches!(file_name, b"" | b"." | b"..") {
            return None;
        }
        let info = read_trashinfo(self.info_dir, entry_name)?;
        let (recorded, date) = parse_trashinfo(&info)?;
        let recorded = match self.topdir {
            _ if recorded.is_absolute() => recorded,
            Some(topdir) => topdir.join(recorded),
            None => return None,
        };
        if recorded != self.target {
            return None;
        }
        let candidate = self.files_root.join(OsStr::from_bytes(file_name));
        std::fs::symlink_metadata(&candidate).ok()?;
        Some((date, candidate))
    }
}

pub(in crate::adapters) fn read_trashinfo_at(info_path: &Path) -> Option<String> {
    let info_dir = rustix::fs::open(
        info_path.parent()?,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .ok()?;
    let bytes = read_trashinfo(info_dir.as_fd(), info_path.file_name()?)?;
    String::from_utf8(bytes).ok()
}

/// Never follows a symlink or blocks on a FIFO or device placed in `Trash/info`.
fn read_trashinfo(info_dir: BorrowedFd<'_>, name: &OsStr) -> Option<Vec<u8>> {
    let fd = rustix::fs::openat(
        info_dir,
        name,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .ok()?;
    let file = std::fs::File::from(fd);
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() || metadata.len() > MAX_TRASHINFO_BYTES as u64 {
        return None;
    }
    let mut bytes = Vec::new();
    let limit = u64::try_from(MAX_TRASHINFO_BYTES + 1).ok()?;
    file.take(limit).read_to_end(&mut bytes).ok()?;
    (bytes.len() <= MAX_TRASHINFO_BYTES).then_some(bytes)
}

fn parse_trashinfo(info: &[u8]) -> Option<(PathBuf, Vec<u8>)> {
    let mut in_trash_info = false;
    let mut path = None;
    let mut date = None;
    for raw_line in info.split(|&byte| byte == b'\n') {
        let line = raw_line.strip_suffix(b"\r").unwrap_or(raw_line);
        if line.starts_with(b"[") && line.ends_with(b"]") {
            if in_trash_info {
                break;
            }
            in_trash_info = line == b"[Trash Info]";
            continue;
        }
        if !in_trash_info {
            continue;
        }
        if path.is_none()
            && let Some(raw_path) = line.strip_prefix(b"Path=")
        {
            path = Some(decode_trashinfo_path_bytes(raw_path)?);
        } else if date.is_none()
            && let Some(raw_date) = line.strip_prefix(b"DeletionDate=")
        {
            let trimmed = raw_date.trim_ascii();
            if trimmed.is_empty() {
                return None;
            }
            date = Some(trimmed.to_vec());
        }
    }
    Some((path?, date?))
}

fn still_open(at: Entry<'_>, error: glib::Error) -> glib::Error {
    let errno = match error.kind::<gio::IOErrorEnum>() {
        Some(gio::IOErrorEnum::PermissionDenied) => Errno::ACCESS,
        Some(gio::IOErrorEnum::Busy) => Errno::BUSY,
        _ => return error,
    };
    match holders::refused_rename(fs(), at, errno) {
        Some(reason) => glib::Error::new(gio::IOErrorEnum::Failed, &reason),
        None => error,
    }
}

pub(super) fn errno_error(error: Errno) -> glib::Error {
    glib::Error::new(
        gio::io_error_from_errno(error.raw_os_error()),
        &os_error_text(error),
    )
}
