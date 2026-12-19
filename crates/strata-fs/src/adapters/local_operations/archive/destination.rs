// SPDX-License-Identifier: MIT

#[cfg(test)]
mod tests;

use std::{
    collections::HashMap,
    ffi::{OsStr, OsString},
    iter,
    os::{
        fd::{AsFd, BorrowedFd, OwnedFd},
        unix::ffi::OsStrExt,
    },
    path::{Path, PathBuf},
    rc::Rc,
    time::{SystemTime, UNIX_EPOCH},
};

use rustix::{
    fs::{AtFlags, FileType, Mode, OFlags, ResolveFlags},
    io::Errno,
};

use super::super::{
    copy_engine::{holds_no_links, refusal_reason, refuses_name, refuses_node, taken},
    fs_ops::{Entry, EntryStat, fs},
    mount_profile::{FolderRules, NamePolicy, Site, known_mount},
    names::{
        fix::{Fixed, fix_name},
        numbered_name, stricter_names, with_number,
    },
    native_fs::{LocalFileIdentity, retry_local_open},
    placement::{
        NUMBERED_NAME_ATTEMPTS, PlaceError, creation_error, open_beneath, place,
        remove_if_unchanged, reserve_hidden_name,
    },
    placement_reason,
};
use super::{ArchiveError, extraction::MemberMetadata};
use crate::{
    adapters::volume::{Family, NameLimit, Strictness},
    model::{ArchiveFormat, hidden_names::HiddenName},
    services::{NameMode, RenameCause, error_detail},
};

/// Reading procfs avoids a process-global umask(2) race in the multithreaded GUI.
pub(super) fn process_umask() -> u32 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|status| {
            status.lines().find_map(|line| {
                line.strip_prefix("Umask:")
                    .and_then(|value| u32::from_str_radix(value.trim(), 8).ok())
            })
        })
        .unwrap_or(0o022)
}

pub(super) fn permission_bits(mode: u32) -> u32 {
    mode & 0o777
}

fn timestamps(modified: SystemTime) -> Option<rustix::fs::Timestamps> {
    let since_epoch = modified.duration_since(UNIX_EPOCH).ok()?;
    Some(rustix::fs::Timestamps {
        last_access: rustix::fs::Timespec {
            tv_sec: 0,
            tv_nsec: rustix::fs::UTIME_OMIT,
        },
        last_modification: rustix::fs::Timespec {
            tv_sec: i64::try_from(since_epoch.as_secs()).ok()?,
            tv_nsec: since_epoch.subsec_nanos().into(),
        },
    })
}

const FUSE_SUPER_MAGIC: rustix::fs::FsWord = 0x6573_5546;

/// FAT and some network/FUSE mounts cannot store Unix permissions or timestamps.
fn best_effort(result: rustix::io::Result<()>) -> rustix::io::Result<()> {
    match result {
        Err(rustix::io::Errno::PERM | rustix::io::Errno::OPNOTSUPP | rustix::io::Errno::INVAL) => {
            Ok(())
        }
        result => result,
    }
}

fn time_parts(time: rustix::fs::Timespec) -> (i64, u32) {
    (time.tv_sec, time.tv_nsec as u32)
}

fn set_times(file: BorrowedFd<'_>, times: &rustix::fs::Timestamps) -> rustix::io::Result<()> {
    fs().set_times_fd(
        file,
        time_parts(times.last_access),
        time_parts(times.last_modification),
    )
}

/// True when `name` is only the archive root (`.`, `./`, `././`, or the same name with `\`).
pub(super) fn names_archive_root(name: impl AsRef<OsStr>) -> bool {
    Path::new(OsStr::from_bytes(&slash_separated(name.as_ref()))) == Path::new(".")
}

fn slash_separated(name: &OsStr) -> Vec<u8> {
    name.as_bytes()
        .iter()
        .map(|byte| if *byte == b'\\' { b'/' } else { *byte })
        .collect()
}

/// Clamp parent traversal at the extraction root so one such member does not abort the archive.
pub(super) fn sanitized_archive_path(name: impl AsRef<OsStr>) -> Result<PathBuf, String> {
    let path = clamped_archive_path(&name)?;
    if path.as_os_str().is_empty() {
        let name = name.as_ref().to_string_lossy();
        return Err(
            rust_i18n::t!("Refusing empty archive path: %{name}", name = name).into_owned(),
        );
    }
    Ok(path)
}

/// Empty for a name that resolves to the extraction root, such as the `.` of `./member`.
pub(super) fn clamped_archive_path(name: impl AsRef<OsStr>) -> Result<PathBuf, String> {
    let native = name.as_ref();
    let name = native.to_string_lossy();
    let normalized = slash_separated(native);
    if normalized.is_empty() || normalized.starts_with(b"/") || normalized.contains(&0) {
        return Err(unsafe_archive_path(&name));
    }

    let mut path = PathBuf::new();
    for component in normalized.split(|byte| *byte == b'/') {
        match component {
            b"" | b"." => {}
            b".." => {
                path.pop();
            }
            bytes
                if path.as_os_str().is_empty()
                    && bytes.len() >= 2
                    && bytes[0].is_ascii_alphabetic()
                    && bytes[1] == b':' =>
            {
                return Err(unsafe_archive_path(&name));
            }
            _ => path.push(OsStr::from_bytes(component)),
        }
    }
    Ok(path)
}

fn unsafe_archive_path(name: &str) -> String {
    rust_i18n::t!("Refusing unsafe archive path: %{name}", name = name).into_owned()
}

fn staging_creation_failed(error: &str) -> String {
    rust_i18n::t!(
        "Could not create the extraction staging folder: %{error}",
        error = error
    )
    .into_owned()
}

// vfat answers `EPERM`, exfat-fuse `ENOSYS` and SMB `EOPNOTSUPP`.
fn holds_no_hard_links(error: Errno) -> bool {
    error == Errno::PERM || holds_no_links(error)
}

fn errno_text(error: rustix::io::Errno) -> String {
    crate::services::io_error_message(&error.into())
}

fn errno_detail(error: rustix::io::Errno) -> String {
    crate::services::io_error_detail(&error.into())
}

fn no_file_name() -> String {
    crate::i18n::tr("Archive entry has no file name")
}

fn staging_removal_failed(error: rustix::io::Errno) -> String {
    rust_i18n::t!(
        "Could not remove the extraction staging folder: %{error}",
        error = errno_detail(error)
    )
    .into_owned()
}

fn modification_time_failed(path: &Path, error: rustix::io::Errno) -> String {
    rust_i18n::t!(
        "Could not restore the modification time of “%{path}”: %{error}",
        path = path.display(),
        error = errno_detail(error)
    )
    .into_owned()
}

fn no_available_name(name: &OsStr) -> String {
    rust_i18n::t!(
        "Could not find an available extraction name for %{name}",
        name = name.to_string_lossy()
    )
    .into_owned()
}

pub(super) fn archive_stem(archive_name: &str) -> &str {
    ArchiveFormat::stem(archive_name)
}

/// Pinned roots and NOFOLLOW traversal prevent symlink swaps from redirecting writes.
pub(super) struct ExtractionDestination {
    root: OwnedFd,
    names: MemberNames,
}

impl ExtractionDestination {
    pub(super) fn open(path: &Path) -> Result<Self, String> {
        let relative = path
            .strip_prefix("/")
            .map_err(|_| crate::i18n::tr("Extraction destination must use an absolute path"))?;
        let filesystem_root = fs()
            .open_path(
                OsStr::new("/"),
                rustix::fs::OFlags::PATH
                    | rustix::fs::OFlags::DIRECTORY
                    | rustix::fs::OFlags::CLOEXEC,
                rustix::fs::Mode::empty(),
            )
            .map_err(|error| {
                rust_i18n::t!(
                    "Could not open the filesystem root: %{error}",
                    error = errno_detail(error)
                )
                .into_owned()
            })?;
        let relative = if relative.as_os_str().is_empty() {
            Path::new(".")
        } else {
            relative
        };
        let root = fs()
            .open_at(
                Entry::new(&filesystem_root, relative.as_os_str()),
                rustix::fs::OFlags::RDONLY
                    | rustix::fs::OFlags::DIRECTORY
                    | rustix::fs::OFlags::CLOEXEC,
                rustix::fs::Mode::empty(),
                Some(rustix::fs::ResolveFlags::IN_ROOT | rustix::fs::ResolveFlags::NO_MAGICLINKS),
            )
            .map_err(|error| {
                rust_i18n::t!(
                    "Could not open extraction destination: %{error}",
                    error = errno_detail(error)
                )
                .into_owned()
            })?;
        let names = MemberNames::of(root.as_fd());
        Ok(Self { root, names })
    }

    pub(super) fn create_staging(&self) -> Result<(OsString, Self), String> {
        let parent_stat = fs()
            .stat_fd(self.root.as_fd())
            .map_err(|error| staging_creation_failed(&errno_detail(error)))?;
        let posix_ownership = has_posix_ownership(self.root.as_fd());
        let (name, identity) = reserve_hidden_name(HiddenName::Extraction, |name| {
            let entry = Entry::new(&self.root, name);
            fs().mkdir(entry, Mode::from_raw_mode(0o700))
                .map_err(creation_error)?;
            match fs().stat(entry, false) {
                Ok(stat) if verify_created_staging(&parent_stat, posix_ownership, &stat) => {
                    Ok(stat.identity)
                }
                Ok(_) => Err(PlaceError::Changed),
                Err(error) => {
                    let _ = fs().unlink(entry, AtFlags::REMOVEDIR);
                    Err(PlaceError::Io(error))
                }
            }
        })
        .map_err(|error| staging_creation_failed(&error_detail(placement_reason(error))))?;
        // `O_PATH` opens nothing on the server: an SMB server keeps a folder this client still
        // has open pending deletion, so removing an emptied stage would leave it listed.
        let opened = open_beneath(fs(), self.root.as_fd(), Path::new(&name)).and_then(|handle| {
            let stat = fs().stat_fd(handle.as_fd()).map_err(PlaceError::Io)?;
            if stat.identity == identity
                && verify_created_staging(&parent_stat, posix_ownership, &stat)
            {
                Ok(handle)
            } else {
                Err(PlaceError::Changed)
            }
        });
        let root = match opened {
            Ok(handle) => handle,
            Err(error) => {
                remove_if_unchanged(
                    fs(),
                    Entry::new(&self.root, &name),
                    identity,
                    None,
                    AtFlags::REMOVEDIR,
                );
                return Err(rust_i18n::t!(
                    "Could not open the extraction staging folder: %{error}",
                    error = error_detail(placement_reason(error))
                )
                .into_owned());
            }
        };
        let staging = Self {
            root,
            names: self.names.clone(),
        };
        Ok((name, staging))
    }

    pub(super) fn names(&self) -> &MemberNames {
        &self.names
    }

    pub(super) fn remove_empty_staging(&self, staging: &OsStr) -> Result<bool, String> {
        match fs().unlink(
            Entry::new(&self.root, staging),
            rustix::fs::AtFlags::REMOVEDIR,
        ) {
            Ok(()) => Ok(true),
            // Some filesystems report a non-empty directory as EEXIST.
            Err(rustix::io::Errno::NOTEMPTY | rustix::io::Errno::EXIST) => Ok(false),
            Err(error) => Err(staging_removal_failed(error)),
        }
    }

    pub(super) fn remove_directory_only_staging(&self, staging: &OsStr) -> Result<bool, String> {
        remove_tree(self.root.as_fd(), staging, false).map_err(staging_removal_failed)
    }

    /// Never follows symlinks. Removal errors can leave a partially deleted tree.
    pub(super) fn remove_staging(&self, staging: &OsStr) -> Result<(), String> {
        remove_tree(self.root.as_fd(), staging, true)
            .map(|_| ())
            .map_err(staging_removal_failed)
    }

    pub(super) fn folder_name<'a>(&self, archive_name: &'a str) -> Fixed<'a> {
        self.names
            .fixed(OsStr::new(archive_stem(archive_name)), true)
    }

    pub(super) fn publish_staging_as_folder(
        &self,
        staging: &OsStr,
        archive_name: &str,
    ) -> Result<String, String> {
        let stem = archive_stem(archive_name);
        if stem.contains(['/', '\0']) {
            return Err(
                rust_i18n::t!("Invalid extraction folder name “%{name}”", name = stem).into_owned(),
            );
        }
        let expected = fs()
            .stat(Entry::new(&self.root, staging), false)
            .ok()
            .map(|stat| stat.identity);
        let stem = self.folder_name(archive_name).name;
        for suffix in 0..NUMBERED_NAME_ATTEMPTS {
            let name = if suffix == 0 {
                stem.to_os_string()
            } else {
                numbered_name(&stem, suffix, OsStr::new(""), self.name_limit(), true)
            };
            match place_without_replacing(&self.root, staging, &self.root, &name) {
                Ok(()) => {
                    if let Some(expected) = expected {
                        self.restore_published_folder_mode(&name, expected);
                    }
                    return Ok(name.to_string_lossy().into_owned());
                }
                Err(PlaceError::Exists) => {}
                Err(error) => {
                    return Err(rust_i18n::t!(
                        "Could not publish the extracted entries as “%{name}”: %{error}",
                        name = name.to_string_lossy(),
                        error = error_detail(placement_reason(error))
                    )
                    .into_owned());
                }
            }
        }
        Err(crate::i18n::tr("No available extraction folder name"))
    }

    fn restore_published_folder_mode(&self, name: &OsStr, expected: LocalFileIdentity) {
        let Ok(directory) = self.open_directory(Path::new(name)) else {
            return;
        };
        let Ok(stat) = fs().stat_fd(directory.as_fd()) else {
            return;
        };
        if stat.identity != expected {
            return;
        }
        let mode = new_folder_mode(&directory)
            .unwrap_or((stat.mode & 0o2000) | (0o777 & !process_umask()));
        let _ = best_effort(fs().chmod_fd(directory.as_fd(), mode));
    }

    pub(super) fn publish_single_root(
        &self,
        staging: &Self,
        root: &Path,
    ) -> Result<OsString, String> {
        let leaf = root.file_name().ok_or_else(no_file_name)?;
        let is_directory = fs()
            .stat(Entry::new(&staging.root, root.as_os_str()), false)
            .map_err(errno_text)?
            .is_directory();
        for index in 1..=NUMBERED_NAME_ATTEMPTS {
            let candidate = if index == 1 {
                leaf.to_owned()
            } else {
                with_number(leaf, index, is_directory, self.name_limit())
            };
            match place_without_replacing(&staging.root, root.as_os_str(), &self.root, &candidate) {
                Ok(()) => return Ok(candidate),
                Err(PlaceError::Exists) => {}
                Err(error) => {
                    return Err(rust_i18n::t!(
                        "Could not publish “%{name}”: %{error}",
                        name = candidate.to_string_lossy(),
                        error = error_detail(placement_reason(error))
                    )
                    .into_owned());
                }
            }
        }
        Err(no_available_name(leaf))
    }

    pub(super) fn available_bytes(&self) -> Result<Option<u64>, String> {
        let stat = fs().stat_vfs(self.root.as_fd()).map_err(|error| {
            rust_i18n::t!(
                "Could not inspect free space at the extraction destination: %{error}",
                error = errno_detail(error)
            )
            .into_owned()
        })?;
        if stat.f_blocks == 0 {
            return Ok(None);
        }
        let block = if stat.f_frsize > 0 {
            stat.f_frsize
        } else {
            stat.f_bsize.max(1)
        };
        Ok(Some(stat.f_bavail.saturating_mul(block)))
    }

    fn name_limit(&self) -> NameLimit {
        self.names.rules().limit
    }

    fn is_free(&self, directory: BorrowedFd<'_>, name: &OsStr) -> Result<bool, Unmade> {
        match fs().stat(
            Entry {
                dir: directory,
                name,
            },
            false,
        ) {
            Err(Errno::NOENT) => Ok(true),
            Err(error) => Err(Unmade::of(
                directory,
                error,
                rust_i18n::t!(
                    "Could not inspect extraction path %{name}: %{error}",
                    name = name.to_string_lossy(),
                    error = errno_detail(error)
                )
                .into_owned(),
            )),
            Ok(stat) => match stat.kind {
                FileType::RegularFile | FileType::Directory | FileType::Symlink => Ok(false),
                _ => Err(Unmade::Failed(
                    rust_i18n::t!(
                        "Refusing to extract over special filesystem object: %{name}",
                        name = name.to_string_lossy()
                    )
                    .into_owned(),
                )),
            },
        }
    }

    fn make_folder(&self, directory: BorrowedFd<'_>, name: &OsStr) -> Result<bool, Unmade> {
        let entry = Entry {
            dir: directory,
            name,
        };
        match fs().mkdir(entry, Mode::from_raw_mode(0o777)) {
            Ok(()) => Ok(true),
            Err(error) if taken(fs(), entry, error) => Ok(false),
            Err(error) => Err(Unmade::of(directory, error, errno_text(error))),
        }
    }

    /// The folder at `path`, opened without following a symlink anywhere on the way.
    pub(super) fn open_directory(&self, path: &Path) -> Result<OwnedFd, String> {
        if path.as_os_str().is_empty() {
            return self
                .root
                .try_clone()
                .map_err(|error| crate::services::io_error_message(&error));
        }
        fs().open_dir(Entry::new(&self.root, path.as_os_str()))
            .map_err(errno_text)
    }

    fn open_claimed_folder(&self, path: &Path) -> Result<OwnedFd, String> {
        fs().open_dir(Entry::new(&self.root, path.as_os_str()))
            .map_err(|error| match error {
                Errno::LOOP => rust_i18n::t!(
                    "Refusing to extract through the symbolic link “%{path}”",
                    path = path.display()
                )
                .into_owned(),
                error => errno_text(error),
            })
    }

    pub(super) fn create_file(
        &self,
        placed: &Placed,
        mode: Option<u32>,
    ) -> Result<std::fs::File, Unmade> {
        fs().create_exclusive(
            placed.entry(),
            Mode::from_raw_mode(mode.map_or(0o666, permission_bits)),
        )
        .map(std::fs::File::from)
        .map_err(|error| Unmade::of(placed.parent.as_fd(), error, errno_text(error)))
    }

    pub(super) fn create_symlink(
        &self,
        placed: &Placed,
        target: &OsStr,
        modified: Option<SystemTime>,
    ) -> Result<(), Unmade> {
        let entry = placed.entry();
        if let Err(error) = fs().symlink(target, entry) {
            if !taken(fs(), entry, error) && refuses_node(FileType::Symlink, error) {
                return Err(Unmade::Unheld(error));
            }
            return Err(Unmade::of(
                placed.parent.as_fd(),
                error,
                symlink_failed(&placed.path, &errno_detail(error)),
            ));
        }
        // A link's time is cosmetic, and FUSE daemons such as sshfs apply it to the target.
        if let Some(times) = modified.and_then(timestamps)
            && fs().statfs(placed.parent.as_fd()).map(|stat| stat.kind) != Some(FUSE_SUPER_MAGIC)
        {
            let _ = fs().set_link_times(
                placed.entry(),
                time_parts(times.last_access),
                time_parts(times.last_modification),
            );
        }
        Ok(())
    }

    pub(super) fn set_file_times(
        &self,
        file: &std::fs::File,
        modified: SystemTime,
    ) -> rustix::io::Result<()> {
        match timestamps(modified) {
            Some(times) => best_effort(set_times(file.as_fd(), &times)),
            None => Ok(()),
        }
    }

    /// Link symlinks themselves rather than following their targets outside staging.
    pub(super) fn create_hard_link(&self, placed: &Placed, target: &Path) -> Result<(), Unmade> {
        let unavailable = |error: String| {
            rust_i18n::t!(
                "Hard link “%{path}” refers to “%{target}”, which is not available in this extraction: %{error}",
                path = placed.path.display(),
                target = target.display(),
                error = error
            )
            .into_owned()
        };
        let target_name = target
            .file_name()
            .ok_or_else(|| unavailable(no_file_name()))?;
        let target_parent = self
            .open_directory(target.parent().unwrap_or_else(|| Path::new("")))
            .map_err(unavailable)?;
        fs().link(Entry::new(&target_parent, target_name), placed.entry())
            .map_err(|error| {
                if !taken(fs(), placed.entry(), error) && holds_no_hard_links(error) {
                    return Unmade::Unheld(error);
                }
                Unmade::of(
                    placed.parent.as_fd(),
                    error,
                    hard_link_failed(&placed.path, target, &errno_detail(error)),
                )
            })
    }

    pub(super) fn open_extracted(
        &self,
        path: &Path,
    ) -> Result<Option<(std::fs::File, u64)>, String> {
        let name = path.file_name().ok_or_else(no_file_name)?;
        let parent = self.open_directory(path.parent().unwrap_or_else(|| Path::new("")))?;
        Ok(fs()
            .open_source(Entry::new(&parent, name), false)
            .map_err(errno_text)?
            .map(|(file, stat)| (std::fs::File::from(file), stat.size)))
    }

    pub(super) fn apply_directory_metadata(
        &self,
        path: &Path,
        metadata: MemberMetadata,
        umask: u32,
    ) -> Result<(), String> {
        let directory = self.open_directory(path).map_err(|error| {
            rust_i18n::t!(
                "Could not open “%{path}”: %{error}",
                path = path.display(),
                error = error
            )
            .into_owned()
        })?;
        if let Some(mode) = metadata.mode {
            let mode = rustix::fs::Mode::from_raw_mode(permission_bits(mode) & !umask);
            best_effort(fs().chmod_fd(directory.as_fd(), mode.as_raw_mode())).map_err(|error| {
                rust_i18n::t!(
                    "Could not restore permissions on “%{path}”: %{error}",
                    path = path.display(),
                    error = errno_detail(error)
                )
                .into_owned()
            })?;
        }
        if let Some(times) = metadata.modified.and_then(timestamps) {
            best_effort(set_times(directory.as_fd(), &times))
                .map_err(|error| modification_time_failed(path, error))?;
        }
        Ok(())
    }

    /// Keep failed output removable; the original metadata error is already reported.
    pub(super) fn reset_directory_mode(&self, path: &Path, umask: u32) {
        if let Ok(directory) = self.open_directory(path) {
            let mode = rustix::fs::Mode::from_raw_mode(0o777 & !umask);
            let _ = fs().chmod_fd(directory.as_fd(), mode.as_raw_mode());
        }
    }

    pub(super) fn remove_file(&self, path: &Path) -> Result<(), String> {
        let parent = self.open_directory(path.parent().unwrap_or_else(|| Path::new("")))?;
        let name = path.file_name().ok_or_else(no_file_name)?;
        fs().unlink(Entry::new(&parent, name), rustix::fs::AtFlags::empty())
            .map_err(|error| {
                rust_i18n::t!(
                    "Could not remove incomplete extraction %{path}: %{error}",
                    path = path.display(),
                    error = errno_detail(error)
                )
                .into_owned()
            })
    }
}

#[derive(Clone)]
pub(super) struct MemberNames {
    policy: NamePolicy,
    site: Site,
}

impl MemberNames {
    fn of(destination: BorrowedFd<'_>) -> Self {
        let policy = NamePolicy::new(NameMode::Fix);
        let (key, seen) = policy.profiles.mount(fs(), destination);
        let site = policy.profiles.site(key, seen.names, destination);
        Self { policy, site }
    }

    fn rules(&self) -> FolderRules {
        self.policy.in_folder(&self.site)
    }

    fn fixed<'a>(&self, name: &'a OsStr, is_directory: bool) -> Fixed<'a> {
        fix_name(name, &self.rules().fixed, is_directory)
    }

    pub(super) fn holds_link_to(&self, target: &OsStr) -> bool {
        self.policy.profiles.holds_link_to(&self.site, target)
    }

    pub(super) fn refuse_links(&self) {
        self.policy.profiles.refuse_links(&self.site);
    }

    fn learn(&self, strictness: Strictness) {
        if self.site.rules.learns {
            self.policy.profiles.learn(&self.site, strictness);
        }
    }
}

pub(super) enum Unmade {
    Refused(Errno),
    Unheld(Errno),
    Failed(String),
}

impl Unmade {
    fn of(directory: BorrowedFd<'_>, error: Errno, message: String) -> Self {
        if refuses_name(fs(), directory, error) {
            Self::Refused(error)
        } else {
            Self::Failed(message)
        }
    }

    pub(super) fn worded(self, failed: impl FnOnce(&str) -> String) -> Self {
        match self {
            Self::Refused(error) => Self::Failed(failed(&error_detail(refusal_reason(error)))),
            Self::Unheld(error) => Self::Failed(failed(&errno_detail(error))),
            unmade @ Self::Failed(_) => unmade,
        }
    }
}

pub(super) fn creation_failed(path: &Path, error: &str) -> String {
    rust_i18n::t!(
        "Could not create “%{name}”: %{error}",
        name = path.display(),
        error = error
    )
    .into_owned()
}

pub(super) fn symlink_failed(path: &Path, error: &str) -> String {
    rust_i18n::t!(
        "Could not create symbolic link “%{path}”: %{error}",
        path = path.display(),
        error = error
    )
    .into_owned()
}

pub(super) fn hard_link_failed(path: &Path, target: &Path, error: &str) -> String {
    rust_i18n::t!(
        "Could not link “%{path}” to “%{target}”: %{error}",
        path = path.display(),
        target = target.display(),
        error = error
    )
    .into_owned()
}

impl From<String> for Unmade {
    fn from(message: String) -> Self {
        Self::Failed(message)
    }
}

impl From<Unmade> for String {
    fn from(unmade: Unmade) -> Self {
        match unmade {
            Unmade::Refused(error) => refusal_reason(error),
            Unmade::Unheld(error) => errno_text(error),
            Unmade::Failed(message) => message,
        }
    }
}

impl From<Unmade> for ArchiveError {
    fn from(unmade: Unmade) -> Self {
        Self::Failed(unmade.into())
    }
}

fn place_without_replacing(
    from_directory: &OwnedFd,
    from: &OsStr,
    to_directory: &OwnedFd,
    to: &OsStr,
) -> Result<(), PlaceError> {
    place(
        fs(),
        Entry::new(from_directory, from),
        Entry::new(to_directory, to),
        None,
    )
    .map(drop)
}

/// The mode a folder made in `directory` gets. Only the kernel knows it: a default ACL replaces
/// the umask, and a folder made inside the still-private stage inherits the same one.
fn new_folder_mode(directory: &OwnedFd) -> Option<u32> {
    reserve_hidden_name(HiddenName::Extraction, |name| {
        let entry = Entry::new(directory, name);
        fs().mkdir(entry, Mode::from_raw_mode(0o777))
            .map_err(creation_error)?;
        let stat = fs().stat(entry, false);
        let _ = fs().unlink(entry, AtFlags::REMOVEDIR);
        stat.map(|stat| stat.mode & 0o2777).map_err(PlaceError::Io)
    })
    .ok()
    .map(|(_, mode)| mode)
}

fn has_posix_ownership(dir: BorrowedFd<'_>) -> bool {
    matches!(
        known_mount(fs(), dir).1.family,
        Some(
            Family::Ext
                | Family::Xfs
                | Family::Btrfs
                | Family::F2fs
                | Family::Tmpfs
                | Family::Bcachefs
                | Family::Zfs
                | Family::Overlay
        )
    )
}

fn verify_created_staging(parent: &EntryStat, posix_ownership: bool, stat: &EntryStat) -> bool {
    // Elsewhere the server or the mount options pick the owner (sshfs as another user, a
    // squashing NFS export), so it says nothing about who made the folder.
    let owner_ok = !posix_ownership
        || (stat.uid == rustix::process::geteuid().as_raw() && stat.mode & 0o077 == 0);
    stat.is_directory() && stat.identity.device == parent.identity.device && owner_ok
}

const TREE_RESOLVE: ResolveFlags = ResolveFlags::BENEATH
    .union(ResolveFlags::NO_SYMLINKS)
    .union(ResolveFlags::NO_MAGICLINKS)
    .union(ResolveFlags::NO_XDEV);

/// Chunk limit below Linux's 4096-byte `PATH_MAX` so arbitrarily deep trees stay removable.
const OPEN_CHUNK_BYTES: usize = 3072;

fn open_tree_entry(
    dir: BorrowedFd<'_>,
    name: &OsStr,
    flags: OFlags,
) -> rustix::io::Result<OwnedFd> {
    retry_local_open(|| {
        fs().open_at(
            Entry { dir, name },
            flags,
            Mode::empty(),
            Some(TREE_RESOLVE),
        )
    })
}

fn open_tree_dir(
    root: BorrowedFd<'_>,
    components: &[OsString],
    flags: OFlags,
) -> rustix::io::Result<OwnedFd> {
    let path_flags = OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC;
    let mut current: Option<OwnedFd> = None;
    let mut index = 0;
    while index < components.len() {
        let mut chunk = PathBuf::from(&components[index]);
        let mut bytes = components[index].as_bytes().len();
        index += 1;
        while index < components.len() {
            let next_len = components[index].as_bytes().len();
            if bytes + 1 + next_len > OPEN_CHUNK_BYTES {
                break;
            }
            chunk.push(&components[index]);
            bytes += 1 + next_len;
            index += 1;
        }
        let step_flags = if index == components.len() {
            flags
        } else {
            path_flags
        };
        let base = current.as_ref().map_or(root, AsFd::as_fd);
        current = Some(open_tree_entry(base, chunk.as_os_str(), step_flags)?);
    }
    Ok(current.expect("tree path is never empty"))
}

fn drain_tree_dir(
    directory: BorrowedFd<'_>,
    files: bool,
) -> rustix::io::Result<Option<Vec<OsString>>> {
    let mut non_dirs = Vec::new();
    let mut subdirs = Vec::new();
    for (child, file_type) in fs().list(directory)? {
        let file_type = match file_type {
            FileType::Unknown => {
                fs().stat(
                    Entry {
                        dir: directory,
                        name: &child,
                    },
                    false,
                )?
                .kind
            }
            file_type => file_type,
        };
        if file_type == FileType::Directory {
            subdirs.push(child);
        } else if !files {
            return Ok(None);
        } else {
            non_dirs.push(child);
        }
    }
    for child in non_dirs {
        fs().unlink(
            Entry {
                dir: directory,
                name: &child,
            },
            AtFlags::empty(),
        )?;
    }
    Ok(Some(subdirs))
}

/// Never follows symlinks, keeps open descriptors O(1) across any depth, and preserves ancestors
/// of any non-directory when `files` is disabled.
fn remove_tree(parent: BorrowedFd<'_>, name: &OsStr, files: bool) -> rustix::io::Result<bool> {
    let read_flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC;
    let path_flags = OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC;

    let mut path = vec![name.to_os_string()];
    let mut pending: Vec<Vec<OsString>> = Vec::new();
    let mut current = Some(open_tree_entry(parent, name, read_flags)?);

    loop {
        if let Some(directory) = current.take() {
            let Some(mut subdirs) = drain_tree_dir(directory.as_fd(), files)? else {
                return Ok(false);
            };
            if let Some(child) = subdirs.pop() {
                let next = open_tree_entry(directory.as_fd(), &child, read_flags)?;
                drop(directory);
                pending.push(subdirs);
                path.push(child);
                current = Some(next);
                continue;
            }
            // Closed first: an SMB server keeps a folder this client has open pending deletion.
            drop(directory);
        }

        let leaf = path.pop().expect("active directory has a name");
        if path.is_empty() {
            fs().unlink(
                Entry {
                    dir: parent,
                    name: &leaf,
                },
                AtFlags::REMOVEDIR,
            )?;
            return Ok(true);
        }

        let dir_fd = open_tree_dir(parent, &path, path_flags)?;
        fs().unlink(Entry::new(&dir_fd, &leaf), AtFlags::REMOVEDIR)?;
        if let Some(child) = pending.last_mut().expect("parent frame exists").pop() {
            let next = open_tree_entry(dir_fd.as_fd(), &child, read_flags)?;
            drop(dir_fd);
            path.push(child);
            current = Some(next);
        } else {
            drop(dir_fd);
            pending.pop();
        }
    }
}

pub(super) struct ExtractNameResolver {
    names: MemberNames,
    folders: HashMap<PathBuf, (PathBuf, usize)>,
    taken: HashMap<(usize, OsString), OsString>,
    renamed: Vec<(PathBuf, PathBuf, RenameCause)>,
}

pub(super) struct Placed {
    pub(super) parent: Rc<OwnedFd>,
    pub(super) name: OsString,
    pub(super) path: PathBuf,
    pub(super) requested: PathBuf,
    folder: usize,
    member: OsString,
    cause: Option<RenameCause>,
}

impl Placed {
    fn entry(&self) -> Entry<'_> {
        Entry::new(&*self.parent, &self.name)
    }
}

struct Claim<T> {
    name: OsString,
    cause: Option<RenameCause>,
    made: Option<T>,
}

impl ExtractNameResolver {
    pub(super) fn new(destination: &ExtractionDestination) -> Self {
        Self {
            names: destination.names.clone(),
            folders: HashMap::from([(PathBuf::new(), (PathBuf::new(), 0))]),
            taken: HashMap::new(),
            renamed: Vec::new(),
        }
    }

    pub(super) fn folder(
        &mut self,
        staging: &ExtractionDestination,
        path: &Path,
    ) -> Result<PathBuf, Unmade> {
        self.made_folder(staging, path).map(|(made, _)| made)
    }

    fn made_folder(
        &mut self,
        staging: &ExtractionDestination,
        path: &Path,
    ) -> Result<(PathBuf, usize), Unmade> {
        let mut known = path;
        let mut missing = Vec::new();
        while !self.folders.contains_key(known) {
            missing.push(known);
            known = known.parent().unwrap_or_else(|| Path::new(""));
        }
        let (mut parent, mut index) = self.folders[known].clone();
        for member in missing.into_iter().rev() {
            let name = member.file_name().ok_or_else(no_file_name)?;
            let directory = staging.open_directory(&parent)?;
            let claim = self
                .claim(index, name, true, |candidate, _| {
                    Ok(staging
                        .make_folder(directory.as_fd(), candidate)?
                        .then_some(()))
                })
                .map_err(|unmade| unmade.worded(|error| creation_failed(member, error)))?;
            let made = parent.join(&claim.name);
            if claim.made.is_none() {
                // A member under a link's or a file's name fails there.
                staging.open_claimed_folder(&made)?;
            } else {
                self.taken
                    .insert((index, claim.name.clone()), name.to_os_string());
                if let Some(cause) = claim.cause {
                    self.renamed.push((parent.join(name), made.clone(), cause));
                }
            }
            index = self.folders.len();
            self.folders
                .insert(member.to_path_buf(), (made.clone(), index));
            parent = made;
        }
        Ok((parent, index))
    }

    pub(super) fn leaf<T>(
        &mut self,
        staging: &ExtractionDestination,
        path: &Path,
        mut make: impl FnMut(&Placed) -> Result<T, Unmade>,
    ) -> Result<(Placed, T), Unmade> {
        let member = path.file_name().ok_or_else(no_file_name)?;
        let (folder_path, folder) =
            self.made_folder(staging, path.parent().unwrap_or_else(|| Path::new("")))?;
        let parent = Rc::new(staging.open_directory(&folder_path)?);
        let claim = self.claim(folder, member, false, |candidate, cause| {
            if !staging.is_free(parent.as_fd(), candidate)? {
                return Ok(None);
            }
            let placed = Placed {
                parent: Rc::clone(&parent),
                name: candidate.to_os_string(),
                path: folder_path.join(candidate),
                requested: folder_path.join(member),
                folder,
                member: member.to_os_string(),
                cause,
            };
            make(&placed).map(|made| Some((placed, made)))
        })?;
        claim.made.ok_or_else(|| no_available_name(member).into())
    }

    pub(super) fn made(&mut self, placed: Placed) -> PathBuf {
        if let Some(cause) = placed.cause {
            self.renamed
                .push((placed.requested, placed.path.clone(), cause));
        }
        self.taken
            .insert((placed.folder, placed.name), placed.member);
        placed.path
    }

    pub(super) fn requested(
        &mut self,
        staging: &ExtractionDestination,
        path: &Path,
    ) -> Result<PathBuf, Unmade> {
        let member = path.file_name().ok_or_else(no_file_name)?;
        let folder = self.folder(staging, path.parent().unwrap_or_else(|| Path::new("")))?;
        Ok(folder.join(member))
    }

    pub(super) fn known(&self, path: &Path) -> PathBuf {
        let mut member = PathBuf::new();
        let mut known = PathBuf::new();
        let mut names = path.iter().peekable();
        while let Some(name) = names.next() {
            member.push(name);
            match self.folders.get(&member) {
                Some((made, _)) => known.clone_from(made),
                None => known.push(self.names.fixed(name, names.peek().is_some()).name),
            }
        }
        known
    }

    pub(super) fn take_renamed(&mut self) -> Vec<(PathBuf, PathBuf, RenameCause)> {
        std::mem::take(&mut self.renamed)
    }

    fn claim<T>(
        &self,
        folder: usize,
        name: &OsStr,
        is_directory: bool,
        mut make: impl FnMut(&OsStr, Option<RenameCause>) -> Result<Option<T>, Unmade>,
    ) -> Result<Claim<T>, Unmade> {
        let rules = self.names.rules();
        let fixed = fix_name(name, &rules.fixed, is_directory);
        let stricter = || {
            stricter_names(&fixed.name, &rules.fixed, is_directory)
                .into_iter()
                .map(|(strictness, stricter, cause)| {
                    (Some(strictness), stricter, fixed.cause.or(Some(cause)))
                })
        };
        let names = iter::once((None, fixed.name.to_os_string(), fixed.cause))
            .chain(iter::once_with(stricter).flatten());
        let mut refused = None;
        for (strictness, base, cause) in names {
            match self.numbered(
                folder,
                name,
                (&base, cause),
                is_directory,
                rules.limit,
                &mut make,
            ) {
                Ok(claim) => {
                    if let Some(strictness) = strictness.filter(|_| claim.made.is_some()) {
                        self.names.learn(strictness);
                    }
                    return Ok(claim);
                }
                Err(refusal @ Unmade::Refused(..)) => {
                    refused.get_or_insert(refusal);
                }
                Err(unmade) => return Err(unmade),
            }
        }
        Err(refused.unwrap_or_else(|| no_available_name(name).into()))
    }

    fn numbered<T>(
        &self,
        folder: usize,
        name: &OsStr,
        (base, cause): (&OsStr, Option<RenameCause>),
        is_directory: bool,
        limit: NameLimit,
        make: &mut impl FnMut(&OsStr, Option<RenameCause>) -> Result<Option<T>, Unmade>,
    ) -> Result<Claim<T>, Unmade> {
        let mut taken_by = None;
        for index in 1..=NUMBERED_NAME_ATTEMPTS {
            let candidate = if index == 1 {
                base.to_os_string()
            } else {
                with_number(base, index, is_directory, limit)
            };
            match self.taken.get(&(folder, candidate.clone())) {
                Some(owner) if is_directory && owner == name => {
                    return Ok(Claim {
                        name: candidate,
                        cause: None,
                        made: None,
                    });
                }
                Some(owner) => {
                    taken_by.get_or_insert(owner.as_os_str());
                    continue;
                }
                None => {}
            }
            let cause = rename_cause(name, cause, &candidate, taken_by);
            if let Some(made) = make(&candidate, cause)? {
                return Ok(Claim {
                    name: candidate,
                    cause,
                    made: Some(made),
                });
            }
        }
        Err(no_available_name(name).into())
    }
}

fn rename_cause(
    name: &OsStr,
    fixed: Option<RenameCause>,
    saved: &OsStr,
    taken_by: Option<&OsStr>,
) -> Option<RenameCause> {
    if saved == name {
        return None;
    }
    if fixed.is_some() {
        return fixed;
    }
    match taken_by {
        Some(owner) if owner == name => None,
        Some(_) => Some(RenameCause::Taken),
        None => Some(RenameCause::Alias),
    }
}
