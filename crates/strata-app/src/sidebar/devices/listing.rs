// SPDX-License-Identifier: MIT

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

use gio::prelude::*;
use strata_components::sidebar::LockState;
use strata_core::{i18n::tr, model::Location};
use strata_fs::adapters::{
    LocalBlockMount, MountTable, gio_file_for_location, location_for_file, mount_watch,
};

use super::super::places::location_description;
use super::{
    MediaRelease,
    crypto::{
        gio_mount_is_encrypted, gio_volume_is_encrypted, gio_volume_is_locked,
        orphaned_password_drives,
    },
    order::{DeviceHome, DevicePlacement, DriveRank, group_by_drive},
    probes::{is_exclusively_held, is_system_mount},
    release::{DeviceIds, ids_for_drive, ids_for_mount, ids_for_volume},
    release_action,
};

/// A mounted local block filesystem omitted by GIO, surfaced in Settings so users can hide/show it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct SystemMountEntry {
    pub(crate) key: String,
    pub(crate) label: String,
    pub(crate) path: String,
}

/// The GIO object (or mount-table entry) a row stands for.
#[derive(Clone, Debug)]
pub(super) enum Source {
    Volume(gio::Volume),
    PasswordDrive(gio::Drive),
    Mount(gio::Mount),
    SystemMount {
        source: PathBuf,
        hide_key: String,
    },
    #[cfg(test)]
    Synthetic,
    #[cfg(test)]
    SyntheticObserved {
        tag: String,
        events: std::rc::Rc<std::cell::RefCell<Vec<(String, &'static str)>>>,
    },
}

/// One row of DEVICES as the monitor shows it.
#[derive(Clone, Debug)]
pub(super) struct Seen {
    pub(super) id: String,
    /// The system's name, before any label the user gave it.
    pub(super) name: String,
    /// The key of a user's label in the settings (`label_id` in `drive_dialogs.rs`).
    pub(super) label_id: Option<String>,
    /// Where it is mounted.
    pub(super) root: Option<Location>,
    pub(super) description: String,
    pub(super) release: Option<MediaRelease>,
    pub(super) lock: Option<LockState>,
    pub(super) can_mount: bool,
    pub(super) can_format: bool,
    pub(super) has_properties: bool,
    pub(super) network: bool,
    pub(super) can_disconnect: bool,
    /// Mounted from `/etc/fstab` for the system: releasing it takes an administrator.
    pub(super) system_mount: bool,
    pub(super) ids: DeviceIds,
    pub(super) source: Source,
}

pub(super) fn read(
    local_only: bool,
    show_system_mounts: bool,
    hidden_system_mounts: &[String],
) -> (Vec<Vec<Seen>>, Vec<SystemMountEntry>) {
    let monitor = gio::VolumeMonitor::get();
    let volumes = monitor.volumes();
    let password_drives = orphaned_password_drives(&volumes, &monitor.connected_drives());
    let mut rows: Vec<(DevicePlacement, Seen)> = volumes
        .iter()
        .filter(|volume| !hides_volume(volume, local_only))
        .map(|volume| {
            let row = volume_row(volume);
            (volume_placement(volume, &row.id), row)
        })
        .collect();
    rows.extend(
        password_drives
            .into_iter()
            .map(|drive| (password_drive_placement(&drive), password_drive_row(drive))),
    );
    rows.extend(
        mounts_without_volumes(&monitor, &volumes, local_only)
            .into_iter()
            .map(|(location, mount)| {
                let network = is_network_share(&location);
                (
                    mount_placement(&mount, network),
                    mount_row(location, mount, network),
                )
            }),
    );
    let mut available_system_mounts = Vec::new();
    if show_system_mounts {
        let table = mount_watch::latest();
        let (system_rows, entries) = system_mount_rows(&table, &rows, hidden_system_mounts);
        rows.extend(system_rows);
        available_system_mounts = entries;
    }
    (finalize_rows(rows), available_system_mounts)
}

/// Builds sidebar rows for mounted local block filesystems omitted by GIO, and returns the full
/// list of detected system mounts (including hidden ones) for Settings toggles.
pub(super) fn system_mount_rows(
    table: &MountTable,
    existing: &[(DevicePlacement, Seen)],
    hidden_system_mounts: &[String],
) -> (Vec<(DevicePlacement, Seen)>, Vec<SystemMountEntry>) {
    let existing_roots: HashSet<PathBuf> = existing
        .iter()
        .filter_map(|(_, seen)| seen.root.as_ref()?.native_path().map(Path::to_path_buf))
        .collect();
    let mut existing_devices: HashSet<PathBuf> = existing
        .iter()
        .filter_map(|(_, seen)| seen.ids.unix_device.as_deref().map(PathBuf::from))
        .collect();
    let mut existing_major_minors: HashSet<(u32, u32)> = HashSet::new();
    for root in &existing_roots {
        if let Some((device, source)) = table.block_device_at(root) {
            if device.0 != 0 {
                existing_major_minors.insert(device);
            }
            existing_devices.insert(source.to_path_buf());
        }
    }
    let hidden: HashSet<&str> = hidden_system_mounts.iter().map(String::as_str).collect();
    let mut rows = Vec::new();
    let mut entries = Vec::new();
    for mount in table.local_block_mounts() {
        let duplicate = existing_roots.contains(&mount.mount_point)
            || existing_devices.contains(&mount.source)
            || (mount.device.0 != 0 && existing_major_minors.contains(&mount.device));
        if duplicate {
            continue;
        }
        let (entry, row) = system_mount_row(mount);
        let is_hidden = hidden.contains(entry.key.as_str());
        entries.push(entry);
        if !is_hidden {
            rows.push(row);
        }
    }
    (rows, entries)
}

fn system_mount_row(mount: LocalBlockMount) -> (SystemMountEntry, (DevicePlacement, Seen)) {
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

pub(super) fn finalize_rows(rows: Vec<(DevicePlacement, Seen)>) -> Vec<Vec<Seen>> {
    let mut groups = group_by_drive(rows);
    disambiguate_ids(&mut groups);
    groups
}

/// Guarantees every `Seen.id` across all drive groups is strictly unique.
pub(super) fn disambiguate_ids(groups: &mut [Vec<Seen>]) {
    let mut used = HashSet::new();
    let mut next_suffix: HashMap<String, usize> = HashMap::new();
    for seen in groups.iter_mut().flatten() {
        if used.insert(seen.id.clone()) {
            continue;
        }
        let base = seen.id.clone();
        let suffix = next_suffix.entry(base.clone()).or_insert(2);
        loop {
            let candidate = format!("{base}#{}", *suffix);
            *suffix += 1;
            if used.insert(candidate.clone()) {
                seen.id = candidate;
                break;
            }
        }
    }
}

fn volume_row(volume: &gio::Volume) -> Seen {
    let mount = volume.get_mount();
    let root = mount
        .as_ref()
        .and_then(|mount| location_for_file(&mount.root()));
    let (mount_can_eject, mount_can_unmount) = mount.as_ref().map_or((false, false), |mount| {
        (mount.can_eject(), mount.can_unmount())
    });
    let uuid = volume
        .uuid()
        .or_else(|| mount.as_ref().and_then(MountExt::uuid));
    let uri = mount.as_ref().map(|mount| mount.root().uri());
    let description = root
        .as_ref()
        .map(location_description)
        .or_else(|| unix_device(volume).map(String::from))
        .unwrap_or_default();
    let lock = gio_volume_is_encrypted(volume).then_some(if gio_volume_is_locked(volume) {
        LockState::Locked
    } else {
        LockState::Unlocked
    });
    let removable = crate::drive_ops::is_eligible(Some(volume));
    let system_mount = root.as_ref().is_some_and(mounted_by_system);
    Seen {
        id: row_id_for_volume_with_mount(volume, mount.as_ref()),
        name: volume.name().to_string(),
        label_id: label_identity(uuid.as_deref(), uri.as_deref()),
        can_mount: removable && root.is_none() && volume.can_mount(),
        can_format: removable,
        has_properties: true,
        root,
        description,
        release: release_action(
            drive_can_power_off(volume.drive()),
            volume.can_eject(),
            mount_can_eject,
            mount_can_unmount,
        ),
        lock,
        network: false,
        can_disconnect: false,
        system_mount,
        ids: ids_for_volume(volume),
        source: Source::Volume(volume.clone()),
    }
}

fn password_drive_row(drive: gio::Drive) -> Seen {
    let name = drive.name().to_string();
    Seen {
        id: drive_identity(&drive).unwrap_or_else(|| format!("drive:{name}")),
        description: String::new(),
        name,
        label_id: None,
        root: None,
        release: release_action(false, drive.can_eject(), false, false),
        lock: Some(LockState::Locked),
        can_mount: false,
        can_format: false,
        has_properties: false,
        network: false,
        can_disconnect: false,
        system_mount: false,
        ids: ids_for_drive(&drive),
        source: Source::PasswordDrive(drive),
    }
}

pub(super) fn mount_release_capabilities(
    network: bool,
    can_eject: bool,
    can_power_off: bool,
    can_unmount: bool,
) -> (Option<MediaRelease>, bool) {
    if network {
        // A share is disconnected from its menu, never ejected (`append_network_share`).
        (None, can_unmount)
    } else {
        (
            release_action(can_power_off, false, can_eject, can_unmount),
            false,
        )
    }
}

/// GVfs's "Safely Remove": a drive that stops by shutting down (UDisks2 `CanPowerOff`).
fn drive_can_power_off(drive: Option<gio::Drive>) -> bool {
    drive.is_some_and(|drive| {
        drive.can_stop() && drive.start_stop_type() == gio::DriveStartStopType::Shutdown
    })
}

fn mount_row(location: Location, mount: gio::Mount, network: bool) -> Seen {
    let uri = mount.root().uri();
    let (release, can_disconnect) = mount_release_capabilities(
        network,
        mount.can_eject(),
        drive_can_power_off(mount.drive()),
        mount.can_unmount(),
    );
    let lock = (!network && gio_mount_is_encrypted(&mount)).then_some(LockState::Unlocked);
    let can_format = !network && crate::drive_ops::is_eligible(mount.volume().as_ref());
    let system_mount = !network && mounted_by_system(&location);
    Seen {
        id: uri.to_string(),
        name: mount.name().to_string(),
        label_id: label_identity(mount.uuid().as_deref(), Some(&uri)),
        description: location_description(&location),
        root: Some(location),
        release,
        lock,
        can_mount: false,
        can_format,
        has_properties: !network,
        network,
        can_disconnect,
        system_mount,
        ids: ids_for_mount(&mount),
        source: Source::Mount(mount),
    }
}

fn mounted_by_system(root: &Location) -> bool {
    root.native_path().is_some_and(is_system_mount)
}

pub(super) fn deduplicate_mount_roots<T>(
    mounts: impl IntoIterator<Item = (gio::File, T)>,
    local_only: bool,
) -> Vec<(Location, T)> {
    let mut seen = HashSet::new();
    mounts
        .into_iter()
        .filter_map(|(root, mount)| {
            let location = location_for_file(&root)?;
            let shown = !local_only || location.native_path().is_some();
            (shown && seen.insert(location.clone())).then_some((location, mount))
        })
        .collect()
}

fn mounts_without_volumes(
    monitor: &gio::VolumeMonitor,
    volumes: &[gio::Volume],
    local_only: bool,
) -> Vec<(Location, gio::Mount)> {
    let candidates = monitor
        .mounts()
        .into_iter()
        .filter(|mount| {
            !mount.is_shadowed()
                && !mount
                    .volume()
                    .is_some_and(|volume| volumes.contains(&volume))
        })
        .map(|mount| (mount.root(), mount));
    deduplicate_mount_roots(candidates, local_only)
}

fn hides_volume(volume: &gio::Volume, local_only: bool) -> bool {
    let mount = volume.get_mount();
    if mount.is_none() {
        let class = volume.identifier(gio::VOLUME_IDENTIFIER_KIND_CLASS.as_str());
        if is_system_loop(class.as_deref(), volume.should_automount())
            || unix_device(volume).is_some_and(|device| is_exclusively_held(&device))
        {
            return true;
        }
    }
    if !local_only {
        return false;
    }
    match mount.and_then(|mount| location_for_file(&mount.root())) {
        Some(location) => location.native_path().is_none(),
        None => {
            unix_device(volume).is_none()
                || volume
                    .activation_root()
                    .is_some_and(|root| root.path().is_none())
        }
    }
}

pub(super) fn is_system_loop(class: Option<&str>, should_automount: bool) -> bool {
    class == Some("loop") && !should_automount
}

pub(super) fn unix_device(volume: &gio::Volume) -> Option<glib::GString> {
    volume.identifier(gio::VOLUME_IDENTIFIER_KIND_UNIX_DEVICE.as_str())
}

pub(super) fn row_id_for_volume(volume: &gio::Volume) -> String {
    let mount = volume.get_mount();
    row_id_for_volume_with_mount(volume, mount.as_ref())
}

fn row_id_for_volume_with_mount(volume: &gio::Volume, mount: Option<&gio::Mount>) -> String {
    let uri = mount
        .map(|mount| mount.root().uri())
        .or_else(|| volume.activation_root().map(|root| root.uri()));
    let drive_id = volume.drive().and_then(|drive| drive_identity(&drive));
    volume_row_id(VolumeRowKey {
        unix_device: unix_device(volume).as_deref(),
        uuid: volume.uuid().as_deref(),
        drive_identifier: drive_id.as_deref(),
        root_uri: uri.as_deref(),
        name: &volume.name(),
    })
}

pub(super) fn volume_identity(volume: &gio::Volume) -> Option<String> {
    device_identity(
        unix_device(volume).as_deref(),
        volume.uuid().as_deref(),
        volume
            .drive()
            .and_then(|drive| drive_identity(&drive))
            .as_deref(),
    )
}

pub(super) fn drive_identity(drive: &gio::Drive) -> Option<String> {
    device_identity(
        drive
            .identifier(gio::VOLUME_IDENTIFIER_KIND_UNIX_DEVICE.as_str())
            .as_deref(),
        drive
            .identifier(gio::VOLUME_IDENTIFIER_KIND_UUID.as_str())
            .as_deref(),
        None,
    )
}

fn drive_home(drive: Option<gio::Drive>) -> DeviceHome {
    drive.map_or(DeviceHome::NoDrive, |drive| {
        DeviceHome::Drive(DriveRank {
            sort_key: drive
                .sort_key()
                .filter(|key| !key.is_empty())
                .map(String::from),
            name: drive.name().to_string(),
            identity: drive_identity(&drive),
        })
    })
}

fn volume_placement(volume: &gio::Volume, id: &str) -> DevicePlacement {
    DevicePlacement {
        home: drive_home(volume.drive()),
        rank: 1,
        name: volume.name().to_string(),
        identity: Some(id.to_owned()),
    }
}

fn password_drive_placement(drive: &gio::Drive) -> DevicePlacement {
    DevicePlacement {
        home: drive_home(Some(drive.clone())),
        rank: 1,
        name: drive.name().to_string(),
        identity: drive_identity(drive),
    }
}

fn mount_placement(mount: &gio::Mount, network_share: bool) -> DevicePlacement {
    DevicePlacement {
        home: if network_share {
            DeviceHome::Network
        } else {
            drive_home(mount.drive())
        },
        rank: 1,
        name: mount.name().to_string(),
        identity: Some(mount.root().uri().to_string()),
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct VolumeRowKey<'a> {
    pub(super) unix_device: Option<&'a str>,
    pub(super) uuid: Option<&'a str>,
    pub(super) drive_identifier: Option<&'a str>,
    pub(super) root_uri: Option<&'a str>,
    pub(super) name: &'a str,
}

fn trimmed(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

/// The base row ID for a volume before list-level uniqueness disambiguation.
///
/// Without `unix_device`, cloned volumes or sibling partitions can share a UUID,
/// parent drive identifier, or name; appending the mount or activation root URI
/// keeps their IDs distinct and stable across refreshes and sibling removals.
pub(super) fn volume_row_id(key: VolumeRowKey<'_>) -> String {
    let unix_device = trimmed(key.unix_device);
    let base = device_identity(unix_device, key.uuid, key.drive_identifier)
        .unwrap_or_else(|| format!("volume:{}", key.name));
    match (unix_device, trimmed(key.root_uri)) {
        (None, Some(uri)) => format!("{base}@{uri}"),
        _ => base,
    }
}

/// The first of the device's path, its UUID and its drive's identifier that it has.
pub(super) fn device_identity(
    unix_device: Option<&str>,
    uuid: Option<&str>,
    drive_identifier: Option<&str>,
) -> Option<String> {
    [unix_device, uuid, drive_identifier]
        .into_iter()
        .find_map(trimmed)
        .map(ToOwned::to_owned)
}

/// The settings key of a device's label: its volume's UUID, else its mount's root.
pub(super) fn label_identity(uuid: Option<&str>, root_uri: Option<&str>) -> Option<String> {
    [("volume", uuid), ("root", root_uri)]
        .into_iter()
        .find_map(|(namespace, value)| {
            value
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(|value| format!("{namespace}:{value}"))
        })
}

pub(super) fn is_network_share(location: &Location) -> bool {
    strata_fs::services::is_network_share(location)
}
