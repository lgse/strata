// SPDX-License-Identifier: MIT

use std::{
    fs,
    os::{fd::BorrowedFd, unix::fs::MetadataExt},
    path::{Path, PathBuf},
};

use super::{FsEnvironment, System};
use crate::adapters::volume::mount_watch;

/// Deeper than any real stack of partitions, RAID, LVM and dm-crypt.
const MAX_STACK_DEPTH: usize = 8;

/// The sysfs node of the block device `fd` is stored on.
pub(super) fn device_of(system: &System, fd: BorrowedFd<'_>) -> Option<PathBuf> {
    let mut device = rustix::fs::fstat(fd).ok()?.st_dev;
    if rustix::fs::major(device) == 0 {
        // Btrfs shows an anonymous device number: the source node has the real one.
        let (_, site) = system.mount_type(fd)?;
        let table = mount_watch::latest();
        let (_, source) = table.block_device_at(&site.point)?;
        device = fs::metadata(source).ok()?.rdev();
    }
    let (major, minor) = (rustix::fs::major(device), rustix::fs::minor(device));
    fs::canonicalize(format!("/sys/dev/block/{major}:{minor}")).ok()
}

pub(super) fn is_external(node: &Path) -> bool {
    stacked_on_external(node, MAX_STACK_DEPTH)
}

fn stacked_on_external(node: &Path, depth: usize) -> bool {
    let below = fs::read_dir(node.join("slaves"))
        .into_iter()
        .flatten()
        .filter_map(|below| fs::canonicalize(below.ok()?.path()).ok())
        .collect::<Vec<_>>();
    if !below.is_empty() {
        return depth > 0
            && below
                .iter()
                .any(|node| stacked_on_external(node, depth - 1));
    }
    let says = |disk: &Path, attribute: &str, value: &str| {
        fs::read_to_string(disk.join(attribute)).is_ok_and(|read| read.trim() == value)
    };
    // A partition's attributes are its disk's, one level up.
    node.ancestors()
        .take(2)
        .any(|disk| says(disk, "removable", "1") || says(disk, "device/type", "SD"))
        || node.components().any(|part| {
            part.as_os_str()
                .as_encoded_bytes()
                .strip_prefix(b"usb")
                .is_some_and(|bus| !bus.is_empty() && bus.iter().all(u8::is_ascii_digit))
        })
}

#[cfg(test)]
mod tests;
