// SPDX-License-Identifier: MIT

#[cfg(test)]
mod tests;

use std::{
    ffi::OsString,
    os::unix::ffi::OsStringExt,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use super::names::{NameEncoding, NameProfile, NameRules, PrivateUse, Reserved, Strip, byte_limit};
use crate::{
    model::hidden_names::ForeignLeftover,
    services::{IdentityTraits, InodeNumbers},
};

/// Parsed without touching mounted filesystems, including unresponsive mounts.
#[derive(Clone)]
pub struct MountTable {
    entries: Arc<[MountEntry]>,
}

struct MountEntry {
    id: u64,
    device: (u32, u32),
    site: MountSite,
    mount_type: MountType,
    source: Option<PathBuf>,
}

impl MountEntry {
    fn parts(&self) -> (&MountType, &MountSite) {
        (&self.mount_type, &self.site)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MountSite {
    pub point: PathBuf,
    pub root: PathBuf,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MountType {
    pub fs_type: String,
    pub super_options: String,
}

impl MountType {
    pub(crate) fn identity(&self) -> IdentityTraits {
        let smb = family(&self.fs_type) == Family::Smb;
        let numbers = match (family(&self.fs_type), self.fs_type.as_str()) {
            (Family::Fat | Family::Fuse | Family::Smb, _) | (_, "vboxsf") => InodeNumbers::Renewed,
            (
                Family::Other,
                "9p" | "virtiofs" | "ecryptfs" | "ceph" | "hfs" | "hfsplus" | "ntfs" | "ramfs",
            ) => InodeNumbers::Kept,
            (Family::Other, _) => InodeNumbers::Unknown,
            _ => InodeNumbers::Kept,
        };
        IdentityTraits {
            numbers,
            folder_births: self.fs_type != "exfat",
            made_up_births: smb,
        }
    }

    pub(crate) fn wants_file_handle(&self, birth: Option<(i64, u32)>) -> bool {
        matches!(
            family(&self.fs_type),
            Family::Ext | Family::Nfs | Family::Nfs4
        ) && birth.is_none_or(|birth| birth == (0, 0))
    }

    pub(crate) fn server_numbers(&self) -> bool {
        family(&self.fs_type) == Family::Smb
            && self
                .super_options
                .split(',')
                .any(|option| option == "serverino")
    }

    pub(crate) fn deferred_close(&self) -> Option<Duration> {
        if family(&self.fs_type) != Family::Smb {
            return None;
        }
        let seconds = self
            .super_options
            .split(',')
            .find_map(|option| option.strip_prefix("closetimeo="))
            .and_then(|seconds| seconds.parse().ok())
            .unwrap_or(1);
        Some(Duration::from_secs(seconds))
    }

    pub(crate) fn silly_names(&self) -> Option<SillyNames> {
        match family(&self.fs_type) {
            Family::Nfs | Family::Nfs4 => Some(SillyNames::Renamed(ForeignLeftover::Nfs)),
            Family::Fuse => Some(SillyNames::Renamed(ForeignLeftover::Fuse)),
            Family::Smb if self.smb_posix() => Some(SillyNames::Unlisted),
            Family::Smb => Some(SillyNames::Renamed(ForeignLeftover::Smb)),
            _ => None,
        }
    }

    fn smb_posix(&self) -> bool {
        let has = |name| self.super_options.split(',').any(|option| option == name);
        has("posix") || has("unix") && has("posixpaths")
    }

    pub(crate) fn attribute_cache(&self) -> Option<Duration> {
        if family(&self.fs_type) != Family::Smb {
            return None;
        }
        let option = |name: &str| {
            self.super_options
                .split(',')
                .find_map(|option| option.strip_prefix(name)?.strip_prefix('='))
                .and_then(|seconds| seconds.parse().ok())
        };
        let seconds = option("acregmax")
            .or_else(|| option("actimeo"))
            .unwrap_or(1);
        (seconds > 0).then(|| Duration::from_secs(seconds))
    }

    pub(crate) fn cuts_long_names_renamed_over(&self, device_format: Option<&str>) -> bool {
        self.fs_type == "fuseblk" && matches!(device_format, Some("ntfs") | None)
    }

    /// A `fuseblk` mount whose device udev cannot tell may be exFAT.
    pub(crate) fn coarse_times(&self, fuse_format: Option<FuseFormat>) -> Option<CoarseTimes> {
        let here = |seconds| CoarseTimes {
            window: Duration::from_secs(seconds),
            stamped_here: true,
        };
        match (family(&self.fs_type), self.fs_type.as_str(), fuse_format) {
            (Family::Fat, ..) | (_, "fuseblk", Some(FuseFormat::Exfat) | None) => Some(here(2)),
            (_, "hfs" | "hfsplus", _) => Some(here(1)),
            // A one-second tick, and two seconds for the server's clock
            // running behind ours. A server further behind can still hide
            // a rewrite.
            (_, "fuse.sshfs", _) => Some(CoarseTimes {
                window: Duration::from_secs(3),
                stamped_here: false,
            }),
            _ => None,
        }
    }

    pub(crate) fn name_profile(&self, device_format: Option<&str>, name_max: u32) -> NameProfile {
        let has = |name| self.super_options.split(',').any(|option| option == name);
        let bytes = byte_limit(name_max);
        if fat_format(&self.fs_type, device_format).is_some() {
            return NameProfile {
                folds: true,
                ..NameProfile::windows(Reserved::Bare, self.fat_encoding())
            };
        }
        match (self.fs_type.as_str(), device_format) {
            ("ntfs3" | "ntfs", _) if has("windows_names") => {
                NameProfile::windows(Reserved::Full, NameEncoding::Utf8)
            }
            ("ntfs3" | "ntfs", _) => NameProfile::windows(Reserved::Bare, NameEncoding::Utf8),
            // udisks mounts ntfs-3g with `windows_names`, which mountinfo hides.
            ("fuseblk", Some("ntfs")) => NameProfile::windows(Reserved::Full, NameEncoding::Utf8),
            ("fuseblk", _) => NameProfile::windows(Reserved::Bare, NameEncoding::Utf8).learning(),
            ("cifs" | "smb3", _) if self.smb_posix() => NameProfile::smb_posix(bytes),
            ("cifs" | "smb3", _) => NameProfile {
                encoding: if has("nocase") {
                    NameEncoding::Utf8Bmp
                } else {
                    NameEncoding::Utf8
                },
                mapped: if has("mapposix") {
                    Some(PrivateUse::Sfm)
                } else if has("mapchars") {
                    Some(PrivateUse::Sfu)
                } else {
                    None
                },
                ..NameProfile::smb(bytes)
            },
            // Counted in UTF-16 units like the Windows formats, without their rules.
            ("hfsplus", _) => NameProfile {
                rules: NameRules::Posix,
                strip: Strip::None,
                ..NameProfile::windows(Reserved::None, NameEncoding::Utf8)
            },
            (fs_type, _) => match family(fs_type) {
                Family::Ext
                | Family::Xfs
                | Family::Btrfs
                | Family::F2fs
                | Family::Tmpfs
                | Family::Bcachefs
                | Family::Zfs
                | Family::Overlay
                | Family::Nfs
                | Family::Nfs4 => NameProfile::posix(bytes),
                _ => NameProfile::unknown(name_max),
            },
        }
    }

    fn fat_encoding(&self) -> NameEncoding {
        let has = |name| self.super_options.split(',').any(|option| option == name);
        let iocharset = self
            .super_options
            .split(',')
            .find_map(|option| option.strip_prefix("iocharset="));
        match (self.fs_type.as_str(), iocharset) {
            ("vfat", Some("utf8")) if !has("utf8") => NameEncoding::Utf8Bmp,
            ("vfat" | "exfat", Some("ascii")) if !has("utf8") => NameEncoding::Ascii,
            _ => NameEncoding::Utf8,
        }
    }

    pub(crate) fn is_gvfs_bridge(&self) -> bool {
        self.fs_type == "fuse.gvfsd-fuse"
    }

    pub(crate) fn outside_writers(&self) -> bool {
        self.fs_type != "fuseblk" && is_remote_fs_type(&self.fs_type)
    }

    /// Other FUSE types, such as AppImages and the document portal, are usually local.
    fn is_network_share(&self) -> bool {
        matches!(
            family(&self.fs_type),
            Family::Nfs | Family::Nfs4 | Family::Smb
        ) || matches!(self.fs_type.as_str(), "fuse.sshfs" | "fuse.rclone")
    }

    pub(crate) fn renames_folders_in_steps(&self) -> bool {
        family(&self.fs_type) == Family::Fuse
            && !matches!(self.fs_type.as_str(), "fuseblk" | "fuse.sshfs")
            && !is_local_fuse_overlay(&self.fs_type)
    }

    pub(crate) fn daemon_cache(&self) -> Option<Duration> {
        (self.fs_type == "fuse.sshfs").then_some(SSHFS_DAEMON_CACHE)
    }
}

pub(crate) const SSHFS_DAEMON_CACHE: Duration = Duration::from_secs(21);

pub(crate) const FAT32_MAX_FILE_SIZE: u64 = u32::MAX as u64;

pub const LONGEST_NAME_NTFS_3G_RENAMES_OVER: usize = 236;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum FatFormat {
    Fat,
    Exfat,
}

fn fat_format(fs_type: &str, device_format: Option<&str>) -> Option<FatFormat> {
    match (fs_type, device_format) {
        ("vfat" | "msdos", _) | ("fuseblk", Some("vfat")) => Some(FatFormat::Fat),
        ("exfat", _) | ("fuseblk", Some("exfat")) => Some(FatFormat::Exfat),
        _ => None,
    }
}

pub fn holds_symlinks(fs_type: &str, device_format: Option<&str>) -> Option<bool> {
    fat_format(fs_type, device_format).map(|_| false)
}

pub fn max_file_size(fs_type: &str, device_format: Option<&str>) -> Option<u64> {
    (fat_format(fs_type, device_format) == Some(FatFormat::Fat)).then_some(FAT32_MAX_FILE_SIZE)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SillyNames {
    Renamed(ForeignLeftover),
    Unlisted,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CoarseTimes {
    pub window: Duration,
    pub stamped_here: bool,
}

impl CoarseTimes {
    pub(crate) fn whole_second(nanoseconds: u32) -> Option<Self> {
        (nanoseconds == 0).then_some(Self {
            window: Duration::from_secs(2),
            stamped_here: false,
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FuseFormat {
    Ntfs,
    Exfat,
}

impl FuseFormat {
    pub(crate) fn of(id_fs_type: &str) -> Option<Self> {
        match id_fs_type {
            "ntfs" => Some(Self::Ntfs),
            "exfat" => Some(Self::Exfat),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Family {
    Ext,
    Xfs,
    Btrfs,
    F2fs,
    Tmpfs,
    Bcachefs,
    Zfs,
    Overlay,
    /// vfat, msdos and the kernel's exFAT.
    Fat,
    Ntfs3,
    Nfs,
    Nfs4,
    Smb,
    Fuse,
    Other,
}

impl Family {
    pub(crate) fn coarse_clock(self, kernel: (u32, u32, u32)) -> Option<CoarseTimes> {
        let multigrain = matches!(self, Self::Ext | Self::Xfs | Self::Btrfs | Self::Tmpfs);
        if multigrain && kernel >= (6, 13, 0) {
            return None;
        }
        Some(CoarseTimes {
            window: Duration::ZERO,
            stamped_here: !matches!(
                self,
                Self::Nfs | Self::Nfs4 | Self::Smb | Self::Fuse | Self::Other
            ),
        })
    }
}

pub fn family(fs_type: &str) -> Family {
    match fs_type {
        "ext2" | "ext3" | "ext4" => Family::Ext,
        "xfs" => Family::Xfs,
        "btrfs" => Family::Btrfs,
        "f2fs" => Family::F2fs,
        "tmpfs" => Family::Tmpfs,
        "bcachefs" => Family::Bcachefs,
        "zfs" => Family::Zfs,
        "overlay" => Family::Overlay,
        "vfat" | "msdos" | "exfat" => Family::Fat,
        "ntfs3" => Family::Ntfs3,
        "nfs" => Family::Nfs,
        "nfs4" => Family::Nfs4,
        "cifs" | "smb3" => Family::Smb,
        "fuse" | "fuseblk" => Family::Fuse,
        fs_type if fs_type.starts_with("fuse.") => Family::Fuse,
        _ => Family::Other,
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LocalBlockMount {
    pub mount_point: PathBuf,
    pub source: PathBuf,
    pub device: (u32, u32),
    pub fs_type: String,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
enum BlockDeviceKey {
    MajorMinor(u32, u32),
    Source(PathBuf),
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct MountKey {
    pub(crate) mount_id: u64,
    pub(crate) device: (u32, u32),
    pub mount_point: PathBuf,
    pub fs_type: String,
}

#[cfg(any(test, feature = "test-support"))]
static MOUNTINFO_FOR_TEST: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

#[cfg(any(test, feature = "test-support"))]
pub fn set_mountinfo_for_isolated_test(mountinfo: Option<String>) {
    assert!(
        std::env::var_os("STRATA_ISOLATED_TEST").is_some(),
        "the mount table override needs an isolated test process"
    );
    *MOUNTINFO_FOR_TEST
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = mountinfo;
}

#[cfg(any(test, feature = "test-support"))]
pub(super) fn mountinfo_for_test() -> Option<String> {
    MOUNTINFO_FOR_TEST
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

impl MountTable {
    pub(crate) fn current() -> Self {
        crate::util::ui_thread::assert_off();
        #[cfg(any(test, feature = "test-support"))]
        if let Some(mountinfo) = mountinfo_for_test() {
            return Self::parse(mountinfo);
        }
        std::fs::read("/proc/self/mountinfo")
            .map(Self::parse)
            .unwrap_or_else(|_| Self::parse(b""))
    }

    pub fn parse(mountinfo: impl AsRef<[u8]>) -> Self {
        let entries = mountinfo
            .as_ref()
            .split(|byte| *byte == b'\n')
            .filter_map(|line| {
                let separator = line.windows(3).position(|bytes| bytes == b" - ")?;
                let (front, back) = (&line[..separator], &line[separator + 3..]);
                let mut fields = front.split(|byte| *byte == b' ');
                let id = std::str::from_utf8(fields.next()?).ok()?.parse().ok()?;
                let (major, minor) = std::str::from_utf8(fields.nth(1)?).ok()?.split_once(':')?;
                let device = (major.parse().ok()?, minor.parse().ok()?);
                let root = fields.next()?;
                let mount_point = fields.next()?;
                let mut back = back.split(|byte| *byte == b' ');
                let fs_type = std::str::from_utf8(back.next()?).ok()?;
                let source = back.next().map(|source| PathBuf::from(unescape(source)));
                let super_options = back
                    .next()
                    .and_then(|options| std::str::from_utf8(options).ok())
                    .unwrap_or_default();
                Some(MountEntry {
                    id,
                    device,
                    site: MountSite {
                        point: PathBuf::from(unescape(mount_point)),
                        root: PathBuf::from(unescape(root)),
                    },
                    mount_type: MountType {
                        fs_type: fs_type.to_owned(),
                        super_options: super_options.to_owned(),
                    },
                    source,
                })
            })
            .collect::<Vec<_>>();
        Self {
            entries: entries.into(),
        }
    }

    #[cfg(test)]
    pub(crate) fn fs_type_for(&self, path: &Path) -> Option<&str> {
        self.innermost(path)
            .map(|entry| entry.mount_type.fs_type.as_str())
    }

    pub(crate) fn mount_of(&self, id: u64) -> Option<(&MountType, &MountSite)> {
        self.entries
            .iter()
            .find(|entry| entry.id == id)
            .map(MountEntry::parts)
    }

    pub(crate) fn wants_file_handle(&self, id: Option<u64>, birth: Option<(i64, u32)>) -> bool {
        id.and_then(|id| self.mount_of(id))
            .is_some_and(|(mount, _)| mount.wants_file_handle(birth))
    }

    pub(crate) fn points(&self) -> impl Iterator<Item = (u64, &Path)> {
        self.entries
            .iter()
            .map(|entry| (entry.id, entry.site.point.as_path()))
    }

    pub(crate) fn mount_at(&self, path: &Path) -> Option<(&MountType, &MountSite)> {
        self.innermost(path).map(MountEntry::parts)
    }

    pub fn mount_for(&self, path: &Path) -> Option<MountKey> {
        self.innermost(path).map(|entry| MountKey {
            mount_id: entry.id,
            device: entry.device,
            mount_point: entry.site.point.clone(),
            fs_type: entry.mount_type.fs_type.clone(),
        })
    }

    pub fn is_remote_share(&self, path: &Path) -> bool {
        self.innermost(path).is_some_and(|entry| {
            entry.mount_type.outside_writers() && !is_local_fuse_overlay(&entry.mount_type.fs_type)
        })
    }

    /// Whether `statvfs` on `path` is safe to run in the background without triggering `autofs`
    /// automounts or blocking on remote or userspace `fuse.*` daemons.
    pub fn is_safe_local_usage_mount(&self, path: &Path) -> bool {
        self.innermost(path)
            .is_some_and(|entry| is_local_block_fs_type(&entry.mount_type.fs_type))
    }

    /// Returns `(device, source)` from mountinfo for the exact mount point `path`, without syscalls.
    /// Does not fall back to ancestor mounts (such as `/`) if `path` is not itself a mount point.
    pub fn block_device_at(&self, path: &Path) -> Option<((u32, u32), &Path)> {
        let entry = self
            .entries
            .iter()
            .rev()
            .find(|entry| entry.site.point == path)?;
        Some((entry.device, entry.source.as_deref()?))
    }

    pub fn network_share_mounts(&self) -> impl Iterator<Item = &Path> {
        self.entries
            .iter()
            .filter(|entry| entry.mount_type.is_network_share())
            .map(|entry| entry.site.point.as_path())
    }

    pub fn has_mount_inside(&self, directory: &Path) -> bool {
        self.entries
            .iter()
            .any(|entry| entry.site.point.parent() == Some(directory))
    }

    pub fn is_mount_point(&self, path: &Path) -> bool {
        self.entries.iter().any(|entry| entry.site.point == path)
    }

    pub fn sources(&self) -> impl Iterator<Item = (&Path, &Path)> {
        self.entries
            .iter()
            .filter_map(|entry| Some((entry.site.point.as_path(), entry.source.as_deref()?)))
    }

    pub fn source_for(&self, path: &Path) -> Option<&Path> {
        self.innermost(path)?.source.as_deref()
    }

    pub(crate) fn mount_point_for(&self, path: &Path) -> Option<&Path> {
        self.innermost(path).map(|entry| entry.site.point.as_path())
    }

    /// Excludes virtual or potentially blocking filesystems from fallback scans.
    pub(crate) fn trash_scan_mounts(&self) -> impl Iterator<Item = &Path> {
        self.entries.iter().filter_map(|entry| {
            is_trash_scan_fs_type(&entry.mount_type.fs_type).then_some(entry.site.point.as_path())
        })
    }

    pub fn non_virtual_mounts(&self) -> impl Iterator<Item = &Path> {
        self.entries.iter().filter_map(|entry| {
            (!is_virtual_fs_type(&entry.mount_type.fs_type)).then_some(entry.site.point.as_path())
        })
    }

    /// Mounted local block filesystems, deduplicated per backing block device so Btrfs subvolumes
    /// and bind mounts sharing one filesystem collapse to their shallowest mount point.
    pub fn local_block_mounts(&self) -> Vec<LocalBlockMount> {
        let mut active_by_point: std::collections::HashMap<&Path, &MountEntry> =
            std::collections::HashMap::new();
        for entry in self.entries.iter() {
            active_by_point.insert(entry.site.point.as_path(), entry);
        }
        let mut best_by_device: std::collections::HashMap<BlockDeviceKey, &MountEntry> =
            std::collections::HashMap::new();
        for entry in active_by_point.into_values() {
            let Some(source) = entry.source.as_deref() else {
                continue;
            };
            if !is_local_block_source(source)
                || !is_local_block_fs_type(&entry.mount_type.fs_type)
                || is_ignored_system_subpath(&entry.site.point)
            {
                continue;
            }
            let key = block_device_key(entry.device, source);
            best_by_device
                .entry(key)
                .and_modify(|current| {
                    if prefer_mount_point(&entry.site.point, &current.site.point) {
                        *current = entry;
                    }
                })
                .or_insert(entry);
        }
        let mut mounts: Vec<LocalBlockMount> = best_by_device
            .into_values()
            .filter_map(|entry| {
                Some(LocalBlockMount {
                    mount_point: entry.site.point.clone(),
                    source: entry.source.clone()?,
                    device: entry.device,
                    fs_type: entry.mount_type.fs_type.clone(),
                })
            })
            .collect();
        mounts.sort_by(|left, right| compare_mount_points(&left.mount_point, &right.mount_point));
        mounts
    }

    pub(crate) fn is_kernel_pseudo_fs(&self, path: &Path) -> bool {
        self.innermost(path)
            .is_some_and(|entry| is_kernel_pseudo_fs_type(&entry.mount_type.fs_type))
    }

    pub(crate) fn kernel_pseudo_mounts(&self) -> impl Iterator<Item = &Path> {
        self.entries.iter().filter_map(|entry| {
            is_kernel_pseudo_fs_type(&entry.mount_type.fs_type)
                .then_some(entry.site.point.as_path())
        })
    }

    fn innermost(&self, path: &Path) -> Option<&MountEntry> {
        self.entries
            .iter()
            .filter(|entry| path.starts_with(&entry.site.point))
            .max_by_key(|entry| entry.site.point.as_os_str().len())
    }
}

/// Includes `fuseblk`, the FUSE drivers for local block devices.
pub fn is_fuse_fs_type(fs_type: &str) -> bool {
    fs_type.starts_with("fuse")
}

fn is_local_fuse_overlay(fs_type: &str) -> bool {
    matches!(
        fs_type.strip_prefix("fuse."),
        Some(
            "mergerfs"
                | "gocryptfs"
                | "encfs"
                | "cryfs"
                | "securefs"
                | "bindfs"
                | "fuse-overlayfs"
                | "unionfs"
                | "unionfs-fuse"
                | "mhddfs"
                | "squashfuse"
                | "archivemount"
                | "fuse-zip"
                | "ciopfs"
        )
    )
}

fn is_trash_scan_fs_type(fs_type: &str) -> bool {
    !is_remote_fs_type(fs_type) && !is_virtual_fs_type(fs_type)
}

fn is_local_block_fs_type(fs_type: &str) -> bool {
    !is_virtual_fs_type(fs_type)
        && (fs_type == "fuseblk" || !is_remote_fs_type(fs_type))
        && fs_type != "squashfs"
}

fn is_local_block_source(source: &Path) -> bool {
    if !source.starts_with("/dev") || source == Path::new("/dev") {
        return false;
    }
    let Some(name) = source.file_name().and_then(|name| name.to_str()) else {
        return true;
    };
    !name.starts_with("loop") && !name.starts_with("zram")
}

fn is_ignored_system_subpath(mount_point: &Path) -> bool {
    const IGNORED: &[&str] = &[
        "/snap",
        "/var/snap",
        "/run/credentials",
        "/var/lib/docker",
        "/var/lib/containers",
    ];
    IGNORED
        .iter()
        .any(|prefix| mount_point.starts_with(Path::new(prefix)))
}

fn block_device_key(device: (u32, u32), source: &Path) -> BlockDeviceKey {
    if device.0 != 0 {
        BlockDeviceKey::MajorMinor(device.0, device.1)
    } else {
        BlockDeviceKey::Source(source.to_path_buf())
    }
}

fn mount_point_order_key(path: &Path) -> (bool, usize, usize, &Path) {
    (
        path != Path::new("/"),
        path.components().count(),
        path.as_os_str().len(),
        path,
    )
}

fn compare_mount_points(left: &Path, right: &Path) -> std::cmp::Ordering {
    mount_point_order_key(left).cmp(&mount_point_order_key(right))
}

fn prefer_mount_point(candidate: &Path, current: &Path) -> bool {
    compare_mount_points(candidate, current).is_lt()
}

/// Kernel pseudo-filesystems whose entries expose synthetic views (such as `/proc/kcore`)
/// rather than stored files; excludes `tmpfs`, `ramfs`, and `overlay`, which hold real files,
/// and `autofs`, whose mount point is shared by the real filesystem it mounts.
fn is_kernel_pseudo_fs_type(fs_type: &str) -> bool {
    matches!(
        fs_type,
        "proc"
            | "sysfs"
            | "devtmpfs"
            | "cgroup"
            | "cgroup2"
            | "securityfs"
            | "debugfs"
            | "tracefs"
            | "hugetlbfs"
            | "mqueue"
            | "bpf"
            | "pstore"
            | "configfs"
            | "fusectl"
            | "rpc_pipefs"
            | "nsfs"
            | "binfmt_misc"
            | "devpts"
            | "efivarfs"
            | "selinuxfs"
    )
}

fn is_virtual_fs_type(fs_type: &str) -> bool {
    is_kernel_pseudo_fs_type(fs_type) || matches!(fs_type, "tmpfs" | "ramfs" | "overlay" | "autofs")
}

/// Includes FUSE because an unavailable userspace daemon can block filesystem calls.
pub(super) fn is_remote_fs_type(fs_type: &str) -> bool {
    matches!(
        fs_type,
        "nfs"
            | "nfs4"
            | "cifs"
            | "smb"
            | "smb2"
            | "smb3"
            | "smbfs"
            | "ncpfs"
            | "afs"
            | "afp"
            | "9p"
            | "ceph"
            | "coda"
            | "davfs"
            | "glusterfs"
            | "gfs"
            | "gfs2"
            | "lustre"
            | "ocfs2"
            | "webdav"
            | "vboxsf"
            | "virtiofs"
    ) || is_fuse_fs_type(fs_type)
}

/// Decodes mountinfo's octal escapes without assuming pathname bytes are UTF-8.
fn unescape(field: impl AsRef<[u8]>) -> OsString {
    let bytes = field.as_ref();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let octal = (bytes[index] == b'\\' && index + 3 < bytes.len())
            .then(|| &bytes[index + 1..index + 4])
            .filter(|digits| digits.iter().all(|digit| (b'0'..=b'7').contains(digit)))
            .map(|digits| {
                digits
                    .iter()
                    .fold(0u32, |code, digit| code * 8 + u32::from(digit - b'0'))
            });
        match octal.and_then(|code| u8::try_from(code).ok()) {
            Some(byte) => {
                out.push(byte);
                index += 4;
            }
            None => {
                out.push(bytes[index]);
                index += 1;
            }
        }
    }
    OsString::from_vec(out)
}
