// SPDX-License-Identifier: MIT

//! Mounted local block filesystems that GIO omits, such as `/`, listed under DEVICES on request.

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

use gio::prelude::*;
use rune::Tx;
use strata_core::{i18n::tr, model::Location};
use strata_desktop::settings::Preferences;
use strata_fs::adapters::{LocalBlockMount, MountTable, gio_file_for_location};

use super::super::places::location_description;
use super::{
    listing::{Seen, Source, label_identity},
    order::{DeviceHome, DevicePlacement},
    release::DeviceIds,
};
use crate::{App, shell};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct SystemMountEntry {
    pub(crate) key: String,
    pub(crate) label: String,
    pub(crate) path: String,
}

/// The system-drive preferences DEVICES was last listed with, and what the mount table offered.
#[derive(Default)]
pub(in crate::sidebar) struct SystemMounts {
    pub(super) show: bool,
    pub(super) hidden: Vec<String>,
    /// Includes the hidden ones, so that Settings can offer them back.
    pub(super) available: Vec<SystemMountEntry>,
}

impl SystemMounts {
    pub(in crate::sidebar) fn follows(&self, saved: &Preferences) -> bool {
        self.show == saved.sidebar_show_system_mounts
            && self.hidden == saved.sidebar_hidden_system_mounts
    }

    pub(in crate::sidebar) fn available(&self) -> &[SystemMountEntry] {
        &self.available
    }

    #[cfg(test)]
    pub(in crate::sidebar) fn listed_with(&self) -> (bool, &[String]) {
        (self.show, &self.hidden)
    }
}

pub(in crate::sidebar) fn hide(app: &mut App, id: &str, tx: &mut Tx) {
    let hide_key = app
        .sidebar
        .devices
        .find(id)
        .and_then(|seen| match &seen.source {
            Source::SystemMount { hide_key, .. } => Some(hide_key.clone()),
            _ => None,
        });
    let Some(hide_key) = hide_key else {
        return;
    };
    shell::saved(app).change(move |settings| {
        if !settings.sidebar_hidden_system_mounts.contains(&hide_key) {
            settings.sidebar_hidden_system_mounts.push(hide_key);
        }
    });
    super::refresh(app, Some(tx));
}

/// What the monitor already lists, so that no filesystem gets a second row.
struct Listed {
    roots: HashSet<PathBuf>,
    devices: HashSet<PathBuf>,
    major_minors: HashSet<(u32, u32)>,
}

impl Listed {
    fn new(table: &MountTable, existing: &[(DevicePlacement, Seen)]) -> Self {
        let roots: HashSet<PathBuf> = existing
            .iter()
            .filter_map(|(_, seen)| seen.root.as_ref()?.native_path().map(Path::to_path_buf))
            .collect();
        let mut devices: HashSet<PathBuf> = existing
            .iter()
            .filter_map(|(_, seen)| seen.ids.unix_device.as_deref().map(PathBuf::from))
            .collect();
        // GIO may name a device by another symlink than mountinfo does.
        let mounted = roots.iter().filter_map(|root| table.block_device_at(root));
        let mut major_minors = HashSet::new();
        for (device, source) in mounted {
            if device.0 != 0 {
                major_minors.insert(device);
            }
            devices.insert(source.to_path_buf());
        }
        Self {
            roots,
            devices,
            major_minors,
        }
    }

    fn has(&self, mount: &LocalBlockMount) -> bool {
        self.roots.contains(&mount.mount_point)
            || self.devices.contains(&mount.source)
            || (mount.device.0 != 0 && self.major_minors.contains(&mount.device))
    }
}

/// The rows leave out hidden mounts; the entries keep them, for the Settings chips.
pub(super) fn rows(
    table: &MountTable,
    existing: &[(DevicePlacement, Seen)],
    hidden: &[String],
) -> (Vec<(DevicePlacement, Seen)>, Vec<SystemMountEntry>) {
    let listed = Listed::new(table, existing);
    let (entries, rows): (Vec<_>, Vec<_>) = table
        .local_block_mounts()
        .into_iter()
        .filter(|mount| !listed.has(mount))
        .map(row)
        .unzip();
    let rows = rows
        .into_iter()
        .zip(&entries)
        .filter(|(_, entry)| !hidden.contains(&entry.key))
        .map(|(row, _)| row)
        .collect();
    (rows, entries)
}

fn row(mount: LocalBlockMount) -> (SystemMountEntry, (DevicePlacement, Seen)) {
    let is_root = mount.mount_point == Path::new("/");
    let name = if is_root {
        tr("Root")
    } else {
        mount
            .mount_point
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| mount.mount_point.display().to_string())
    };
    let location = Location::local(&mount.mount_point);
    let uri = gio_file_for_location(&location).uri();
    let id = format!("system:{uri}");
    let hide_key = mount
        .mount_point
        .to_str()
        .map_or_else(|| uri.to_string(), str::to_owned);
    let description = location_description(&location);
    let entry = SystemMountEntry {
        key: hide_key.clone(),
        label: name.clone(),
        path: description.clone(),
    };
    let placement = DevicePlacement {
        home: DeviceHome::System,
        rank: u8::from(!is_root),
        name: name.clone(),
        identity: Some(id.clone()),
    };
    let seen = Seen {
        id,
        name,
        label_id: label_identity(None, Some(&uri)),
        root: Some(location),
        description,
        release: None,
        lock: None,
        can_mount: false,
        can_format: false,
        has_properties: true,
        network: false,
        can_disconnect: false,
        system_mount: true,
        ids: DeviceIds {
            unix_device: Some(mount.source.to_string_lossy().into_owned()),
            uuid: None,
            mount_root: Some(mount.mount_point),
        },
        source: Source::SystemMount {
            source: mount.source,
            hide_key,
        },
    };
    (entry, (placement, seen))
}
