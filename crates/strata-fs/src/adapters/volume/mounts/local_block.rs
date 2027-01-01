// SPDX-License-Identifier: MIT

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use super::{
    Family, MountEntry, MountTable, family, is_encrypting_overlay, is_remote_fs_type,
    is_virtual_fs_type,
};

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

impl MountTable {
    /// Whether `statvfs` on `path` is safe to run in the background without triggering `autofs`
    /// automounts or blocking on remote or userspace `fuse.*` daemons.
    pub fn is_safe_local_usage_mount(&self, path: &Path) -> bool {
        self.innermost(path)
            .is_some_and(|entry| is_local_block_fs_type(&entry.mount_type.fs_type))
    }

    /// The device and source mounted exactly at `path`; an ancestor's mount does not count.
    pub fn block_device_at(&self, path: &Path) -> Option<((u32, u32), &Path)> {
        let entry = self
            .entries
            .iter()
            .rev()
            .find(|entry| entry.site.point == path)?;
        Some((entry.device, entry.source.as_deref()?))
    }

    /// Whether `path` is the mount point of a network share or a FUSE filesystem that no block
    /// device backs. A folder inside such a mount does not count.
    pub fn is_deviceless_mount(&self, path: &Path) -> bool {
        self.entries
            .iter()
            .rev()
            .find(|entry| entry.site.point == path)
            .is_some_and(|entry| {
                entry.mount_type.fs_type != "fuseblk"
                    && matches!(
                        family(&entry.mount_type.fs_type),
                        Family::Fuse | Family::Nfs | Family::Nfs4 | Family::Smb
                    )
                    && !entry.source.as_deref().is_some_and(is_device_node)
            })
    }

    /// The mount point, device number and source of each mount a block device backs. A mount
    /// hidden under a later one at the same point is left out.
    pub(crate) fn block_backed(&self) -> Vec<(&Path, (u32, u32), &Path)> {
        self.active_by_point()
            .into_values()
            .filter_map(|entry| Some((entry.site.point.as_path(), block_backing(entry)?)))
            .map(|(point, (device, source))| (point, device, source))
            .collect()
    }

    /// The mount point of each stacked filesystem that encrypts what it stores, such as
    /// gocryptfs or eCryptfs. A mount hidden under a later one at the same point is left out.
    pub(crate) fn encrypting_overlays(&self) -> Vec<&Path> {
        self.active_by_point()
            .into_iter()
            .filter(|(_, entry)| is_encrypting_overlay(&entry.mount_type.fs_type))
            .map(|(point, _)| point)
            .collect()
    }

    /// The device number and source of the block device behind the mount `path` is on. An
    /// encrypting overlay is looked through: its files are stored on the mount below it.
    pub(crate) fn block_backing(&self, path: &Path) -> Option<((u32, u32), &Path)> {
        block_backing(self.innermost_matching(path, |entry| {
            !is_encrypting_overlay(&entry.mount_type.fs_type)
        })?)
    }

    /// Mounted local block filesystems, deduplicated per backing block device so Btrfs subvolumes
    /// and bind mounts sharing one filesystem collapse to their shallowest mount point.
    pub fn local_block_mounts(&self) -> Vec<LocalBlockMount> {
        let mut best_by_device: HashMap<BlockDeviceKey, LocalBlockMount> = HashMap::new();
        for mount in self
            .active_by_point()
            .into_values()
            .filter_map(local_block_mount)
        {
            let key = block_device_key(mount.device, &mount.source);
            match best_by_device.get(&key) {
                Some(best) if mount_point_order(&best.mount_point, &mount.mount_point).is_le() => {}
                _ => _ = best_by_device.insert(key, mount),
            }
        }
        let mut mounts: Vec<LocalBlockMount> = best_by_device.into_values().collect();
        mounts.sort_by(|left, right| mount_point_order(&left.mount_point, &right.mount_point));
        mounts
    }

    /// The mount each point shows: the last one mounted there.
    pub(super) fn active_by_point(&self) -> HashMap<&Path, &MountEntry> {
        self.entries
            .iter()
            .map(|entry| (entry.site.point.as_path(), entry))
            .collect()
    }
}

fn local_block_mount(entry: &MountEntry) -> Option<LocalBlockMount> {
    let source = entry.source.as_deref()?;
    let local = is_local_block_source(source) && is_local_block_fs_type(&entry.mount_type.fs_type);
    (local && !is_ignored_system_subpath(&entry.site.point)).then(|| LocalBlockMount {
        mount_point: entry.site.point.clone(),
        source: source.to_path_buf(),
        device: entry.device,
        fs_type: entry.mount_type.fs_type.clone(),
    })
}

fn block_backing(entry: &MountEntry) -> Option<((u32, u32), &Path)> {
    let source = entry.source.as_deref()?;
    (is_device_node(source) && is_local_block_fs_type(&entry.mount_type.fs_type))
        .then_some((entry.device, source))
}

fn is_local_block_fs_type(fs_type: &str) -> bool {
    !is_virtual_fs_type(fs_type)
        && (fs_type == "fuseblk" || !is_remote_fs_type(fs_type))
        && fs_type != "squashfs"
}

/// libfuse reports `/dev/fuse` as the source of a mount that names none.
fn is_device_node(source: &Path) -> bool {
    source.starts_with("/dev") && source != Path::new("/dev/fuse")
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

pub(super) fn is_ignored_system_subpath(mount_point: &Path) -> bool {
    const IGNORED: &[&str] = &[
        "/snap",
        "/var/snap",
        "/run/credentials",
        "/var/lib/docker",
        "/var/lib/containers",
        "/var/lib/kubelet",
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

pub(super) fn mount_point_order(left: &Path, right: &Path) -> std::cmp::Ordering {
    mount_point_order_key(left).cmp(&mount_point_order_key(right))
}
