// SPDX-License-Identifier: MIT

use std::path::{Path, PathBuf};

use gio::prelude::*;
use strata_core::model::Location;
use strata_fs::adapters::mount_watch;

#[cfg(test)]
mod tests;

/// How Devices lists a mount from the volume monitor's mount list.
#[derive(Clone, Copy, Debug)]
struct MountListing {
    shadowed: bool,
    volume_listed: bool,
}

impl MountListing {
    fn of(mount: &gio::Mount, volumes: &[gio::Volume]) -> Self {
        Self {
            shadowed: mount.is_shadowed(),
            volume_listed: mount
                .volume()
                .is_some_and(|volume| volumes.contains(&volume)),
        }
    }

    /// A listed volume's row already stands for its mount.
    fn has_own_row(self) -> bool {
        !self.shadowed && !self.volume_listed
    }
}

/// A mount's root, read as `location_for_file` reads it.
#[derive(Clone, Debug)]
struct MountRoot {
    native: bool,
    path: Option<PathBuf>,
}

impl MountRoot {
    fn of(mount: &gio::Mount) -> Self {
        let root = mount.root();
        Self {
            native: root.is_native(),
            path: root.path(),
        }
    }

    /// GVfs FUSE mirrors of remote shares have a path but are not native.
    fn local_path(self) -> Option<PathBuf> {
        self.path.filter(|_| self.native)
    }
}

fn local_device_roots(
    volume_mounts: impl IntoIterator<Item = MountRoot>,
    other_mounts: impl IntoIterator<Item = (MountRoot, MountListing)>,
) -> Vec<PathBuf> {
    volume_mounts
        .into_iter()
        .chain(
            other_mounts
                .into_iter()
                .filter(|(_, listing)| listing.has_own_row())
                .map(|(root, _)| root),
        )
        .filter_map(MountRoot::local_path)
        .collect()
}

fn device_mount_roots() -> Vec<PathBuf> {
    let monitor = gio::VolumeMonitor::get();
    let volumes = monitor.volumes();
    let volume_mounts: Vec<_> = volumes
        .iter()
        .filter_map(VolumeExt::get_mount)
        .map(|mount| MountRoot::of(&mount))
        .collect();
    let other_mounts = monitor
        .mounts()
        .into_iter()
        .map(|mount| (MountRoot::of(&mount), MountListing::of(&mount, &volumes)));
    local_device_roots(volume_mounts, other_mounts)
}

/// Home, the mounted local drives, and mounted network shares, read as the palette opens.
pub(super) fn global_search_roots() -> Vec<PathBuf> {
    search_roots(
        &crate::launch::home_directory(),
        mounted_drives().into_iter().chain(network_share_mounts()),
    )
}

/// The active remote location's URI, unchanged; `trash://` and `network://` have no tree.
pub(super) fn remote_root(active: Option<&Location>) -> Option<PathBuf> {
    let uri = active?.uri_value()?;
    let scheme = gio::glib::Uri::parse_scheme(uri)?;
    if ["trash", "network"]
        .iter()
        .any(|virtual_view| scheme.eq_ignore_ascii_case(virtual_view))
    {
        return None;
    }
    Some(PathBuf::from(uri))
}

fn network_share_mounts() -> Vec<PathBuf> {
    mount_watch::latest()
        .network_share_mounts()
        .map(Path::to_owned)
        .collect()
}

fn mounted_drives() -> Vec<PathBuf> {
    #[cfg(test)]
    return Vec::new();
    #[cfg(not(test))]
    device_mount_roots()
}

fn search_roots(home: &Path, mounts: impl IntoIterator<Item = PathBuf>) -> Vec<PathBuf> {
    let mut mounts: Vec<_> = mounts
        .into_iter()
        .filter(|root| is_searched_mount(home, root))
        .collect();
    mounts.sort();
    mounts.dedup();
    std::iter::once(home.to_owned()).chain(mounts).collect()
}

fn is_searched_mount(home: &Path, root: &Path) -> bool {
    root.is_absolute()
        && root != home
        && !gio_unix::functions::is_mount_path_system_internal(root)
        && !is_gvfs_mirror(root)
}

/// Under `/run/user/<uid>/gvfs`, where GVfs mirrors remote locations.
fn is_gvfs_mirror(root: &Path) -> bool {
    root.strip_prefix("/run/user").is_ok_and(|relative| {
        relative
            .components()
            .nth(1)
            .is_some_and(|part| part.as_os_str() == "gvfs")
    })
}
