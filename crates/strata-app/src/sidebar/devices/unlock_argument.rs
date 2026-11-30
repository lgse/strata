// SPDX-License-Identifier: MIT

//! `strata --unlock-volume DEVICE`: unlocks the encrypted volume a udiskie hook names.

use std::{
    cell::Cell,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use gio::prelude::*;
use strata_core::i18n::tr;
use strata_fs::app::BrowserEvent;

use super::{
    crypto::{
        crypto_password_uuid_for_volume, gio_volume_is_encrypted, normalize_luks_uuid,
        orphaned_password_drives,
    },
    listing::{drive_identity, row_id_for_volume, unix_device},
    unlock,
};
use crate::{
    App,
    error_dialog::{self, Error},
    shell,
    slots::WeakLater,
};

/// How long a device the hook announced may take to reach the volume monitor.
const APPEARANCE_WAIT: Duration = Duration::from_secs(8);
const APPEARANCE_POLL: Duration = Duration::from_millis(200);

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct UnlockTarget {
    unix_device: Option<PathBuf>,
    uuid: Option<String>,
}

impl UnlockTarget {
    /// A device path or a LUKS UUID.
    pub(crate) fn parse(operand: &str) -> Option<Self> {
        if operand.starts_with('/') {
            return Some(Self {
                unix_device: Some(PathBuf::from(operand)),
                uuid: None,
            });
        }
        normalize_luks_uuid(operand).map(|uuid| Self {
            unix_device: None,
            uuid: Some(uuid),
        })
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct VolumeIdentity {
    pub(super) unix_device: Option<String>,
    pub(super) uuid: Option<String>,
    pub(super) crypto_uuid: Option<String>,
    pub(super) encrypted: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct DriveIdentity {
    pub(super) unix_device: Option<String>,
    pub(super) uuid: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Resolution {
    EncryptedVolume(usize),
    PasswordDrive(usize),
    NotEncrypted,
    Unmatched,
}

fn same_device(target: &UnlockTarget, device: Option<&str>) -> bool {
    target
        .unix_device
        .as_deref()
        .zip(device)
        .is_some_and(|(wanted, device)| Path::new(device) == wanted)
}

fn same_uuid(target: &UnlockTarget, candidate: Option<&str>) -> bool {
    target
        .uuid
        .as_deref()
        .zip(candidate.and_then(normalize_luks_uuid))
        .is_some_and(|(wanted, candidate)| wanted == candidate)
}

/// A device path wins over a UUID, and a volume over a password drive.
pub(super) fn classify(
    target: &UnlockTarget,
    volumes: &[VolumeIdentity],
    drives: &[DriveIdentity],
) -> Resolution {
    let by_device = volumes
        .iter()
        .position(|volume| same_device(target, volume.unix_device.as_deref()));
    let by_uuid = || {
        volumes.iter().position(|volume| {
            same_uuid(target, volume.uuid.as_deref())
                || same_uuid(target, volume.crypto_uuid.as_deref())
        })
    };
    if let Some(index) = by_device.or_else(by_uuid) {
        return if volumes[index].encrypted {
            Resolution::EncryptedVolume(index)
        } else {
            Resolution::NotEncrypted
        };
    }
    drives
        .iter()
        .position(|drive| {
            same_device(target, drive.unix_device.as_deref())
                || same_uuid(target, drive.uuid.as_deref())
        })
        .map_or(Resolution::Unmatched, Resolution::PasswordDrive)
}

enum Found {
    Volume(gio::Volume),
    PasswordDrive(gio::Drive),
    NotEncrypted,
    #[cfg(test)]
    TestAction(Box<dyn FnOnce(&mut App)>),
}

#[cfg(test)]
type LookupFn = Box<dyn FnMut(&UnlockTarget) -> Option<Found>>;

#[cfg(test)]
thread_local! {
    static TEST_LOOKUP: std::cell::RefCell<Option<LookupFn>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
struct TestLookupGuard;

#[cfg(test)]
impl Drop for TestLookupGuard {
    fn drop(&mut self) {
        TEST_LOOKUP.with(|slot| {
            let _ = slot.borrow_mut().take();
        });
    }
}

#[cfg(test)]
fn override_lookup(
    lookup: impl FnMut(&UnlockTarget) -> Option<Found> + 'static,
) -> TestLookupGuard {
    TEST_LOOKUP.with(|slot| {
        *slot.borrow_mut() = Some(Box::new(lookup));
    });
    TestLookupGuard
}

fn find(target: &UnlockTarget) -> Option<Found> {
    #[cfg(test)]
    {
        let overridden =
            TEST_LOOKUP.with(|slot| slot.borrow_mut().as_mut().map(|lookup| lookup(target)));
        if let Some(found) = overridden {
            return found;
        }
    }
    let monitor = gio::VolumeMonitor::get();
    let volumes = monitor.volumes();
    let drives = orphaned_password_drives(&volumes, &monitor.connected_drives());
    let volume_identities: Vec<VolumeIdentity> = volumes
        .iter()
        .map(|volume| VolumeIdentity {
            unix_device: unix_device(volume).map(String::from),
            uuid: volume.uuid().map(String::from),
            crypto_uuid: crypto_password_uuid_for_volume(volume),
            encrypted: gio_volume_is_encrypted(volume),
        })
        .collect();
    let drive_identities: Vec<DriveIdentity> = drives
        .iter()
        .map(|drive| DriveIdentity {
            unix_device: drive
                .identifier(gio::VOLUME_IDENTIFIER_KIND_UNIX_DEVICE.as_str())
                .map(String::from),
            uuid: drive
                .identifier(gio::VOLUME_IDENTIFIER_KIND_UUID.as_str())
                .map(String::from),
        })
        .collect();
    match classify(target, &volume_identities, &drive_identities) {
        Resolution::EncryptedVolume(index) => Some(Found::Volume(volumes[index].clone())),
        Resolution::PasswordDrive(index) => Some(Found::PasswordDrive(drives[index].clone())),
        Resolution::NotEncrypted => Some(Found::NotEncrypted),
        Resolution::Unmatched => None,
    }
}

fn tell(app: &mut App, message: String) {
    error_dialog::show(app, Error::new(tr("Unlock"), message));
}

fn apply(app: &mut App, found: Option<Found>) {
    match found {
        Some(Found::Volume(volume)) => {
            let id = row_id_for_volume(&volume);
            unlock::mount_volume(app, id, volume);
        }
        Some(Found::PasswordDrive(drive)) => {
            let id = drive_identity(&drive).unwrap_or_else(|| format!("drive:{}", drive.name()));
            unlock::start_password_drive(app, id, drive);
        }
        Some(Found::NotEncrypted) => tell(app, tr("This is not an encrypted volume")),
        #[cfg(test)]
        Some(Found::TestAction(action)) => action(app),
        None => tell(app, tr("The encrypted volume was not found")),
    }
}

fn schedule_if_live(later: WeakLater<App>, start: impl FnOnce(WeakLater<App>) + 'static) {
    glib::idle_add_local_once(move || {
        if later.is_live() {
            start(later);
        }
    });
}

/// Defers `start` until the window's initial folder emits its first `BrowserEvent::Reset`
/// so unlock dialogs never race ahead of initial startup.
fn after_first_folder(app: &App, start: impl FnOnce(WeakLater<App>) + 'static) {
    let later = shell::window_later(app).downgrade();
    if app.browser.active_location().is_some() {
        schedule_if_live(later, start);
        return;
    }
    let start = Cell::new(Some(start));
    app.browser.observe(move |event| {
        if !matches!(event, BrowserEvent::Reset) {
            return;
        }
        let Some(start) = start.take() else {
            return;
        };
        schedule_if_live(later.clone(), start);
    });
}

fn spawn_lookup(later: WeakLater<App>, target: UnlockTarget) {
    glib::MainContext::default().spawn_local(async move {
        let started = Instant::now();
        let found = loop {
            if !later.is_live() {
                return;
            }
            let found = find(&target);
            if found.is_some() || started.elapsed() >= APPEARANCE_WAIT {
                break found;
            }
            glib::timeout_future(APPEARANCE_POLL).await;
        };
        if found.is_none() {
            tracing::warn!(
                ?target,
                "encrypted volume was not found within the appearance wait"
            );
        }
        if let Some(later) = later.upgrade() {
            later.then(move |app, _| {
                apply(app, found);
                true
            });
        }
    });
}

/// Unlocks `target` in this window once the initial folder opens and the volume monitor shows it.
pub(crate) fn begin(app: &mut App, target: UnlockTarget) {
    after_first_folder(app, move |later| spawn_lookup(later, target));
}

#[cfg(test)]
mod tests;
