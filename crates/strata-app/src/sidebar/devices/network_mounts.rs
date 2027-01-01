// SPDX-License-Identifier: MIT

//! NFS and CIFS shares the system mounts itself, which GIO's volume monitor may not report.
//!
//! The rows come from the mount table alone: nothing here stats, lists or contacts a share, so a
//! NAS that has gone away cannot stall the sidebar. They carry no eject or disconnect action,
//! because only whoever mounted the share can release it.

use std::{collections::HashSet, path::PathBuf};

use strata_core::model::Location;
use strata_fs::adapters::{MountTable, NativeNetworkMount, gio_file_for_location};

use gio::prelude::*;

use super::super::places::location_description;
use super::{
    listing::{Seen, Source, label_identity},
    order::{DeviceHome, DevicePlacement},
    probes,
    release::DeviceIds,
};

/// The shares GIO lists already, by where they are mounted, so no share gets a second row.
fn listed_roots(existing: &[(DevicePlacement, Seen)]) -> HashSet<PathBuf> {
    existing
        .iter()
        .filter_map(|(_, seen)| seen.root.as_ref()?.native_path().map(PathBuf::from))
        .collect()
}

/// `/etc/fstab` can keep a mount out of file managers with `x-gvfs-hide`, as GIO honours it.
pub(super) fn fstab_hides(options: Option<&str>) -> bool {
    options
        .unwrap_or_default()
        .split(',')
        .any(|option| option.trim() == "x-gvfs-hide")
}

pub(super) fn rows(
    table: &MountTable,
    existing: &[(DevicePlacement, Seen)],
) -> Vec<(DevicePlacement, Seen)> {
    let listed = listed_roots(existing);
    table
        .native_network_mounts()
        .into_iter()
        .filter(|mount| !listed.contains(&mount.mount_point))
        .filter(|mount| !probes::is_hidden_by_fstab(&mount.mount_point))
        .map(row)
        .collect()
}

fn row(mount: NativeNetworkMount) -> (DevicePlacement, Seen) {
    let name = mount.mount_point.file_name().map_or_else(
        || mount.mount_point.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    let location = Location::local(&mount.mount_point);
    let uri = gio_file_for_location(&location).uri();
    let id = format!("native-network:{uri}");
    let placement = DevicePlacement {
        home: DeviceHome::Network,
        rank: 1,
        name: name.clone(),
        identity: Some(id.clone()),
    };
    let seen = Seen {
        id,
        label_id: label_identity(None, Some(&uri)),
        description: location_description(&location),
        root: Some(location),
        name,
        release: None,
        lock: None,
        can_mount: false,
        can_format: false,
        has_properties: false,
        network: true,
        can_disconnect: false,
        system_mount: true,
        ids: DeviceIds {
            unix_device: None,
            uuid: None,
            mount_root: Some(mount.mount_point),
        },
        source: Source::NativeNetwork,
    };
    (placement, seen)
}

#[cfg(test)]
mod tests;
