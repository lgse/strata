// SPDX-License-Identifier: MIT

use std::{cell::Cell, collections::HashMap, rc::Rc};

use gio::prelude::*;
use rune::Tx;
use strata_components::sidebar::{Device, ItemId, LockState, Release};
use strata_core::{i18n::tr, model::Location};
use strata_fs::adapters::{MountTable, mount_watch};
use strata_kit::icons::IconName;

use super::places::{self, Navigation};
use crate::{App, shell, slots::Later};

mod crypto;
mod listing;
mod lock;
mod network_mounts;
mod order;
mod probes;
mod release;
mod system_mounts;
mod unlock;
pub(crate) mod unlock_argument;
mod usage;

#[cfg(test)]
mod tests;

use listing::{Seen, Source};
use release::{
    ReleaseTarget, key_for_mount, key_for_volume, release_kind, release_unplug, unmatched_pending,
};
pub(crate) use system_mounts::SystemMountEntry;
pub(super) use system_mounts::{SystemMounts, hide as hide_system_mount};
pub(super) use usage::recheck_all as recheck_usage;

/// The labels the user gave devices, by `label_identity`.
type Labels = HashMap<String, String>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum MediaRelease {
    EjectVolume,
    EjectMount,
    /// Unmount every volume of the drive, then power it off (`g_drive_stop`).
    PowerOffDrive,
    UnmountMount,
}

impl MediaRelease {
    pub(super) fn shown(self) -> Release {
        match self {
            Self::EjectVolume | Self::EjectMount => Release::Eject,
            Self::PowerOffDrive => Release::SafelyRemove,
            Self::UnmountMount => Release::Unmount,
        }
    }
}

/// What a device row's context menu needs in order to build its sections.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct DeviceMenuInfo {
    pub(super) id: String,
    pub(super) root: Option<Location>,
    pub(super) lock: Option<LockState>,
    pub(super) release: Option<MediaRelease>,
    pub(super) can_mount: bool,
    pub(super) can_format: bool,
    pub(super) can_label: bool,
    pub(super) can_hide: bool,
    pub(super) has_properties: bool,
    pub(super) network: bool,
    pub(super) can_disconnect: bool,
    pub(super) pending: bool,
}

pub(super) fn release_action(
    drive_can_power_off: bool,
    can_eject_volume: bool,
    mount_can_eject: bool,
    mount_can_unmount: bool,
) -> Option<MediaRelease> {
    // Thunar's order: g_drive_stop wins when the drive can stop. GVfs never lets
    // removable-media drives stop, so card readers and optical keep Eject.
    if drive_can_power_off {
        Some(MediaRelease::PowerOffDrive)
    } else if can_eject_volume {
        Some(MediaRelease::EjectVolume)
    } else if mount_can_eject {
        Some(MediaRelease::EjectMount)
    } else if mount_can_unmount {
        Some(MediaRelease::UnmountMount)
    } else {
        None
    }
}

#[cfg(test)]
type TestListing = Rc<dyn Fn(bool, bool, &[String]) -> (Vec<Vec<Seen>>, Vec<SystemMountEntry>)>;

thread_local! {
    /// Monotonic counter bumped whenever global device state (`VolumeMonitor`, async probe caches,
    /// or cross-tab release/unlock updates) changes so parked tabs refresh lazily on activation.
    static GENERATION: Cell<u64> = const { Cell::new(0) };
    #[cfg(test)]
    static TEST_LISTING: std::cell::RefCell<Option<TestListing>> =
        const { std::cell::RefCell::new(None) };
}

pub(super) fn bump_generation() {
    GENERATION.with(|generation| {
        generation.set(generation.get().wrapping_add(1));
    });
}

fn current_generation() -> u64 {
    GENERATION.with(Cell::get)
}

fn read_listing(
    local_only: bool,
    show_system_mounts: bool,
    hidden_system_mounts: &[String],
) -> Option<(Vec<Vec<Seen>>, Vec<SystemMountEntry>)> {
    if cfg!(test) {
        test_listing(local_only, show_system_mounts, hidden_system_mounts)
    } else {
        Some(listing::read(
            local_only,
            show_system_mounts,
            hidden_system_mounts,
        ))
    }
}

#[cfg(test)]
fn test_listing(
    local_only: bool,
    show_system_mounts: bool,
    hidden_system_mounts: &[String],
) -> Option<(Vec<Vec<Seen>>, Vec<SystemMountEntry>)> {
    let reader = TEST_LISTING.with(|slot| slot.borrow().clone());
    reader.map(|read| read(local_only, show_system_mounts, hidden_system_mounts))
}

#[cfg(not(test))]
fn test_listing(
    _local_only: bool,
    _show_system_mounts: bool,
    _hidden_system_mounts: &[String],
) -> Option<(Vec<Vec<Seen>>, Vec<SystemMountEntry>)> {
    None
}

/// A network share that is mounted now.
pub(crate) struct NetworkShare {
    pub(crate) id: String,
    pub(crate) root: Location,
    pub(crate) can_disconnect: bool,
    /// It is being disconnected.
    pub(crate) pending: bool,
}

/// What DEVICES shows, and what runs on its devices.
#[derive(Default)]
pub(super) struct Devices {
    /// The monitor's rows, one list per drive, as last read.
    seen: Vec<Vec<Seen>>,
    pub(super) system_mounts: SystemMounts,
    /// What C8 draws.
    shown: Vec<Device>,
    /// The mounted rows, with where each opens.
    rows: Vec<places::Row>,
    /// The global device-state generation last read into `seen`.
    generation: Option<u64>,
    watch: Option<Watch>,
    sidebar_watch: Option<release::SidebarWatch>,
}

impl Devices {
    pub(super) fn shown(&self) -> &[Device] {
        &self.shown
    }

    pub(super) fn rows(&self) -> &[places::Row] {
        &self.rows
    }

    /// Returns `(device_id, mount_root)` for every mounted, disconnectable, non-pending network share.
    pub(super) fn disconnectable_network_shares(&self) -> Vec<(String, Location)> {
        self.seen
            .iter()
            .flatten()
            .filter_map(|seen| {
                if !seen.network || !seen.can_disconnect || release::is_pending(&seen.ids) {
                    return None;
                }
                let root = seen.root.as_ref()?.clone();
                Some((seen.id.clone(), root))
            })
            .collect()
    }

    pub(super) fn network_shares(&self) -> Vec<NetworkShare> {
        let shares = self.seen.iter().flatten().filter(|seen| seen.network);
        shares
            .filter_map(|seen| {
                Some(NetworkShare {
                    id: seen.id.clone(),
                    root: seen.root.clone()?,
                    can_disconnect: seen.can_disconnect,
                    pending: release::is_pending(&seen.ids),
                })
            })
            .collect()
    }

    fn find(&self, id: &str) -> Option<&Seen> {
        self.seen.iter().flatten().find(|seen| seen.id == id)
    }

    pub(super) fn menu_info(&self, id: &str) -> Option<DeviceMenuInfo> {
        let seen = self.find(id)?;
        Some(DeviceMenuInfo {
            id: seen.id.clone(),
            root: seen.root.clone(),
            lock: seen.lock,
            release: seen.release,
            can_mount: seen.can_mount,
            can_format: seen.can_format,
            can_label: seen.has_properties && seen.label_id.is_some(),
            can_hide: matches!(seen.source, Source::SystemMount { .. }),
            has_properties: seen.has_properties,
            network: seen.network,
            can_disconnect: seen.can_disconnect,
            pending: release::is_pending(&seen.ids),
        })
    }

    pub(super) fn dress(
        &mut self,
        labels: &Labels,
        mounts: &MountTable,
        is_claimed: impl Fn(&Location) -> bool,
    ) {
        let owner_id = self
            .sidebar_watch
            .as_ref()
            .map_or(0, release::SidebarWatch::id);
        usage::track_active_devices(owner_id, &self.seen);
        let mut live_ids = Vec::new();
        let mut shown = Vec::new();
        let mut rows = Vec::new();
        let mut has_live_group = false;
        for group in &self.seen {
            if group.is_empty() {
                continue;
            }
            let mut emitted_in_group = false;
            for seen in group {
                live_ids.push(seen.ids.clone());
                if claimable_root(seen, mounts).is_some_and(&is_claimed) {
                    continue;
                }
                let row = device(seen, labels, release::is_pending(&seen.ids))
                    .divider_before(has_live_group && !emitted_in_group);
                shown.push(row);
                if let Some(place) = place_row(seen) {
                    rows.push(place);
                }
                emitted_in_group = true;
            }
            if emitted_in_group {
                has_live_group = true;
            }
        }
        shown.extend(
            unmatched_pending(&live_ids)
                .into_iter()
                .enumerate()
                .map(|(index, key)| {
                    Device::new(
                        format!("releasing-{index}"),
                        key.display_name,
                        IconName::Drive,
                        "",
                    )
                    .mounted(false)
                    .pending(true)
                }),
        );
        self.shown = shown;
        self.rows = rows;
    }
}

/// Where `seen` is mounted, if a plugin's row may stand in for it. Disks and phones always stay.
fn claimable_root<'a>(seen: &'a Seen, mounts: &MountTable) -> Option<&'a Location> {
    let root = seen.root.as_ref()?;
    let deviceless = || {
        root.native_path()
            .is_some_and(|path| mounts.is_deviceless_mount(path))
    };
    (seen.network || deviceless()).then_some(root)
}

/// The C8 row of what the monitor shows.
fn device(seen: &Seen, labels: &Labels, releasing: bool) -> Device {
    let icon = if seen.network {
        IconName::Network
    } else {
        IconName::Drive
    };
    let disk_usage = (!releasing)
        .then(|| usage::usage_for_device(seen))
        .flatten();
    let description = match disk_usage {
        Some(disk_usage) => usage::format_device_description(&seen.description, disk_usage),
        None => seen.description.clone(),
    };
    let mut row = Device::new(
        seen.id.clone(),
        display_name(seen.label_id.as_deref(), &seen.name, labels),
        icon,
        description,
    )
    .mounted(seen.root.is_some())
    .pending(releasing);
    if let Some(disk_usage) = disk_usage {
        row = row.usage(disk_usage.used, disk_usage.total);
    }
    if let Some(lock) = seen.lock {
        row = row.lock(lock);
    }
    // A system mount keeps its release in the context menu and Properties only.
    if let Some(release) = seen.release.filter(|_| !seen.system_mount) {
        row = row.release(release.shown());
    }
    row
}

pub(super) fn display_name(label_id: Option<&str>, name: &str, labels: &Labels) -> String {
    label_id
        .and_then(|id| labels.get(id))
        .filter(|label| crate::device_labels::is_shown_label(label))
        .cloned()
        .unwrap_or_else(|| name.to_owned())
}

fn place_row(seen: &Seen) -> Option<places::Row> {
    let navigation = match seen.source {
        Source::Volume(_)
        | Source::PasswordDrive(_)
        | Source::SystemMount { .. }
        | Source::NativeNetwork => Navigation::Direct,
        Source::Mount(_) => Navigation::Validate,
        #[cfg(test)]
        Source::Synthetic | Source::SyntheticObserved { .. } => Navigation::Direct,
    };
    Some(places::Row {
        item: ItemId::Device(seen.id.clone()),
        location: seen.root.clone()?,
        navigation,
    })
}

pub(super) fn start(app: &mut App, tx: Option<&mut Tx>) {
    app.sidebar.devices.sidebar_watch = Some(release::register_sidebar(app));
    if !cfg!(test) {
        app.sidebar.devices.watch = Some(Watch::new(&app.sidebar.later));
    }
    refresh(app, tx);
}

/// Reads the monitor again. In tests, uses an installed synthetic listing source if present and
/// otherwise keeps seeded rows so tests never list the machine's drives.
pub(super) fn refresh(app: &mut App, tx: Option<&mut Tx>) {
    let generation = current_generation();
    let local_only = crate::chooser::local_only(app);
    let saved = shell::preferences(app);
    let show = saved.sidebar_show_system_mounts;
    let hidden = saved.sidebar_hidden_system_mounts.clone();
    let listing = read_listing(local_only, show, &hidden);
    let devices = &mut app.sidebar.devices;
    (devices.system_mounts.show, devices.system_mounts.hidden) = (show, hidden);
    if let Some((seen, available)) = listing {
        devices.seen = seen;
        devices.system_mounts.available = available;
    }
    app.sidebar.listed.refresh_pin_paths();
    app.sidebar.devices.generation = Some(generation);
    redress(app, tx);
}

/// Refreshes device rows when global device state or system-drive preferences changed while this
/// tab was parked.
pub(super) fn refresh_if_stale(app: &mut App, tx: Option<&mut Tx>) -> bool {
    let devices = &app.sidebar.devices;
    let followed = devices.system_mounts.follows(shell::preferences(app));
    if followed && devices.generation == Some(current_generation()) {
        return false;
    }
    refresh(app, tx);
    true
}

/// Draws the rows again, marks the active location's row, and keeps any open device menu in sync.
pub(super) fn redress(app: &mut App, mut tx: Option<&mut Tx>) {
    let labels = shell::preferences(app).device_labels.clone();
    let local_only = app.browser.is_chooser_mode();
    let plugins = &app.sidebar.plugins;
    app.sidebar
        .devices
        .dress(&labels, &mount_watch::latest(), |root| {
            plugins.claims_mount(root, local_only)
        });
    app.sidebar.follow(&app.browser);
    super::menu::devices_changed(app, tx.as_deref_mut());
    super::menu::custom_changed(app, tx);
}

struct Watch {
    monitor: gio::VolumeMonitor,
    handlers: Vec<glib::SignalHandlerId>,
}

impl Watch {
    fn new(later: &Later<App>) -> Self {
        let monitor = gio::VolumeMonitor::get();
        let later = later.downgrade();
        let queued = Rc::new(Cell::new(false));
        let heard: Rc<dyn Fn()> = Rc::new(move || {
            bump_generation();
            if queued.replace(true) {
                return;
            }
            let Some(later) = later.upgrade() else {
                return;
            };
            let queued = Rc::clone(&queued);
            later.then(move |app: &mut App, tx: &mut Tx| {
                queued.set(false);
                refresh(app, Some(tx));
                usage::recheck_all();
                true
            });
        });
        let on = |heard: &Rc<dyn Fn()>| {
            let heard = Rc::clone(heard);
            move || heard()
        };
        let handlers = vec![
            monitor.connect_mount_added({
                let heard = on(&heard);
                move |_, _| heard()
            }),
            monitor.connect_mount_removed({
                let heard = on(&heard);
                move |_, _| heard()
            }),
            monitor.connect_mount_changed({
                let heard = on(&heard);
                move |_, _| heard()
            }),
            monitor.connect_volume_added({
                let heard = on(&heard);
                move |_, _| heard()
            }),
            monitor.connect_volume_removed({
                let heard = on(&heard);
                move |_, _| heard()
            }),
            monitor.connect_volume_changed({
                let heard = on(&heard);
                move |_, _| heard()
            }),
            monitor.connect_drive_connected({
                let heard = on(&heard);
                move |_, _| heard()
            }),
            monitor.connect_drive_disconnected({
                let heard = on(&heard);
                move |_, _| heard()
            }),
            monitor.connect_drive_changed({
                let heard = on(&heard);
                move |_, _| heard()
            }),
        ];
        Self { monitor, handlers }
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        for handler in self.handlers.drain(..) {
            self.monitor.disconnect(handler);
        }
    }
}

pub(super) fn mount(app: &mut App, id: &str) {
    let Some(source) = app.sidebar.devices.find(id).map(|seen| seen.source.clone()) else {
        return;
    };
    match source {
        Source::Volume(volume) => unlock::mount_volume(app, id.to_owned(), volume),
        Source::PasswordDrive(drive) => unlock::start_password_drive(app, id.to_owned(), drive),
        Source::Mount(_) | Source::SystemMount { .. } | Source::NativeNetwork => {}
        #[cfg(test)]
        Source::Synthetic => {}
        #[cfg(test)]
        Source::SyntheticObserved { tag, events } => events.borrow_mut().push((tag, "mount")),
    }
}

/// Unlocks an encrypted volume or password-start drive (from its lock button or context menu).
pub(super) fn unlock(app: &mut App, id: &str) {
    mount(app, id);
}

/// Locks an unlocked encrypted volume or mount (from its lock button or context menu).
pub(super) fn lock(app: &mut App, id: &str) {
    let Some((source, label_id)) = app
        .sidebar
        .devices
        .find(id)
        .map(|seen| (seen.source.clone(), seen.label_id.clone()))
    else {
        return;
    };
    match source {
        Source::Volume(volume) => {
            lock::lock_encrypted_volume(app, id.to_owned(), &volume, label_id.as_deref());
        }
        Source::Mount(mount) => {
            lock::lock_encrypted_mount(app, id.to_owned(), &mount, label_id.as_deref());
        }
        Source::PasswordDrive(_) | Source::SystemMount { .. } | Source::NativeNetwork => {}
        #[cfg(test)]
        Source::Synthetic => {}
        #[cfg(test)]
        Source::SyntheticObserved { tag, events } => events.borrow_mut().push((tag, "lock")),
    }
}

/// Eject, Unmount or Safely Remove on a device's row or context menu.
pub(super) fn release(app: &mut App, id: &str, tx: &mut Tx) {
    let Some(seen) = app.sidebar.devices.find(id).cloned() else {
        return;
    };
    if seen.release.is_none() {
        return;
    }
    match seen.source.clone() {
        Source::PasswordDrive(drive) => lock::eject_password_drive(app, drive, tx),
        Source::Volume(volume) => release_volume(app, volume, &seen, tx),
        Source::Mount(mount) => release_mount(app, mount, &seen, tx),
        Source::SystemMount { .. } | Source::NativeNetwork => {}
        #[cfg(test)]
        Source::Synthetic => {}
        #[cfg(test)]
        Source::SyntheticObserved { tag, events } => events.borrow_mut().push((tag, "release")),
    }
}

fn release_volume(app: &mut App, volume: gio::Volume, seen: &Seen, tx: &mut Tx) {
    let Some(action) = seen.release else {
        return;
    };
    let mount = volume.get_mount();
    if matches!(
        action,
        MediaRelease::EjectMount | MediaRelease::UnmountMount
    ) && mount.is_none()
    {
        return;
    }
    let labels = shell::preferences(app).device_labels.clone();
    let target = ReleaseTarget {
        key: key_for_volume(&volume, seen.label_id.as_deref(), &labels),
        kind: release_kind(action),
        unplug: release_unplug(action, mount.as_ref(), Some(&volume)),
        sync_root: mount.as_ref().and_then(|m| m.root().path()),
        away_root: seen.root.clone(),
    };
    release::begin_release(app, target, Some(tx), move |operation| async move {
        release_volume_media(action, volume, mount, operation).await
    });
}

fn release_mount(app: &mut App, mount: gio::Mount, seen: &Seen, tx: &mut Tx) {
    let Some(action) = seen.release else {
        return;
    };
    let labels = shell::preferences(app).device_labels.clone();
    let target = ReleaseTarget {
        key: key_for_mount(&mount, seen.label_id.as_deref(), &labels),
        kind: release_kind(action),
        unplug: release_unplug(action, Some(&mount), None),
        sync_root: mount.root().path(),
        away_root: seen.root.clone(),
    };
    release::begin_release(app, target, Some(tx), move |operation| async move {
        release_mount_media(action, mount, operation).await
    });
}

async fn release_volume_media(
    action: MediaRelease,
    volume: gio::Volume,
    mount: Option<gio::Mount>,
    operation: gio::MountOperation,
) -> Result<(), glib::Error> {
    match (action, mount) {
        (MediaRelease::EjectVolume, _) => {
            volume
                .eject_with_operation_future(gio::MountUnmountFlags::NONE, Some(&operation))
                .await
        }
        (MediaRelease::PowerOffDrive, _) => power_off_drive(volume.drive(), operation).await,
        (_, None) => Err(glib::Error::new(
            gio::IOErrorEnum::Failed,
            &tr("The volume is not mounted."),
        )),
        (_, Some(mount)) => release_mount_media(action, mount, operation).await,
    }
}

async fn release_mount_media(
    action: MediaRelease,
    mount: gio::Mount,
    operation: gio::MountOperation,
) -> Result<(), glib::Error> {
    match action {
        MediaRelease::EjectVolume | MediaRelease::EjectMount => {
            mount
                .eject_with_operation_future(gio::MountUnmountFlags::NONE, Some(&operation))
                .await
        }
        MediaRelease::PowerOffDrive => power_off_drive(mount.drive(), operation).await,
        MediaRelease::UnmountMount => {
            mount
                .unmount_with_operation_future(gio::MountUnmountFlags::NONE, Some(&operation))
                .await
        }
    }
}

async fn power_off_drive(
    drive: Option<gio::Drive>,
    operation: gio::MountOperation,
) -> Result<(), glib::Error> {
    let Some(drive) = drive else {
        return Err(glib::Error::new(
            gio::IOErrorEnum::Failed,
            &tr("The drive is no longer connected."),
        ));
    };
    drive
        .stop_future(gio::MountUnmountFlags::NONE, Some(&operation))
        .await
}

/// Opens Drive Properties for a non-network device row.
pub(super) fn open_properties(app: &mut App, id: &str, tx: &mut Tx) {
    let Some(seen) = app.sidebar.devices.find(id).cloned() else {
        return;
    };
    if !seen.has_properties {
        return;
    }
    let Some(target) = drive_target_for(&seen) else {
        return;
    };
    let release_action = seen.release.map(|action| {
        let id = id.to_owned();
        let label = match action {
            MediaRelease::EjectVolume | MediaRelease::EjectMount => "Eject",
            MediaRelease::PowerOffDrive => "Safely Remove",
            MediaRelease::UnmountMount => "Unmount",
        };
        crate::drive_dialogs::PropertiesRelease {
            label,
            run: Rc::new(move |app, tx| release(app, &id, tx)),
        }
    });
    crate::drive_dialogs::open_properties(app, target, release_action, tx);
}

/// Opens the Set label… dialog for a device row with a label identity.
pub(super) fn open_set_label(app: &mut App, id: &str, tx: &mut Tx) {
    let Some(seen) = app.sidebar.devices.find(id).cloned() else {
        return;
    };
    if !seen.has_properties || seen.label_id.is_none() {
        return;
    }
    let Some(target) = drive_target_for(&seen) else {
        return;
    };
    crate::drive_dialogs::open_set_label(app, target, tx);
}

/// Opens Format Drive for an eligible removable volume row.
pub(super) fn open_format(app: &mut App, id: &str, tx: &mut Tx) {
    let Some(seen) = app.sidebar.devices.find(id).cloned() else {
        return;
    };
    if !seen.can_format {
        return;
    }
    let Some(target) = drive_target_for(&seen) else {
        return;
    };
    crate::drive_dialogs::open_format(app, target, tx);
}

fn drive_target_for(seen: &Seen) -> Option<crate::drive_dialogs::DriveTarget> {
    use crate::drive_dialogs::DriveTarget;
    match &seen.source {
        Source::Volume(volume) => Some(DriveTarget::from_volume(volume, seen.label_id.clone())),
        Source::Mount(mount) => Some(DriveTarget::from_mount(mount, seen.label_id.clone())),
        Source::SystemMount { source, .. } => Some(DriveTarget {
            name: seen.name.clone(),
            label_id: seen.label_id.clone(),
            block_device: Some(source.clone()),
            mount_root: seen
                .root
                .as_ref()
                .map(strata_fs::adapters::gio_file_for_location),
            eligible_format: false,
            volume: None,
        }),
        Source::PasswordDrive(_) | Source::NativeNetwork => None,
        #[cfg(test)]
        Source::Synthetic | Source::SyntheticObserved { .. } => {
            let mount_root = seen
                .root
                .as_ref()
                .map(strata_fs::adapters::gio_file_for_location);
            Some(DriveTarget {
                name: seen.name.clone(),
                label_id: seen.label_id.clone(),
                block_device: seen
                    .ids
                    .unix_device
                    .as_deref()
                    .map(std::path::PathBuf::from),
                mount_root,
                eligible_format: seen.can_format,
                volume: None,
            })
        }
    }
}

/// Disconnects a network share from its context menu (`device_release::disconnect_share`).
pub(super) fn disconnect(app: &mut App, id: &str, tx: &mut Tx) {
    let Some(seen) = app.sidebar.devices.find(id).cloned() else {
        return;
    };
    if !seen.network || !seen.can_disconnect {
        return;
    }
    match seen.source {
        Source::Mount(mount) => {
            let Some(root) = seen.root else {
                return;
            };
            if !mount.can_unmount() {
                return;
            }
            release::disconnect_share(
                app,
                release::ShareDisconnect {
                    id: id.to_owned(),
                    mount,
                    root,
                },
                tx,
            );
        }
        Source::Volume(_)
        | Source::PasswordDrive(_)
        | Source::SystemMount { .. }
        | Source::NativeNetwork => {}
        #[cfg(test)]
        Source::Synthetic => {}
        #[cfg(test)]
        Source::SyntheticObserved { tag, events } => {
            events.borrow_mut().push((tag, "disconnect"));
        }
    }
}

/// Whether a browser at `active` is on the device mounted at `root`.
pub(super) fn leaves(active: &Location, root: &Location) -> bool {
    active == root || active.is_within(root)
}

#[cfg(test)]
struct TestListingGuard;

#[cfg(test)]
impl Drop for TestListingGuard {
    fn drop(&mut self) {
        TEST_LISTING.with(|slot| *slot.borrow_mut() = None);
    }
}

#[cfg(test)]
fn install_test_listing(read: impl Fn(bool) -> Vec<Vec<Seen>> + 'static) -> TestListingGuard {
    TEST_LISTING.with(|slot| {
        *slot.borrow_mut() = Some(Rc::new(move |local, _, _| (read(local), Vec::new())));
    });
    TestListingGuard
}

#[cfg(test)]
fn install_test_listing_with_system(
    read: impl Fn(bool, bool, &[String]) -> (Vec<Vec<Seen>>, Vec<SystemMountEntry>) + 'static,
) -> TestListingGuard {
    TEST_LISTING.with(|slot| *slot.borrow_mut() = Some(Rc::new(read)));
    TestListingGuard
}

#[cfg(test)]
fn seed_for_test(app: &mut App, groups: Vec<Vec<Seen>>) {
    app.sidebar.devices.seen = groups;
    redress(app, None);
}

#[cfg(test)]
fn seed_for_test_tx(app: &mut App, groups: Vec<Vec<Seen>>, tx: &mut Tx) {
    app.sidebar.devices.seen = groups;
    refresh(app, Some(tx));
}

#[cfg(test)]
pub(super) fn seed_menu_devices_for_test(app: &mut App, items: Vec<(&str, DeviceMenuInfo)>) {
    let seen: Vec<Seen> = items
        .into_iter()
        .map(|(name, info)| Seen {
            description: info
                .root
                .as_ref()
                .map(Location::display_path)
                .unwrap_or_else(|| format!("/dev/{}", info.id)),
            ids: release::DeviceIds {
                unix_device: Some(format!("/dev/{}", info.id)),
                uuid: None,
                mount_root: info
                    .root
                    .as_ref()
                    .and_then(Location::native_path)
                    .map(ToOwned::to_owned),
            },
            label_id: info.can_label.then(|| format!("volume:{}", info.id)),
            id: info.id,
            name: name.to_owned(),
            root: info.root,
            release: info.release,
            lock: info.lock,
            can_mount: info.can_mount,
            can_format: info.can_format,
            has_properties: info.has_properties,
            network: info.network,
            can_disconnect: info.can_disconnect,
            system_mount: false,
            source: Source::Synthetic,
        })
        .collect();
    seed_for_test(app, vec![seen]);
}

/// Lists mounted network shares, and notes the ones asked to disconnect in `events`.
#[cfg(test)]
pub(super) fn seed_shares_for_test(
    app: &mut App,
    roots: &[&str],
    events: &Rc<std::cell::RefCell<Vec<(String, &'static str)>>>,
) {
    let items = roots.iter().map(|root| {
        let info = DeviceMenuInfo {
            id: (*root).to_owned(),
            root: Some(Location::uri(*root)),
            lock: None,
            release: None,
            can_mount: false,
            can_format: false,
            can_label: false,
            can_hide: false,
            has_properties: false,
            network: true,
            can_disconnect: true,
            pending: false,
        };
        (*root, info)
    });
    seed_menu_devices_for_test(app, items.collect());
    for seen in app.sidebar.devices.seen.iter_mut().flatten() {
        seen.source = Source::SyntheticObserved {
            tag: seen.id.clone(),
            events: Rc::clone(events),
        };
    }
}
