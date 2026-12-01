// SPDX-License-Identifier: MIT

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    path::PathBuf,
    rc::Rc,
};

use gio::prelude::*;
use rune::{Key, Mods};
use serde_json::Value;
use strata_components::sidebar::{ItemId, LockState};
use strata_core::model::Location;

use super::{
    DeviceMenuInfo, Devices, MediaRelease,
    crypto::{
        BlockCryptoHint, BlockCryptoRef, clear_crypto_hints_for_test, crypto_hint_known_for_test,
        crypto_password_uuid, encrypted_device_is_locked, is_encrypted_device,
        luks_uuid_from_dm_uuid, luks_uuid_from_unix_device, normalize_luks_uuid,
        password_drive_is_orphaned, record_crypto_hint_for_test,
    },
    disconnect, display_name, install_test_listing, leaves,
    listing::{
        Seen, Source, VolumeRowKey, deduplicate_mount_roots, device_identity, disambiguate_ids,
        finalize_rows, is_network_share, is_system_loop, label_identity,
        mount_release_capabilities, volume_row_id,
    },
    lock::{
        ForgetCachedPasswordError, LockDeviceError, LockGuard, forget_failure_from_delete_prompt,
        forget_failure_from_search, lock_encrypted_device, luks_password_lookups,
    },
    order::{DeviceHome, DevicePlacement, DriveRank, group_by_drive},
    probes::{clear_held_for_test, held_known_for_test, record_held_for_test},
    release::{
        DeviceIds, ReleaseKey, ReleaseKind, ReleaseTarget, begin_release_with, body_for_progress,
        clear_pending_for_test, collect_all_browsers, decide_gio, device_matches,
        leave_device_across_all, push_pending_for_test, refresh_all_sidebars,
        release_error_is_quiet,
    },
    release_action, seed_for_test, seed_for_test_tx,
    unlock::{
        DeviceKeys, ForeignVolumeWaitFollowUp, ForeignVolumeWaitOutcome, UnlockSlotGuard,
        UnlockViewFollowUp, VolumeSuccessorKind, device_volume_mount_is_ready,
        foreign_volume_wait_follow_up, run_foreign_mount_wait, unlock_view_follow_up,
        volume_error_is_authentication_failure, volume_error_is_in_flight_mount,
    },
};
use crate::{
    App, drive_dialogs, shell,
    sidebar::{
        keys::DEVICES_HEADING,
        menu::{
            DISCONNECT, EJECT, FORMAT, LOCK, MOUNT, MenuRow, OPEN_IN_TAB, PROPERTIES, SET_LABEL,
            UNLOCK, UNMOUNT, device_rows,
        },
    },
    slots::Inbox,
    test_support::{
        PATIENCE, fixture, hosted,
        view::{all, idle, press, text},
    },
};

const MODULE: &str = "sidebar::devices::tests";

fn keyed<'a>(tree: &'a Value, key: &str) -> Option<&'a Value> {
    all(tree, &|node| node["key"] == key).into_iter().next()
}

fn synthetic_device(
    id: &str,
    name: &str,
    root: Option<Location>,
    lock: Option<LockState>,
    release: Option<MediaRelease>,
    can_mount: bool,
    network: bool,
) -> Seen {
    Seen {
        id: id.to_owned(),
        name: name.to_owned(),
        label_id: None,
        description: root
            .as_ref()
            .map(Location::display_path)
            .unwrap_or_else(|| format!("/dev/{id}")),
        ids: DeviceIds {
            unix_device: Some(format!("/dev/{id}")),
            uuid: None,
            mount_root: root
                .as_ref()
                .and_then(Location::native_path)
                .map(ToOwned::to_owned),
        },
        root,
        release,
        lock,
        can_mount,
        can_format: false,
        has_properties: !network,
        network,
        can_disconnect: network,
        source: Source::Synthetic,
    }
}

#[test]
fn release_prefers_eject_then_unmount_and_offers_nothing_for_fixed_storage() {
    let cases = [
        ((true, false, true), Some(MediaRelease::EjectVolume)),
        ((true, true, true), Some(MediaRelease::EjectVolume)),
        ((false, true, true), Some(MediaRelease::EjectMount)),
        ((false, false, true), Some(MediaRelease::UnmountMount)),
        ((false, false, false), None),
    ];
    for ((volume, mount_eject, mount_unmount), expected) in cases {
        assert_eq!(
            release_action(volume, mount_eject, mount_unmount),
            expected,
            "volume ejects {volume}, mount ejects {mount_eject}, mount unmounts {mount_unmount}",
        );
    }
}

#[test]
fn the_browser_leaves_the_device_root_and_folders_under_it_only() {
    let root = Location::local("/run/media/me/stick");
    let cases = [
        ("/run/media/me/stick", true),
        ("/run/media/me/stick/photos/2024", true),
        ("/run/media/me/stick2", false),
        ("/run/media/me", false),
        ("/home/me", false),
    ];
    for (active, expected) in cases {
        assert_eq!(
            leaves(&Location::local(active), &root),
            expected,
            "{active}"
        );
    }
}

#[test]
fn a_device_shows_a_label_the_settings_may_hold_else_its_system_name() {
    let labels = HashMap::from([
        ("volume:1234".to_owned(), "Photos".to_owned()),
        ("volume:blank".to_owned(), "  ".to_owned()),
        ("volume:control".to_owned(), "Bad\u{7}".to_owned()),
    ]);
    let cases = [
        (Some("volume:1234"), "Photos"),
        (Some("volume:blank"), "SanDisk"),
        (Some("volume:control"), "SanDisk"),
        (Some("volume:other"), "SanDisk"),
        (None, "SanDisk"),
    ];
    for (id, expected) in cases {
        assert_eq!(display_name(id, "SanDisk", &labels), expected, "{id:?}");
    }
}

#[test]
fn identities_take_the_first_value_given() {
    assert_eq!(
        device_identity(Some(" "), Some("1234-ABCD"), Some("drive")).as_deref(),
        Some("1234-ABCD"),
    );
    assert_eq!(device_identity(None, None, None), None);
    assert_eq!(
        label_identity(Some("1234"), Some("file:///media/x")).as_deref(),
        Some("volume:1234"),
    );
    assert_eq!(
        label_identity(Some(""), Some("file:///media/x")).as_deref(),
        Some("root:file:///media/x"),
    );
}

#[test]
fn only_loops_the_user_did_not_attach_are_system_loops() {
    assert!(is_system_loop(Some("loop"), false));
    assert!(!is_system_loop(Some("loop"), true));
    assert!(!is_system_loop(Some("device"), false));
    assert!(!is_system_loop(None, false));
}

#[test]
fn network_backends_are_shares_and_local_mounts_are_not() {
    for (location, expected) in [
        (Location::uri("smb://nas/share"), true),
        (Location::uri("SFTP://host/home"), true),
        (Location::uri("mtp://phone/"), false),
        (Location::local("/media/stick"), false),
    ] {
        assert_eq!(is_network_share(&location), expected, "{location:?}");
    }
}

#[test]
fn encrypted_volume_detection_and_lock_state_follow_emblems_and_dm_crypt() {
    let empty = BlockCryptoRef::default();
    assert!(is_encrypted_device(
        &["drive-harddisk", "changes-prevent-symbolic"],
        None,
        empty
    ));
    assert!(is_encrypted_device(
        &["drive-harddisk", "changes-allow"],
        None,
        empty
    ));
    assert!(is_encrypted_device(
        &["drive-harddisk-encrypted"],
        None,
        empty
    ));
    assert!(is_encrypted_device(
        &[],
        Some(gio::DriveStartStopType::Password),
        empty
    ));
    assert!(is_encrypted_device(
        &[],
        None,
        BlockCryptoRef {
            dm_uuid: Some("CRYPT-LUKS2-0123456789abcdef0123456789abcdef-vault"),
            ..empty
        }
    ));
    assert!(is_encrypted_device(
        &[],
        None,
        BlockCryptoRef {
            id_fs_usage: Some("crypto"),
            ..empty
        }
    ));
    assert!(!is_encrypted_device(&["drive-harddisk"], None, empty));

    // Padlock emblems win over mount/cleartext state.
    assert!(encrypted_device_is_locked(
        &["changes-prevent-symbolic"],
        true,
        true
    ));
    assert!(!encrypted_device_is_locked(
        &["changes-allow-symbolic"],
        false,
        false
    ));
    // Without emblems, an open cleartext mapping counts as unlocked even if unmounted.
    assert!(!encrypted_device_is_locked(
        &["drive-harddisk"],
        false,
        true
    ));
    assert!(!encrypted_device_is_locked(
        &["drive-harddisk"],
        true,
        false
    ));
    assert!(encrypted_device_is_locked(
        &["drive-harddisk"],
        false,
        false
    ));
}

#[test]
fn crypto_password_uuid_extracts_luks_uuid_and_ignores_filesystem_uuid_when_unlocked() {
    let luks = "01234567-89ab-cdef-0123-456789abcdef";
    let fs_uuid = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee";

    assert_eq!(
        luks_uuid_from_dm_uuid("CRYPT-LUKS2-0123456789abcdef0123456789abcdef-luks").as_deref(),
        Some(luks)
    );
    assert_eq!(
        luks_uuid_from_unix_device("/dev/mapper/luks-01234567-89ab-cdef-0123-456789abcdef")
            .as_deref(),
        Some(luks)
    );
    assert_eq!(
        normalize_luks_uuid("0123456789ABCDEF0123456789abcdef").as_deref(),
        Some(luks)
    );
    assert_eq!(normalize_luks_uuid("not-a-uuid"), None);

    // Unlocked: volume_uuid is the cleartext filesystem UUID and must NOT be returned.
    assert_eq!(
        crypto_password_uuid(Some(fs_uuid), None, BlockCryptoRef::default(), false),
        None
    );
    // Locked: volume_uuid IS the LUKS container UUID.
    assert_eq!(
        crypto_password_uuid(Some(luks), None, BlockCryptoRef::default(), true).as_deref(),
        Some(luks)
    );
    // Unlocked with dm-crypt hint: returns the LUKS container UUID.
    assert_eq!(
        crypto_password_uuid(
            Some(fs_uuid),
            None,
            BlockCryptoRef {
                dm_uuid: Some("CRYPT-LUKS1-0123456789abcdef0123456789abcdef-luks"),
                ..BlockCryptoRef::default()
            },
            false
        )
        .as_deref(),
        Some(luks)
    );
}

#[test]
fn password_drives_are_listed_only_when_orphaned() {
    let identities = vec!["/dev/sdb".to_owned()];
    assert!(password_drive_is_orphaned(
        gio::DriveStartStopType::Password,
        Some("/dev/sdc"),
        &identities,
        false
    ));
    assert!(!password_drive_is_orphaned(
        gio::DriveStartStopType::Password,
        Some("/dev/sdb"),
        &identities,
        false
    ));
    assert!(!password_drive_is_orphaned(
        gio::DriveStartStopType::Password,
        Some("/dev/sdc"),
        &identities,
        true
    ));
    assert!(!password_drive_is_orphaned(
        gio::DriveStartStopType::Shutdown,
        Some("/dev/sdc"),
        &identities,
        false
    ));
}

#[test]
fn secret_service_lookups_and_delete_errors_cover_all_gvfs_attributes() {
    let lookups = luks_password_lookups("01234567-89ab-cdef-0123-456789abcdef");
    assert_eq!(lookups.len(), 4);
    assert!(lookups.contains(&(
        "gvfs-luks-uuid",
        "01234567-89ab-cdef-0123-456789abcdef".into()
    )));
    assert!(lookups.contains(&("gvfs-luks-uuid", "0123456789abcdef0123456789abcdef".into())));
    assert!(lookups.contains(&(
        "gvfs.crypto.luks.uuid",
        "01234567-89ab-cdef-0123-456789abcdef".into()
    )));
    assert_eq!(forget_failure_from_delete_prompt("/"), Ok(()));
    assert_eq!(
        forget_failure_from_delete_prompt("/org/freedesktop/secrets/prompt/p1"),
        Err(ForgetCachedPasswordError::NeedsConfirmation)
    );
    assert_eq!(forget_failure_from_search(0), Ok(()));
    assert_eq!(
        forget_failure_from_search(2),
        Err(ForgetCachedPasswordError::ItemLocked)
    );
}

#[test]
fn udisks2_lock_follows_crypto_backing_device_and_locks_open_cleartext() {
    let mut locked_object: Option<String> = None;
    let result = lock_encrypted_device(
        Some("/dev/dm-2"),
        None,
        |path, interface, method, params| match (path, interface, method) {
            (
                "/org/freedesktop/UDisks2/Manager",
                "org.freedesktop.UDisks2.Manager",
                "ResolveDevice",
            ) => Ok((vec![
                glib::variant::ObjectPath::try_from("/org/freedesktop/UDisks2/block_devices/dm_2")
                    .expect("path"),
            ],)
                .to_variant()),
            (
                "/org/freedesktop/UDisks2/block_devices/dm_2",
                "org.freedesktop.DBus.Properties",
                "Get",
            ) => {
                let (_, prop) = params.get::<(String, String)>().expect("prop");
                assert_eq!(prop, "CryptoBackingDevice");
                let backing = glib::variant::ObjectPath::try_from(
                    "/org/freedesktop/UDisks2/block_devices/sda3",
                )
                .expect("backing");
                Ok((backing.to_variant(),).to_variant())
            }
            (
                "/org/freedesktop/UDisks2/block_devices/sda3",
                "org.freedesktop.DBus.Properties",
                "Get",
            ) => {
                let cleartext = glib::variant::ObjectPath::try_from(
                    "/org/freedesktop/UDisks2/block_devices/dm_2",
                )
                .expect("cleartext");
                Ok((cleartext.to_variant(),).to_variant())
            }
            (
                "/org/freedesktop/UDisks2/block_devices/sda3",
                "org.freedesktop.UDisks2.Encrypted",
                "Lock",
            ) => {
                locked_object = Some(path.to_owned());
                Ok(().to_variant())
            }
            other => Err(LockDeviceError::CommandFailed(format!(
                "unexpected {other:?}"
            ))),
        },
    );
    assert_eq!(result, Ok(()));
    assert_eq!(
        locked_object.as_deref(),
        Some("/org/freedesktop/UDisks2/block_devices/sda3")
    );
}

#[test]
fn already_mounted_race_and_auth_or_in_flight_errors_are_classified_accurately() {
    let already = glib::Error::new(gio::IOErrorEnum::AlreadyMounted, "already mounted");
    assert!(device_volume_mount_is_ready(&Err(already), false));
    assert!(device_volume_mount_is_ready(
        &Err(glib::Error::new(gio::IOErrorEnum::Failed, "other")),
        true
    ));
    assert!(!device_volume_mount_is_ready(
        &Err(glib::Error::new(gio::IOErrorEnum::Failed, "other")),
        false
    ));

    let bad_pass = glib::Error::new(
        gio::IOErrorEnum::Failed,
        "No key available with this passphrase.",
    );
    assert!(volume_error_is_authentication_failure(&bad_pass));
    assert!(!volume_error_is_authentication_failure(&glib::Error::new(
        gio::IOErrorEnum::Failed,
        "I/O error"
    )));

    assert!(volume_error_is_in_flight_mount(&glib::Error::new(
        gio::IOErrorEnum::Pending,
        "pending"
    )));
    assert!(volume_error_is_in_flight_mount(&glib::Error::new(
        gio::IOErrorEnum::Failed,
        "Volume is already unlocking"
    )));

    assert_eq!(
        unlock_view_follow_up(
            Some(&Location::local("/media/vault/sub")),
            &Location::local("/media/vault"),
            true,
            true
        ),
        UnlockViewFollowUp::Reload
    );
    assert_eq!(
        unlock_view_follow_up(
            Some(&Location::local("/home/me")),
            &Location::local("/media/vault"),
            true,
            false
        ),
        UnlockViewFollowUp::Navigate
    );
    assert_eq!(
        unlock_view_follow_up(
            Some(&Location::local("/home/me")),
            &Location::local("/media/vault"),
            true,
            true
        ),
        UnlockViewFollowUp::None
    );

    assert_eq!(
        foreign_volume_wait_follow_up(
            ForeignVolumeWaitOutcome::Gone,
            false,
            VolumeSuccessorKind::Mounted
        ),
        ForeignVolumeWaitFollowUp::Navigate
    );
    assert_eq!(
        foreign_volume_wait_follow_up(
            ForeignVolumeWaitOutcome::StillLocked,
            true,
            VolumeSuccessorKind::Locked
        ),
        ForeignVolumeWaitFollowUp::Quiet
    );
}

#[test]
fn release_decisions_and_key_matching_cover_safe_to_remove_and_progress_errors() {
    let safe = decide_gio(ReleaseKind::Eject, None, Ok(()), true);
    assert!(safe.safe_to_remove);
    assert!(safe.dialog_title.is_none());

    // Lock never shows "Safe to remove".
    let locked = decide_gio(ReleaseKind::Lock, None, Ok(()), true);
    assert!(!locked.safe_to_remove);

    // Aborted / Cancelled stay quiet.
    let aborted = glib::Error::new(gio::IOErrorEnum::Failed, "Operation aborted by user");
    assert!(release_error_is_quiet(&aborted));
    let quiet = decide_gio(ReleaseKind::Unmount, None, Err(aborted), false);
    assert!(quiet.dialog_title.is_none());

    // Error appends unmount progress line when present.
    let busy = glib::Error::new(gio::IOErrorEnum::Busy, "Target is busy");
    let failed = decide_gio(
        ReleaseKind::Unmount,
        Some("1 process is using the drive"),
        Err(busy),
        false,
    );
    assert_eq!(
        failed.dialog_title.as_deref(),
        Some("Unable to unmount device")
    );
    assert!(
        failed
            .dialog_message
            .as_deref()
            .is_some_and(|m| m.contains("1 process is using the drive"))
    );
    assert!(body_for_progress(Some("Syncing")).contains("Syncing"));

    let key = ReleaseKey {
        unix_device: Some("/dev/sdb1".into()),
        uuid: Some("uuid-1".into()),
        mount_root: Some(PathBuf::from("/media/stick")),
        display_name: "Stick".into(),
    };
    assert!(device_matches(
        &key,
        &DeviceIds {
            unix_device: None,
            uuid: Some("uuid-1".into()),
            mount_root: None,
        }
    ));
    assert!(!device_matches(
        &key,
        &DeviceIds {
            unix_device: Some("/dev/sdc1".into()),
            uuid: None,
            mount_root: None,
        }
    ));
}

#[test]
fn device_context_menu_sections_match_every_device_state() {
    let mounted_root = Some(Location::local("/media/vault"));

    // 1. Locked encrypted removable volume (unmounted): Unlock, Eject, Format…, Set label…, Properties.
    let locked = device_rows(
        &DeviceMenuInfo {
            id: "luks".into(),
            root: None,
            lock: Some(LockState::Locked),
            release: Some(MediaRelease::EjectVolume),
            can_mount: true,
            can_format: true,
            can_label: true,
            has_properties: true,
            network: false,
            can_disconnect: false,
            pending: false,
        },
        false,
    );
    assert_eq!(
        locked,
        vec![vec![UNLOCK, EJECT, FORMAT, SET_LABEL, PROPERTIES]]
    );

    // 2. Unlocked encrypted mounted removable volume: Open in New Tab | Lock, Eject, Format…, Set label…, Properties.
    let unlocked_mounted = device_rows(
        &DeviceMenuInfo {
            id: "luks".into(),
            root: mounted_root.clone(),
            lock: Some(LockState::Unlocked),
            release: Some(MediaRelease::EjectVolume),
            can_mount: false,
            can_format: true,
            can_label: true,
            has_properties: true,
            network: false,
            can_disconnect: false,
            pending: false,
        },
        false,
    );
    assert_eq!(
        unlocked_mounted,
        vec![
            vec![OPEN_IN_TAB],
            vec![LOCK, EJECT, FORMAT, SET_LABEL, PROPERTIES]
        ]
    );

    // 3. Unlocked encrypted unmounted removable volume: Lock, Eject, Mount, Format…, Properties (no label id).
    let unlocked_unmounted = device_rows(
        &DeviceMenuInfo {
            id: "luks".into(),
            root: None,
            lock: Some(LockState::Unlocked),
            release: Some(MediaRelease::EjectVolume),
            can_mount: true,
            can_format: true,
            can_label: false,
            has_properties: true,
            network: false,
            can_disconnect: false,
            pending: false,
        },
        false,
    );
    assert_eq!(
        unlocked_unmounted,
        vec![vec![LOCK, EJECT, MOUNT, FORMAT, PROPERTIES]]
    );

    // 4. Unmounted removable partition: Mount, Format…, Set label…, Properties.
    let plain_unmounted = device_rows(
        &DeviceMenuInfo {
            id: "part".into(),
            root: None,
            lock: None,
            release: None,
            can_mount: true,
            can_format: true,
            can_label: true,
            has_properties: true,
            network: false,
            can_disconnect: false,
            pending: false,
        },
        false,
    );
    assert_eq!(
        plain_unmounted,
        vec![vec![MOUNT, FORMAT, SET_LABEL, PROPERTIES]]
    );

    // 5. Mounted non-removable internal volume: Open in New Tab | Unmount, Set label…, Properties (no Format…).
    let plain_mounted = device_rows(
        &DeviceMenuInfo {
            id: "part".into(),
            root: mounted_root.clone(),
            lock: None,
            release: Some(MediaRelease::UnmountMount),
            can_mount: false,
            can_format: false,
            can_label: true,
            has_properties: true,
            network: false,
            can_disconnect: false,
            pending: false,
        },
        false,
    );
    assert_eq!(
        plain_mounted,
        vec![vec![OPEN_IN_TAB], vec![UNMOUNT, SET_LABEL, PROPERTIES]]
    );

    // 6. Unmounted non-removable internal volume without label id: Properties only (no Format…, no Mount).
    let internal_unmounted = device_rows(
        &DeviceMenuInfo {
            id: "nvme".into(),
            root: None,
            lock: None,
            release: None,
            can_mount: false,
            can_format: false,
            can_label: false,
            has_properties: true,
            network: false,
            can_disconnect: false,
            pending: false,
        },
        false,
    );
    assert_eq!(internal_unmounted, vec![vec![PROPERTIES]]);

    // 7. Orphaned password-start drive (no volume): Unlock, Eject only (no Properties/Set label/Format).
    let password_drive = device_rows(
        &DeviceMenuInfo {
            id: "drive:hw".into(),
            root: None,
            lock: Some(LockState::Locked),
            release: Some(MediaRelease::EjectVolume),
            can_mount: false,
            can_format: false,
            can_label: false,
            has_properties: false,
            network: false,
            can_disconnect: false,
            pending: false,
        },
        false,
    );
    assert_eq!(password_drive, vec![vec![UNLOCK, EJECT]]);

    // 8. Unmountable network share: Open in New Tab | Properties | Disconnect (danger).
    let share = device_rows(
        &DeviceMenuInfo {
            id: "smb".into(),
            root: Some(Location::uri("smb://nas/public")),
            lock: None,
            release: None,
            can_mount: false,
            can_format: false,
            can_label: false,
            has_properties: false,
            network: true,
            can_disconnect: true,
            pending: false,
        },
        false,
    );
    assert_eq!(
        share,
        vec![vec![OPEN_IN_TAB], vec![PROPERTIES], vec![DISCONNECT]]
    );

    // 8b. Non-unmountable network share omits Disconnect without leaving an empty section.
    let fixed_share = device_rows(
        &DeviceMenuInfo {
            id: "dav-ro".into(),
            root: Some(Location::uri("davs://cloud.local/dav")),
            lock: None,
            release: None,
            can_mount: false,
            can_format: false,
            can_label: false,
            has_properties: false,
            network: true,
            can_disconnect: false,
            pending: false,
        },
        false,
    );
    assert_eq!(fixed_share, vec![vec![OPEN_IN_TAB], vec![PROPERTIES]]);

    // 9. Chooser mode omits Open in New Tab for both unmountable and fixed network shares.
    let chooser_share = device_rows(
        &DeviceMenuInfo {
            id: "smb".into(),
            root: Some(Location::uri("smb://nas/public")),
            lock: None,
            release: None,
            can_mount: false,
            can_format: false,
            can_label: false,
            has_properties: false,
            network: true,
            can_disconnect: true,
            pending: false,
        },
        true,
    );
    assert_eq!(chooser_share, vec![vec![PROPERTIES], vec![DISCONNECT]]);

    let chooser_fixed_share = device_rows(
        &DeviceMenuInfo {
            id: "dav-ro".into(),
            root: Some(Location::uri("davs://cloud.local/dav")),
            lock: None,
            release: None,
            can_mount: false,
            can_format: false,
            can_label: false,
            has_properties: false,
            network: true,
            can_disconnect: false,
            pending: false,
        },
        true,
    );
    assert_eq!(chooser_fixed_share, vec![vec![PROPERTIES]]);

    let unrooted_fixed_share = device_rows(
        &DeviceMenuInfo {
            id: "dav-unrooted".into(),
            root: None,
            lock: None,
            release: None,
            can_mount: false,
            can_format: false,
            can_label: false,
            has_properties: false,
            network: true,
            can_disconnect: false,
            pending: false,
        },
        false,
    );
    assert!(unrooted_fixed_share.is_empty());

    // 10. Pending release shows no menu.
    let pending: Vec<Vec<MenuRow>> = device_rows(
        &DeviceMenuInfo {
            id: "part".into(),
            root: mounted_root,
            lock: Some(LockState::Unlocked),
            release: Some(MediaRelease::EjectVolume),
            can_mount: false,
            can_format: true,
            can_label: true,
            has_properties: true,
            network: false,
            can_disconnect: false,
            pending: true,
        },
        false,
    );
    assert!(pending.is_empty());
}

#[test]
fn encrypted_rows_ghost_stand_in_and_device_context_menus_work_in_hosted_sidebar() {
    hosted(
        MODULE,
        "encrypted_rows_ghost_stand_in_and_device_context_menus_work_in_hosted_sidebar",
        |mut host| {
            let folder = fixture();
            let mounted = Location::local(folder.path());
            clear_pending_for_test();
            push_pending_for_test(
                ReleaseKey {
                    unix_device: Some("/dev/gone-stick".into()),
                    uuid: None,
                    mount_root: None,
                    display_name: "Ghost USB".into(),
                },
                ReleaseKind::Eject,
            );

            host.runtime().update(|app, _| {
                seed_for_test(
                    app,
                    vec![
                        vec![
                            synthetic_device(
                                "vault-locked",
                                "31 GB Encrypted",
                                None,
                                Some(LockState::Locked),
                                Some(MediaRelease::EjectVolume),
                                true,
                                false,
                            ),
                            synthetic_device(
                                "vault-open",
                                "Unlocked Vault",
                                Some(mounted.clone()),
                                Some(LockState::Unlocked),
                                Some(MediaRelease::EjectVolume),
                                false,
                                false,
                            ),
                        ],
                        vec![synthetic_device(
                            "nas",
                            "Home on nas",
                            Some(Location::uri("smb://nas/home")),
                            None,
                            None,
                            false,
                            true,
                        )],
                    ],
                );
            });
            idle(&mut host);

            let tree = host.tree();
            // Locked volume exposes Unlock button beside Eject.
            let unlock_btn =
                keyed(&tree, "sidebar-device-vault-locked-lock").expect("locked row lock button");
            assert_eq!(text(unlock_btn, "name"), "Unlock");
            let eject_btn =
                keyed(&tree, "sidebar-device-vault-locked-eject").expect("locked row eject button");
            assert_eq!(text(eject_btn, "name"), "Eject");

            // Unlocked volume exposes Lock button beside Eject.
            let lock_btn =
                keyed(&tree, "sidebar-device-vault-open-lock").expect("unlocked row lock button");
            assert_eq!(text(lock_btn, "name"), "Lock");

            // Disappeared device mid-release keeps a stand-in ghost row.
            let shown = host.app().sidebar.devices.shown();
            let ghost = shown.last().expect("ghost row");
            assert_eq!(ghost.label, "Ghost USB");
            assert!(ghost.pending);
            let ghost_row = keyed(&tree, "sidebar-device-releasing-0").expect("ghost row in tree");
            assert_eq!(text(ghost_row, "name"), "Ghost USB");

            // Right-clicking the unlocked mounted volume opens its context menu and Properties works.
            let target = host
                .runtime()
                .elements()
                .into_iter()
                .find(|el| !el.exiting && el.key.as_deref() == Some("sidebar-device-vault-open"))
                .expect("vault-open row");
            let [x, y, w, h] = target.visible;
            let (rx, ry) = (x + w / 2.0, y + h / 2.0);
            host.runtime().pointer_move(rx, ry);
            host.runtime().secondary_down(rx, ry);
            host.turn();
            host.runtime().secondary_up(rx, ry);
            idle(&mut host);
            assert!(host.run_until(PATIENCE, |h| {
                keyed(&h.tree(), "sidebar-menu-menu").is_some()
            }));
            let menu_tree = host.tree();
            let items: Vec<String> = all(&menu_tree, &|n| {
                text(n, "key").starts_with("sidebar-menu-item")
            })
            .into_iter()
            .map(|n| text(n, "name"))
            .collect();
            assert_eq!(items, ["Open in New Tab", "Lock", "Eject", "Properties"]);

            // Pick Properties from the device menu and verify it opens on the mounted root.
            let props_key = all(&menu_tree, &|n| {
                text(n, "key").starts_with("sidebar-menu-item") && text(n, "name") == "Properties"
            })
            .into_iter()
            .next()
            .map(|n| text(n, "key"))
            .expect("Properties menu item key");
            let props_el = host
                .runtime()
                .elements()
                .into_iter()
                .find(|el| !el.exiting && el.key.as_deref() == Some(props_key.as_str()))
                .expect("Properties menu item");
            let [px, py, pw, ph] = props_el.visible;
            host.runtime().pointer_move(px + pw / 2.0, py + ph / 2.0);
            host.runtime().pointer_down(px + pw / 2.0, py + ph / 2.0);
            host.turn();
            host.runtime().pointer_up(px + pw / 2.0, py + ph / 2.0);
            idle(&mut host);
            assert!(
                drive_dialogs::is_open(host.app()),
                "device Properties opens Drive Properties"
            );

            // Close Drive Properties, focus the locked encrypted volume row, and open its menu via Menu key.
            press(&mut host, Key::Escape, Mods::default());
            idle(&mut host);
            assert!(!drive_dialogs::is_open(host.app()));
            host.runtime().update(|_, tx| {
                tx.focus("sidebar-device-vault-locked", true);
            });
            idle(&mut host);
            press(&mut host, Key::ContextMenu, Mods::default());
            idle(&mut host);
            assert!(host.run_until(PATIENCE, |h| {
                keyed(&h.tree(), "sidebar-menu-menu").is_some()
            }));
            let locked_items: Vec<String> = all(&host.tree(), &|n| {
                text(n, "key").starts_with("sidebar-menu-item")
            })
            .into_iter()
            .map(|n| text(n, "name"))
            .collect();
            assert_eq!(locked_items, ["Unlock", "Eject", "Properties"]);

            clear_pending_for_test();
        },
    );
}

#[test]
fn lock_and_unlock_guards_release_on_drop_even_when_window_is_gone() {
    let first_lock = LockGuard::acquire("vault-guard-test").expect("first lock guard");
    assert!(LockGuard::acquire("vault-guard-test").is_none());
    drop(first_lock);
    assert!(LockGuard::acquire("vault-guard-test").is_some());

    let inbox = Inbox::<App>::new();
    let dead_later = inbox.later().downgrade();
    drop(inbox);

    let keys = DeviceKeys::new([Some("/dev/mapper/vault-guard-test".into())], []);
    let first_unlock =
        UnlockSlotGuard::acquire(dead_later.clone(), keys.clone()).expect("first unlock guard");
    assert!(UnlockSlotGuard::acquire(dead_later.clone(), keys.clone()).is_none());
    drop(first_unlock);
    assert!(UnlockSlotGuard::acquire(dead_later, keys).is_some());
}

#[test]
fn first_key_falls_back_to_devices_heading_when_only_devices_are_shown() {
    hosted(
        MODULE,
        "first_key_falls_back_to_devices_heading_when_only_devices_are_shown",
        |mut host| {
            host.runtime().update(|app, _| {
                shell::saved(app).change(|settings| {
                    settings.sidebar_show_home = false;
                    settings.sidebar_show_trash = false;
                    settings.sidebar_show_network = false;
                    settings.sidebar_show_recent = false;
                    settings.sidebar_show_desktop = false;
                    settings.sidebar_show_documents = false;
                    settings.sidebar_show_downloads = false;
                    settings.sidebar_show_music = false;
                    settings.sidebar_show_pictures = false;
                    settings.sidebar_show_videos = false;
                });
                crate::sidebar::relist_if_started(app);
                seed_for_test(
                    app,
                    vec![vec![synthetic_device(
                        "only-dev",
                        "USB Stick",
                        None,
                        None,
                        Some(MediaRelease::EjectVolume),
                        true,
                        false,
                    )]],
                );
            });
            idle(&mut host);
            assert_eq!(
                host.app().sidebar.first_key().as_deref(),
                Some(DEVICES_HEADING)
            );
        },
    );
}

fn drive(sort_key: Option<&str>, name: &str, identity: &str) -> DeviceHome {
    DeviceHome::Drive(DriveRank {
        sort_key: sort_key.map(str::to_owned),
        name: name.to_owned(),
        identity: Some(identity.to_owned()),
    })
}

fn nvme() -> DeviceHome {
    drive(
        Some("00coldplug/00fixed/nvme0"),
        "Samsung SSD",
        "/dev/nvme0n1",
    )
}

fn usb() -> DeviceHome {
    drive(
        Some("00coldplug/12removable/sd____a"),
        "External USB 3.0",
        "/dev/sda",
    )
}

fn row(home: &DeviceHome, name: &str, identity: &str) -> (DevicePlacement, String) {
    let placement = DevicePlacement {
        home: home.clone(),
        name: name.to_owned(),
        identity: Some(identity.to_owned()),
    };
    (placement, format!("{name} {identity}"))
}

fn names(groups: Vec<Vec<String>>) -> Vec<Vec<String>> {
    groups
        .into_iter()
        .map(|group| {
            group
                .into_iter()
                .map(|row| row.split(' ').next().unwrap_or_default().to_owned())
                .collect()
        })
        .collect()
}

#[test]
fn interleaved_partitions_are_gathered_under_their_drive_fixed_disk_first() {
    let groups = group_by_drive(vec![
        row(&usb(), "T2ERP", "/dev/sda1"),
        row(&nvme(), "Windows", "/dev/nvme0n1p3"),
        row(&usb(), "Guoxue", "/dev/sda2"),
        row(&nvme(), "Data", "/dev/nvme0n1p4"),
        row(&usb(), "2TEUI", "/dev/sda3"),
    ]);

    assert_eq!(
        names(groups),
        [vec!["Data", "Windows"], vec!["2TEUI", "Guoxue", "T2ERP"]],
    );
}

#[test]
fn drives_are_kept_apart_and_ranked_by_their_system_sort_key() {
    let second_usb = drive(
        Some("00coldplug/12removable/sd____b"),
        "External USB 3.0",
        "/dev/sdb",
    );
    let hot_plugged = drive(Some("01hotplug/1793861841"), "Stick", "/dev/sdc");
    let no_key = drive(None, "Phone", "/dev/bus/usb/001");
    let groups = group_by_drive(vec![
        row(&no_key, "Camera", "mtp"),
        row(&hot_plugged, "Stick", "/dev/sdc1"),
        row(&second_usb, "Second", "/dev/sdb1"),
        row(&usb(), "First", "/dev/sda1"),
        row(&nvme(), "System", "/dev/nvme0n1p1"),
    ]);

    assert_eq!(
        names(groups),
        [
            vec!["System"],
            vec!["First"],
            vec!["Second"],
            vec!["Stick"],
            vec!["Camera"],
        ],
    );
}

#[test]
fn rows_without_a_drive_follow_every_drive_and_network_shares_come_last() {
    let groups = group_by_drive(vec![
        row(&DeviceHome::Network, "Share", "smb://nas/share"),
        row(&DeviceHome::NoDrive, "Backup", "/mnt/backup"),
        row(&usb(), "Stick", "/dev/sda1"),
        row(&DeviceHome::NoDrive, "Archive", "/mnt/archive"),
    ]);

    assert_eq!(
        names(groups),
        [vec!["Stick"], vec!["Archive", "Backup"], vec!["Share"]],
    );
}

#[test]
fn volumes_sharing_a_name_keep_a_stable_natural_device_order() {
    let in_order = vec![
        row(&nvme(), "129 GB Volume", "/dev/nvme0n1p2"),
        row(&nvme(), "129 GB Volume", "/dev/nvme0n1p10"),
    ];
    let reversed = vec![
        row(&nvme(), "129 GB Volume", "/dev/nvme0n1p10"),
        row(&nvme(), "129 GB Volume", "/dev/nvme0n1p2"),
    ];

    let expected = [vec![
        "129 GB Volume /dev/nvme0n1p2".to_owned(),
        "129 GB Volume /dev/nvme0n1p10".to_owned(),
    ]];
    assert_eq!(group_by_drive(in_order), expected);
    assert_eq!(group_by_drive(reversed), expected);
}

type SyntheticEvents = Rc<RefCell<Vec<(String, &'static str)>>>;

fn cloned_volume_row(
    tag: &str,
    uuid: &str,
    name: &str,
    root: Option<Location>,
    events: &SyntheticEvents,
) -> (DevicePlacement, Seen) {
    let uri = root.as_ref().map(|location| {
        location
            .uri_value()
            .map(str::to_owned)
            .unwrap_or_else(|| format!("file://{}", location.display_path()))
    });
    let id = volume_row_id(VolumeRowKey {
        unix_device: None,
        uuid: Some(uuid),
        drive_identifier: None,
        root_uri: uri.as_deref(),
        name,
    });
    let placement = DevicePlacement {
        home: DeviceHome::NoDrive,
        name: name.to_owned(),
        identity: Some(id.clone()),
    };
    let seen = Seen {
        id,
        name: name.to_owned(),
        label_id: label_identity(Some(uuid), uri.as_deref()),
        description: root
            .as_ref()
            .map(Location::display_path)
            .unwrap_or_default(),
        ids: DeviceIds {
            unix_device: None,
            uuid: Some(uuid.to_owned()),
            mount_root: root
                .as_ref()
                .and_then(Location::native_path)
                .map(ToOwned::to_owned),
        },
        can_mount: root.is_none(),
        can_format: true,
        has_properties: true,
        root,
        release: Some(MediaRelease::EjectVolume),
        lock: None,
        network: false,
        can_disconnect: false,
        source: Source::SyntheticObserved {
            tag: tag.to_owned(),
            events: Rc::clone(events),
        },
    };
    (placement, seen)
}

fn click_key(host: &mut crate::host::offscreen::Offscreen, key: &str, secondary: bool) {
    let target = host
        .runtime()
        .elements()
        .into_iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("expected element key {key}"));
    let [x, y, w, h] = target.visible;
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    host.runtime().pointer_move(cx, cy);
    if secondary {
        host.runtime().secondary_down(cx, cy);
        host.turn();
        host.runtime().secondary_up(cx, cy);
    } else {
        host.runtime().pointer_down(cx, cy);
        host.turn();
        host.runtime().pointer_up(cx, cy);
    }
    idle(host);
}

#[test]
fn volume_row_id_keeps_unix_device_bare_and_disambiguates_clones_by_root_uri() {
    // Volumes with a block device path keep it bare so mount/unmount never shifts their key.
    assert_eq!(
        volume_row_id(VolumeRowKey {
            unix_device: Some("/dev/sdb1"),
            uuid: Some("SAME-UUID-1234"),
            drive_identifier: Some("/dev/sdb"),
            root_uri: Some("file:///media/usb1"),
            name: "Clone Stick",
        }),
        "/dev/sdb1"
    );

    // Without unix_device, distinct mount or activation roots differentiate colliding UUIDs,
    // shared drive identifiers, and identical volume names.
    let first = volume_row_id(VolumeRowKey {
        uuid: Some("SAME-UUID-1234"),
        root_uri: Some("file:///tmp/qa-drive/media/usb1"),
        name: "Clone Stick",
        ..VolumeRowKey::default()
    });
    let second = volume_row_id(VolumeRowKey {
        uuid: Some("SAME-UUID-1234"),
        root_uri: Some("file:///tmp/qa-drive/media/usb2"),
        name: "Clone Stick",
        ..VolumeRowKey::default()
    });
    assert_ne!(first, second);
    assert_eq!(first, "SAME-UUID-1234@file:///tmp/qa-drive/media/usb1");
    assert_eq!(second, "SAME-UUID-1234@file:///tmp/qa-drive/media/usb2");

    // Multi-partition drive fallback and unlabeled volumes without unix_device stay distinct too.
    assert_ne!(
        volume_row_id(VolumeRowKey {
            drive_identifier: Some("/dev/sdb"),
            root_uri: Some("file:///media/part1"),
            name: "Data",
            ..VolumeRowKey::default()
        }),
        volume_row_id(VolumeRowKey {
            drive_identifier: Some("/dev/sdb"),
            root_uri: Some("file:///media/part2"),
            name: "Data",
            ..VolumeRowKey::default()
        }),
    );
    assert_ne!(
        volume_row_id(VolumeRowKey {
            root_uri: Some("file:///media/a"),
            name: "Backup",
            ..VolumeRowKey::default()
        }),
        volume_row_id(VolumeRowKey {
            root_uri: Some("file:///media/b"),
            name: "Backup",
            ..VolumeRowKey::default()
        }),
    );
}

#[test]
fn finalize_rows_and_disambiguate_ids_keep_ids_unique_and_stable_across_reordering() {
    let events: SyntheticEvents = Rc::new(RefCell::new(Vec::new()));
    let usb1 = Location::local("/tmp/qa-drive/media/usb1");
    let usb2 = Location::local("/tmp/qa-drive/media/usb2");

    let forward = finalize_rows(vec![
        cloned_volume_row(
            "clone1",
            "SAME-UUID-1234",
            "Clone Stick",
            Some(usb1.clone()),
            &events,
        ),
        cloned_volume_row(
            "clone2",
            "SAME-UUID-1234",
            "Clone Stick",
            Some(usb2.clone()),
            &events,
        ),
    ]);
    let reversed = finalize_rows(vec![
        cloned_volume_row(
            "clone2",
            "SAME-UUID-1234",
            "Clone Stick",
            Some(usb2.clone()),
            &events,
        ),
        cloned_volume_row(
            "clone1",
            "SAME-UUID-1234",
            "Clone Stick",
            Some(usb1),
            &events,
        ),
    ]);
    let forward_ids: Vec<&str> = forward
        .iter()
        .flatten()
        .map(|seen| seen.id.as_str())
        .collect();
    let reversed_ids: Vec<&str> = reversed
        .iter()
        .flatten()
        .map(|seen| seen.id.as_str())
        .collect();
    assert_eq!(forward_ids, reversed_ids);
    assert_eq!(forward_ids.len(), 2);
    assert_ne!(forward_ids[0], forward_ids[1]);

    // Removing Row 1 leaves Row 2 with the exact same ID on refresh.
    let remaining = finalize_rows(vec![cloned_volume_row(
        "clone2",
        "SAME-UUID-1234",
        "Clone Stick",
        Some(usb2),
        &events,
    )]);
    assert_eq!(remaining[0][0].id, forward_ids[1]);

    // Unmounted clones without root URIs (and collisions with a literal `#2`) still get unique IDs.
    let mut groups = vec![vec![
        synthetic_device("SAME-UUID", "Clone", None, None, None, true, false),
        synthetic_device("SAME-UUID#2", "Clone", None, None, None, true, false),
        synthetic_device("SAME-UUID", "Clone", None, None, None, true, false),
        synthetic_device("SAME-UUID", "Clone", None, None, None, true, false),
    ]];
    disambiguate_ids(&mut groups);
    let ids: Vec<&str> = groups
        .iter()
        .flatten()
        .map(|seen| seen.id.as_str())
        .collect();
    assert_eq!(
        ids,
        ["SAME-UUID", "SAME-UUID#2", "SAME-UUID#3", "SAME-UUID#4"]
    );
}

#[test]
fn pending_release_matching_does_not_bleed_across_cloned_uuids() {
    // Two mounted clones without unix_device sharing a UUID must not share pending state.
    let releasing_usb2 = ReleaseKey {
        unix_device: None,
        uuid: Some("SAME-UUID-1234".into()),
        mount_root: Some(PathBuf::from("/tmp/qa-drive/media/usb2")),
        display_name: "Clone Stick".into(),
    };
    let usb1 = DeviceIds {
        unix_device: None,
        uuid: Some("SAME-UUID-1234".into()),
        mount_root: Some(PathBuf::from("/tmp/qa-drive/media/usb1")),
    };
    let usb2_mounted = DeviceIds {
        unix_device: None,
        uuid: Some("SAME-UUID-1234".into()),
        mount_root: Some(PathBuf::from("/tmp/qa-drive/media/usb2")),
    };
    let usb2_unmounted_mid_eject = DeviceIds {
        unix_device: None,
        uuid: Some("SAME-UUID-1234".into()),
        mount_root: None,
    };
    assert!(!device_matches(&releasing_usb2, &usb1));
    assert!(device_matches(&releasing_usb2, &usb2_mounted));
    assert!(device_matches(&releasing_usb2, &usb2_unmounted_mid_eject));

    // Distinct unix_device paths sharing a cloned UUID also must not cross-match.
    let releasing_sdc1 = ReleaseKey {
        unix_device: Some("/dev/sdc1".into()),
        uuid: Some("SAME-UUID-1234".into()),
        mount_root: Some(PathBuf::from("/media/usb2")),
        display_name: "Clone Stick".into(),
    };
    let sdb1 = DeviceIds {
        unix_device: Some("/dev/sdb1".into()),
        uuid: Some("SAME-UUID-1234".into()),
        mount_root: Some(PathBuf::from("/media/usb1")),
    };
    assert!(!device_matches(&releasing_sdc1, &sdb1));
}

#[test]
fn duplicate_uuid_devices_route_clicks_eject_menus_and_pending_state_independently() {
    hosted(
        MODULE,
        "duplicate_uuid_devices_route_clicks_eject_menus_and_pending_state_independently",
        |mut host| {
            let root = fixture();
            let dir1 = root.path().join("usb1");
            let dir2 = root.path().join("usb2");
            std::fs::create_dir_all(&dir1).expect("usb1 dir");
            std::fs::create_dir_all(&dir2).expect("usb2 dir");
            let usb1 = Location::local(&dir1);
            let usb2 = Location::local(&dir2);
            let events: SyntheticEvents = Rc::new(RefCell::new(Vec::new()));
            clear_pending_for_test();

            let (id1, id2, unmounted_id2) = {
                let groups = finalize_rows(vec![
                    cloned_volume_row(
                        "clone1",
                        "SAME-UUID-1234",
                        "Clone Stick",
                        Some(usb1.clone()),
                        &events,
                    ),
                    cloned_volume_row(
                        "clone2",
                        "SAME-UUID-1234",
                        "Clone Stick",
                        Some(usb2.clone()),
                        &events,
                    ),
                    cloned_volume_row("unmounted1", "UNMOUNTED-UUID", "Unmounted", None, &events),
                    cloned_volume_row("unmounted2", "UNMOUNTED-UUID", "Unmounted", None, &events),
                ]);
                let id1 = groups[0][0].id.clone();
                let id2 = groups[0][1].id.clone();
                let unmounted_id2 = groups[0][3].id.clone();
                host.runtime().update(|app, _| {
                    shell::saved(app).change(|settings| {
                        settings
                            .device_labels
                            .insert("volume:SAME-UUID-1234".into(), "Labeled Stick".into());
                    });
                    seed_for_test(app, groups);
                });
                (id1, id2, unmounted_id2)
            };
            idle(&mut host);

            // No duplicate Rune sibling keys (#dup) and custom device_labels still apply via label_id.
            let tree = host.tree();
            assert!(
                all(&tree, &|node| text(node, "key").contains("#dup")).is_empty(),
                "device rows must not emit duplicate Rune keys"
            );
            assert_eq!(
                text(
                    keyed(&tree, &format!("sidebar-device-{id2}")).expect("row 2"),
                    "name"
                ),
                "Labeled Stick"
            );

            // Clicking Row 2 opens usb2, not usb1.
            click_key(&mut host, &format!("sidebar-device-{id2}"), false);
            assert_eq!(host.app().browser.active_location(), Some(usb2.clone()));

            // Clicking Eject on Row 2 targets clone2, not clone1.
            click_key(&mut host, &format!("sidebar-device-{id2}-eject"), false);
            assert_eq!(*events.borrow(), vec![("clone2".to_owned(), "release")]);

            // Right-clicking Row 2 -> Properties inspects usb2, not usb1.
            right_click_and_pick_properties(&mut host, &format!("sidebar-device-{id2}"));
            assert_eq!(
                drive_dialogs::shown_properties_mount_path(host.app()).as_deref(),
                usb2.native_path()
            );
            press(&mut host, Key::Escape, Mods::default());
            idle(&mut host);

            // Clicking and ejecting the second unmounted duplicate-UUID row routes to unmounted2.
            events.borrow_mut().clear();
            click_key(&mut host, &format!("sidebar-device-{unmounted_id2}"), false);
            click_key(
                &mut host,
                &format!("sidebar-device-{unmounted_id2}-eject"),
                false,
            );
            assert_eq!(
                *events.borrow(),
                vec![
                    ("unmounted2".to_owned(), "mount"),
                    ("unmounted2".to_owned(), "release"),
                ]
            );

            // A pending release for clone2 marks only Row 2 pending, leaving Row 1 untouched.
            push_pending_for_test(
                ReleaseKey {
                    unix_device: None,
                    uuid: Some("SAME-UUID-1234".into()),
                    mount_root: Some(dir2),
                    display_name: "Labeled Stick".into(),
                },
                ReleaseKind::Eject,
            );
            host.runtime()
                .update(|app, tx| super::redress(app, Some(tx)));
            idle(&mut host);
            let shown = host.app().sidebar.devices.shown();
            assert!(
                !shown
                    .iter()
                    .find(|d| d.id == id1)
                    .expect("shown row 1")
                    .pending
            );
            assert!(
                shown
                    .iter()
                    .find(|d| d.id == id2)
                    .expect("shown row 2")
                    .pending
            );

            clear_pending_for_test();
        },
    );
}

fn right_click_and_pick_properties(host: &mut crate::host::offscreen::Offscreen, row_key: &str) {
    click_key(host, row_key, true);
    assert!(host.run_until(PATIENCE, |h| {
        keyed(&h.tree(), "sidebar-menu-menu").is_some()
    }));
    let props_key = all(&host.tree(), &|node| {
        text(node, "key").starts_with("sidebar-menu-item") && text(node, "name") == "Properties"
    })
    .into_iter()
    .next()
    .map(|node| text(node, "key"))
    .expect("Properties menu item key");
    click_key(host, &props_key, false);
}

#[test]
fn devices_dress_marks_group_boundaries_and_leaves_pending_standins_without_dividers() {
    clear_pending_for_test();
    let labels = HashMap::new();

    // End-to-end through finalize_rows (group_by_drive): two physical drives, a drive-less mount,
    // and a network share produce four groups.
    let placement_row = |home: DeviceHome, id: &str, name: &str, network: bool| {
        let seen = synthetic_device(
            id,
            name,
            Some(Location::local(format!("/media/{id}"))),
            None,
            None,
            false,
            network,
        );
        let placement = DevicePlacement {
            home,
            name: name.to_owned(),
            identity: Some(id.to_owned()),
        };
        (placement, seen)
    };
    let groups = finalize_rows(vec![
        placement_row(DeviceHome::Network, "share", "NAS Share", true),
        placement_row(usb(), "sda2", "USB Part 2", false),
        placement_row(nvme(), "nvme1", "System", false),
        placement_row(DeviceHome::NoDrive, "phone", "Pixel Phone", false),
        placement_row(usb(), "sda1", "USB Part 1", false),
        placement_row(nvme(), "nvme2", "Data", false),
    ]);

    // Push both a matched pending release (for sda1) and an unmatched ghost release.
    push_pending_for_test(
        ReleaseKey {
            unix_device: Some("/dev/sda1".into()),
            uuid: None,
            mount_root: None,
            display_name: "USB Part 1".into(),
        },
        ReleaseKind::Eject,
    );
    push_pending_for_test(
        ReleaseKey {
            unix_device: Some("/dev/sdz1".into()),
            uuid: None,
            mount_root: None,
            display_name: "Gone Stick".into(),
        },
        ReleaseKind::Eject,
    );

    let mut devices = super::Devices::default();
    // Intersperse empty groups to verify only non-empty groups count as boundaries.
    let mut with_empties = vec![Vec::new()];
    for group in groups {
        with_empties.push(group);
        with_empties.push(Vec::new());
    }
    devices.seen = with_empties;
    devices.dress(&labels);

    let summary: Vec<(&str, bool, bool)> = devices
        .shown()
        .iter()
        .map(|d| (d.id.as_str(), d.divider_before, d.pending))
        .collect();
    assert_eq!(
        summary,
        [
            // Group 0 (nvme): Data, System
            ("nvme2", false, false),
            ("nvme1", false, false),
            // Group 1 (usb): USB Part 1 (matched pending, group head), USB Part 2
            ("sda1", true, true),
            ("sda2", false, false),
            // Group 2 (NoDrive): Pixel Phone
            ("phone", true, false),
            // Group 3 (Network): NAS Share
            ("share", true, false),
            // Unmatched pending stand-in: no leading divider (matches main)
            ("releasing-0", false, true),
        ]
    );

    // When only unmatched pending stand-ins remain, none get a divider.
    devices.seen.clear();
    devices.dress(&labels);
    let ghost_summary: Vec<(&str, bool, bool)> = devices
        .shown()
        .iter()
        .map(|d| (d.id.as_str(), d.divider_before, d.pending))
        .collect();
    assert_eq!(
        ghost_summary,
        [("releasing-0", false, true), ("releasing-1", false, true)]
    );

    clear_pending_for_test();
}

#[test]
fn smb_domain_mounts_for_different_users_remain_distinct_device_rows() {
    let mounts = deduplicate_mount_roots(
        [
            (
                gio::File::for_uri("smb://DOMAIN;alice@corp.local/share"),
                "Domain Alice",
            ),
            (
                gio::File::for_uri("smb://DOMAIN;bob@corp.local/share"),
                "Domain Bob",
            ),
        ],
        false,
    );
    assert_eq!(
        mounts.len(),
        2,
        "distinct SMB domain users must not collapse"
    );
    assert_eq!(mounts[0].1, "Domain Alice");
    assert_eq!(mounts[1].1, "Domain Bob");
    assert_eq!(
        mounts[0].0.display_path().trim_end_matches('/'),
        "smb://DOMAIN;alice@corp.local/share"
    );
    assert_eq!(
        mounts[1].0.display_path().trim_end_matches('/'),
        "smb://DOMAIN;bob@corp.local/share"
    );
    assert!(is_network_share(&mounts[0].0));
    assert!(is_network_share(&mounts[1].0));

    let rows: Vec<(DevicePlacement, Seen)> = mounts
        .into_iter()
        .map(|(location, name)| {
            let id = location.uri_value().expect("SMB URI").to_owned();
            let placement = DevicePlacement {
                home: DeviceHome::Network,
                name: name.to_owned(),
                identity: Some(id.clone()),
            };
            let seen = synthetic_device(&id, name, Some(location), None, None, false, true);
            (placement, seen)
        })
        .collect();
    let groups = finalize_rows(rows);
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].len(), 2);
    assert_eq!(groups[0][0].name, "Domain Alice");
    assert_eq!(groups[0][1].name, "Domain Bob");
    assert_eq!(
        groups[0][0].description.trim_end_matches('/'),
        "smb://DOMAIN;alice@corp.local/share"
    );
    assert_eq!(
        groups[0][1].description.trim_end_matches('/'),
        "smb://DOMAIN;bob@corp.local/share"
    );
}

fn focus_state(host: &mut crate::host::offscreen::Offscreen) -> (Option<String>, bool) {
    let mut focused = None;
    let mut visible = false;
    host.runtime().update(|_, tx| {
        focused = tx.focused().map(str::to_owned);
        visible = tx.focus_visible();
    });
    (focused, visible)
}

fn menu_item_names(host: &crate::host::offscreen::Offscreen) -> Vec<String> {
    all(&host.tree(), &|node| {
        text(node, "key").starts_with("sidebar-menu-item")
    })
    .into_iter()
    .map(|node| text(node, "name"))
    .collect()
}

fn open_device_menu_by_keys(host: &mut crate::host::offscreen::Offscreen, row_key: &str) {
    host.runtime().update(|_, tx| tx.focus(row_key, true));
    idle(host);
    press(host, Key::ContextMenu, Mods::default());
    idle(host);
    assert!(
        host.run_until(PATIENCE, |h| keyed(&h.tree(), "sidebar-menu-menu")
            .is_some()),
        "expected context menu to open for {row_key}"
    );
}

fn hide_all_places(app: &mut App) {
    shell::saved(app).change(|settings| {
        settings.sidebar_show_home = false;
        settings.sidebar_show_trash = false;
        settings.sidebar_show_network = false;
        settings.sidebar_show_recent = false;
        settings.sidebar_show_desktop = false;
        settings.sidebar_show_documents = false;
        settings.sidebar_show_downloads = false;
        settings.sidebar_show_music = false;
        settings.sidebar_show_pictures = false;
        settings.sidebar_show_videos = false;
    });
    crate::sidebar::relist_if_started(app);
}

#[test]
fn unplugging_device_closes_open_context_menu_and_preserves_keyboard_focus() {
    hosted(
        MODULE,
        "unplugging_device_closes_open_context_menu_and_preserves_keyboard_focus",
        |mut host| {
            let folder = fixture();
            let root = Location::local(folder.path());
            host.app().open(root.clone());
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().column_entry_counts(0).is_some()
            }));
            clear_pending_for_test();
            let ephemeral = || {
                synthetic_device(
                    "ephemeral",
                    "Ephemeral Stick",
                    Some(root.clone()),
                    None,
                    Some(MediaRelease::EjectVolume),
                    false,
                    false,
                )
            };
            let backup = || {
                synthetic_device(
                    "backup",
                    "Backup Drive",
                    Some(root.clone()),
                    None,
                    Some(MediaRelease::EjectVolume),
                    false,
                    false,
                )
            };

            host.runtime()
                .update(|app, tx| seed_for_test_tx(app, vec![vec![ephemeral(), backup()]], tx));
            idle(&mut host);

            // Right-click ephemeral, then unplug it: menu closes on the same turn and focus moves to backup.
            click_key(&mut host, "sidebar-device-ephemeral", true);
            assert!(host.app().sidebar.menu.is_open());
            host.runtime()
                .update(|app, tx| seed_for_test_tx(app, vec![vec![backup()]], tx));
            host.turn();
            assert!(!host.app().sidebar.menu.is_open());
            assert!(keyed(&host.tree(), "sidebar-menu-menu").is_none());
            assert_eq!(
                focus_state(&mut host),
                (Some("sidebar-device-backup".into()), false)
            );
            press(&mut host, Key::Up, Mods::default());
            idle(&mut host);
            assert_eq!(focus_state(&mut host).0.as_deref(), Some(DEVICES_HEADING));

            // Keyboard-open menu on the last device, then unplug it: focus lands on a live sidebar row with ring.
            open_device_menu_by_keys(&mut host, "sidebar-device-backup");
            host.runtime()
                .update(|app, tx| seed_for_test_tx(app, Vec::new(), tx));
            host.turn();
            assert!(!host.app().sidebar.menu.is_open());
            let (focused, visible) = focus_state(&mut host);
            assert!(
                focused.is_some(),
                "unplugging last device must not drop focus"
            );
            assert!(visible, "keyboard-opened menu preserves focus visibility");
            press(&mut host, Key::Down, Mods::default());
            idle(&mut host);
            assert_ne!(
                focus_state(&mut host).0,
                focused,
                "keyboard navigation must stay responsive after stale menu closes"
            );

            // When all places are hidden too, unplugging the sole device falls back to the active view.
            host.runtime().update(|app, tx| {
                hide_all_places(app);
                seed_for_test_tx(app, vec![vec![ephemeral()]], tx);
            });
            idle(&mut host);
            open_device_menu_by_keys(&mut host, "sidebar-device-ephemeral");
            host.runtime()
                .update(|app, tx| seed_for_test_tx(app, Vec::new(), tx));
            host.turn();
            assert!(!host.app().sidebar.menu.is_open());
            let expected_view = shell::view_focus(host.app()).map(str::to_owned);
            assert_eq!(focus_state(&mut host).0, expected_view);
        },
    );
}

#[test]
fn pending_release_closes_open_device_context_menu_and_preserves_focus() {
    hosted(
        MODULE,
        "pending_release_closes_open_device_context_menu_and_preserves_focus",
        |mut host| {
            let folder = fixture();
            let root = Location::local(folder.path());
            host.app().open(root.clone());
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().column_entry_counts(0).is_some()
            }));
            clear_pending_for_test();
            host.runtime().update(|app, tx| {
                seed_for_test_tx(
                    app,
                    vec![vec![synthetic_device(
                        "stick",
                        "USB Stick",
                        Some(root.clone()),
                        None,
                        Some(MediaRelease::EjectVolume),
                        false,
                        false,
                    )]],
                    tx,
                );
            });
            idle(&mut host);

            // Transitioning the device to pending release closes its menu and moves focus off the disabled row.
            open_device_menu_by_keys(&mut host, "sidebar-device-stick");
            push_pending_for_test(
                ReleaseKey {
                    unix_device: Some("/dev/stick".into()),
                    uuid: None,
                    mount_root: root.native_path().map(ToOwned::to_owned),
                    display_name: "USB Stick".into(),
                },
                ReleaseKind::Eject,
            );
            host.runtime()
                .update(|app, tx| super::redress(app, Some(tx)));
            host.turn();
            assert!(!host.app().sidebar.menu.is_open());
            assert!(keyed(&host.tree(), "sidebar-menu-menu").is_none());
            assert_eq!(focus_state(&mut host), (Some(DEVICES_HEADING.into()), true));

            // Even a redress without Tx (e.g. background settings refresh) never leaves focus at None.
            clear_pending_for_test();
            host.runtime()
                .update(|app, tx| super::redress(app, Some(tx)));
            idle(&mut host);
            open_device_menu_by_keys(&mut host, "sidebar-device-stick");
            push_pending_for_test(
                ReleaseKey {
                    unix_device: Some("/dev/stick".into()),
                    uuid: None,
                    mount_root: root.native_path().map(ToOwned::to_owned),
                    display_name: "USB Stick".into(),
                },
                ReleaseKind::Eject,
            );
            host.runtime().update(|app, _| super::redress(app, None));
            assert!(!host.app().sidebar.menu.is_open());
            idle(&mut host);
            assert!(
                focus_state(&mut host).0.is_some(),
                "Sidebar::poll must restore focus when a stale menu closes without Tx"
            );
            clear_pending_for_test();
        },
    );
}

#[test]
fn device_state_change_updates_open_context_menu_in_place_without_losing_focus() {
    hosted(
        MODULE,
        "device_state_change_updates_open_context_menu_in_place_without_losing_focus",
        |mut host| {
            let folder = fixture();
            let root = Location::local(folder.path());
            host.app().open(root.clone());
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().column_entry_counts(0).is_some()
            }));
            clear_pending_for_test();
            let mounted = || {
                synthetic_device(
                    "stick",
                    "USB Stick",
                    Some(root.clone()),
                    None,
                    Some(MediaRelease::EjectVolume),
                    false,
                    false,
                )
            };
            let unmounted = || {
                synthetic_device(
                    "stick",
                    "USB Stick",
                    None,
                    None,
                    Some(MediaRelease::EjectVolume),
                    true,
                    false,
                )
            };

            host.runtime()
                .update(|app, tx| seed_for_test_tx(app, vec![vec![mounted()]], tx));
            idle(&mut host);

            open_device_menu_by_keys(&mut host, "sidebar-device-stick");
            assert_eq!(
                menu_item_names(&host),
                ["Open in New Tab", "Eject", "Properties"]
            );

            // Mounted -> unmounted updates the open menu in place and keeps focus inside the menu.
            host.runtime()
                .update(|app, tx| seed_for_test_tx(app, vec![vec![unmounted()]], tx));
            host.turn();
            assert!(host.app().sidebar.menu.is_open());
            assert_eq!(menu_item_names(&host), ["Eject", "Mount", "Properties"]);
            assert!(
                focus_state(&mut host)
                    .0
                    .as_deref()
                    .is_some_and(|key| key.starts_with("sidebar-menu-item-")),
                "focus must stay inside the updated open menu"
            );

            // Unmounted -> mounted restores Open in New Tab and activates against the fresh mount root.
            host.runtime()
                .update(|app, tx| seed_for_test_tx(app, vec![vec![mounted()]], tx));
            host.turn();
            assert!(host.app().sidebar.menu.is_open());
            assert_eq!(
                menu_item_names(&host),
                ["Open in New Tab", "Eject", "Properties"]
            );
            let tabs_before = shell::tabs::tabs(host.app()).len();
            click_key(&mut host, "sidebar-menu-item-open-in-tab", false);
            assert_eq!(shell::tabs::tabs(host.app()).len(), tabs_before + 1);
            assert_eq!(host.app().browser.active_location(), Some(root));
        },
    );
}

#[test]
fn dismissing_sidebar_menu_after_anchor_unmounts_falls_back_to_live_focus() {
    hosted(
        MODULE,
        "dismissing_sidebar_menu_after_anchor_unmounts_falls_back_to_live_focus",
        |mut host| {
            let folder = fixture();
            let root = Location::local(folder.path());
            host.app().open(root.clone());
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().column_entry_counts(0).is_some()
            }));
            clear_pending_for_test();
            host.runtime().update(|app, tx| {
                seed_for_test_tx(
                    app,
                    vec![vec![synthetic_device(
                        "ephemeral",
                        "Ephemeral Stick",
                        Some(root.clone()),
                        None,
                        Some(MediaRelease::EjectVolume),
                        false,
                        false,
                    )]],
                    tx,
                );
            });
            idle(&mut host);

            click_key(&mut host, "sidebar-device-ephemeral", true);
            assert!(host.app().sidebar.menu.is_open());

            // Simulate the anchor row unmounting behind an open menu before Escape dismisses it.
            host.runtime().update(|app, _| {
                app.sidebar.devices.seen.clear();
                let labels = shell::preferences(app).device_labels.clone();
                app.sidebar.devices.dress(&labels);
            });
            idle(&mut host);
            press(&mut host, Key::Escape, Mods::default());
            idle(&mut host);

            assert!(!host.app().sidebar.menu.is_open());
            let (focused, visible) = focus_state(&mut host);
            assert!(
                focused.is_some(),
                "dismissing a menu whose anchor unmounted must fall back to a live focus target"
            );
            assert!(visible, "Escape dismissal keeps focus visibility");
            press(&mut host, Key::Down, Mods::default());
            idle(&mut host);
            assert_ne!(focus_state(&mut host).0, focused);
        },
    );
}

#[test]
fn parked_tab_refreshes_devices_after_background_probes_and_skips_unchanged_switches() {
    hosted(
        MODULE,
        "parked_tab_refreshes_devices_after_background_probes_and_skips_unchanged_switches",
        |mut host| {
            let folder = fixture();
            let root = Location::local(folder.path());
            host.app().open(root.clone());
            assert!(host.run_until(PATIENCE, |h| {
                h.app().sidebar.is_started() && h.app().browser().column_entry_counts(0).is_some()
            }));
            clear_pending_for_test();
            clear_held_for_test();
            clear_crypto_hints_for_test();

            let reads = Rc::new(Cell::new(0usize));
            let reads_for_reader = Rc::clone(&reads);
            let _listing = install_test_listing(move |_| {
                reads_for_reader.set(reads_for_reader.get() + 1);
                let mut rows = Vec::new();
                if !held_known_for_test("/dev/liveiso") {
                    rows.push(synthetic_device(
                        "liveiso",
                        "Live ISO",
                        None,
                        None,
                        Some(MediaRelease::EjectVolume),
                        true,
                        false,
                    ));
                }
                let hint = crypto_hint_known_for_test("/dev/vault");
                let lock = is_encrypted_device(&[], None, hint.as_ref()).then_some(
                    if encrypted_device_is_locked(&[], false, hint.cleartext_open) {
                        LockState::Locked
                    } else {
                        LockState::Unlocked
                    },
                );
                rows.push(synthetic_device(
                    "vault",
                    "Vault",
                    None,
                    lock,
                    Some(MediaRelease::EjectVolume),
                    true,
                    false,
                ));
                vec![rows]
            });

            // Seed Tab 1 via the test listing and park keyboard focus on Home.
            let tab1 = shell::tabs::shown_tab(host.app());
            host.runtime().update(|app, tx| {
                super::refresh(app, Some(tx));
                tx.focus("sidebar-place-home", true);
            });
            idle(&mut host);
            let initial = |app: &App| -> Vec<(String, Option<LockState>)> {
                app.sidebar
                    .devices
                    .shown()
                    .iter()
                    .map(|device| (device.id.clone(), device.lock))
                    .collect()
            };
            assert_eq!(
                initial(host.app()),
                vec![("liveiso".into(), None), ("vault".into(), None)]
            );

            // Open Tab 2 so Tab 1 is parked while Tab 2 is active.
            let mut tab2 = tab1;
            host.runtime().update(|app, tx| {
                tab2 = shell::tabs::open(app, Some(root.clone()), 1, tx);
            });
            idle(&mut host);
            assert_eq!(shell::tabs::shown_tab(host.app()), tab2);
            assert_eq!(
                initial(host.app()),
                vec![("liveiso".into(), None), ("vault".into(), None)]
            );

            // Settle background HELD and CRYPTO_HINTS probes while Tab 1 is parked.
            record_held_for_test("/dev/liveiso", true);
            record_crypto_hint_for_test(
                "/dev/vault",
                BlockCryptoHint {
                    id_fs_usage: Some("crypto".into()),
                    cleartext_open: false,
                    ..BlockCryptoHint::default()
                },
            );
            idle(&mut host);

            // Active Tab 2 updates immediately via refresh_all_sidebars().
            assert_eq!(
                initial(host.app()),
                vec![("vault".into(), Some(LockState::Locked))]
            );

            // Switching back to parked Tab 1 immediately refreshes its device rows too.
            host.runtime().update(|app, tx| {
                assert!(shell::tabs::show(app, tab1, tx));
            });
            idle(&mut host);
            assert_eq!(shell::tabs::shown_tab(host.app()), tab1);
            assert_eq!(
                initial(host.app()),
                vec![("vault".into(), Some(LockState::Locked))]
            );
            assert_eq!(
                focus_state(&mut host).0.as_deref(),
                Some("sidebar-place-home")
            );

            // Switching tabs again when nothing changed skips redundant monitor reads and keeps focus.
            let reads_before = reads.get();
            let focus_before = focus_state(&mut host);
            host.runtime().update(|app, tx| {
                assert!(shell::tabs::show(app, tab2, tx));
                assert!(shell::tabs::show(app, tab1, tx));
            });
            idle(&mut host);
            assert_eq!(
                reads.get(),
                reads_before,
                "unchanged tab switches must not re-read the device monitor"
            );
            assert_eq!(
                initial(host.app()),
                vec![("vault".into(), Some(LockState::Locked))]
            );
            assert_eq!(focus_state(&mut host), focus_before);

            clear_held_for_test();
            clear_crypto_hints_for_test();
            clear_pending_for_test();
        },
    );
}

#[test]
fn parked_and_unstarted_tabs_sync_after_cross_tab_release_and_device_removal() {
    hosted(
        MODULE,
        "parked_and_unstarted_tabs_sync_after_cross_tab_release_and_device_removal",
        |mut host| {
            let folder = fixture();
            let root = Location::local(folder.path());
            host.app().open(root.clone());
            assert!(host.run_until(PATIENCE, |h| {
                h.app().sidebar.is_started() && h.app().browser().column_entry_counts(0).is_some()
            }));
            clear_pending_for_test();

            let stick = synthetic_device(
                "stick",
                "USB Stick",
                Some(root.clone()),
                None,
                Some(MediaRelease::EjectVolume),
                false,
                false,
            );
            let backup = synthetic_device(
                "backup",
                "Backup Drive",
                None,
                None,
                Some(MediaRelease::EjectVolume),
                true,
                false,
            );
            let backing = Rc::new(RefCell::new(vec![vec![stick]]));
            let backing_for_reader = Rc::clone(&backing);
            let _listing = install_test_listing(move |_| backing_for_reader.borrow().clone());

            let shown_summary = |app: &App| -> Vec<(String, bool)> {
                app.sidebar
                    .devices
                    .shown()
                    .iter()
                    .map(|device| (device.id.clone(), device.pending))
                    .collect()
            };

            // Start Tab 1 browsing the mounted stick, then open active Tab 2 and background Tab 3.
            let tab1 = shell::tabs::shown_tab(host.app());
            host.runtime()
                .update(|app, tx| super::refresh(app, Some(tx)));
            idle(&mut host);
            assert_eq!(shown_summary(host.app()), vec![("stick".into(), false)]);
            assert_eq!(
                host.app().sidebar.current,
                Some(ItemId::Device("stick".into()))
            );

            let mut tab2 = tab1;
            let mut tab3 = tab1;
            host.runtime().update(|app, tx| {
                tab2 = shell::tabs::open(app, Some(root.clone()), 1, tx);
                tab3 = shell::tabs::open_background(app, root.clone(), 2, tx);
            });
            idle(&mut host);
            assert_eq!(shell::tabs::shown_tab(host.app()), tab2);
            assert_eq!(shown_summary(host.app()), vec![("stick".into(), false)]);

            // Mark the stick as pending release while Tab 1 (started) and Tab 3 (unstarted) are parked.
            push_pending_for_test(
                ReleaseKey {
                    unix_device: Some("/dev/stick".into()),
                    uuid: None,
                    mount_root: root.native_path().map(ToOwned::to_owned),
                    display_name: "USB Stick".into(),
                },
                ReleaseKind::Eject,
            );
            refresh_all_sidebars();
            idle(&mut host);
            assert_eq!(shown_summary(host.app()), vec![("stick".into(), true)]);

            // Complete release and unplug the stick, replacing it with Backup Drive while Tab 1 and Tab 3 are parked.
            clear_pending_for_test();
            *backing.borrow_mut() = vec![vec![backup]];
            refresh_all_sidebars();
            idle(&mut host);
            assert_eq!(shown_summary(host.app()), vec![("backup".into(), false)]);

            // Returning to previously started parked Tab 1 drops the removed stick and shows Backup Drive.
            host.runtime().update(|app, tx| {
                assert!(shell::tabs::show(app, tab1, tx));
            });
            idle(&mut host);
            assert_eq!(shown_summary(host.app()), vec![("backup".into(), false)]);
            assert_ne!(
                host.app().sidebar.current,
                Some(ItemId::Device("stick".into())),
                "vanished device must not remain highlighted after parked tab refreshes"
            );

            // Activating never-started background Tab 3 initializes its sidebar with fresh device rows.
            host.runtime().update(|app, tx| {
                assert!(shell::tabs::show(app, tab3, tx));
            });
            idle(&mut host);
            assert!(host.app().sidebar.is_started());
            assert_eq!(shown_summary(host.app()), vec![("backup".into(), false)]);
        },
    );
}

#[test]
fn cross_window_release_moves_unvisited_restored_and_background_tabs_off_device() {
    use strata_desktop::tabs_session::RestoredSession;

    use crate::{
        host::{offscreen::Offscreen, queues},
        launch::{self, Initial},
        startup::{self, UiThread},
        test_support::in_own_process,
    };

    in_own_process(
        &format!(
            "{MODULE}::cross_window_release_moves_unvisited_restored_and_background_tabs_off_device"
        ),
        &[],
        || {
            let root = fixture();
            let device_path = root.path().join("usb-mount");
            let device_sub_path = device_path.join("photos");
            let other_path = root.path().join("other");
            std::fs::create_dir_all(&device_sub_path).expect("device subfolder");
            std::fs::create_dir_all(&other_path).expect("other folder");

            let device_root = Location::local(&device_path);
            let device_sub = Location::local(&device_sub_path);
            let other = Location::local(&other_path);
            let home = Location::local(launch::home_directory());

            let ui = UiThread::claim().expect("the UI thread");
            let mut settings = startup::load_settings();
            settings.change(|prefs| prefs.restore_tabs = true);

            // Window 1 restores [device_sub, home] with active = 1 so Tab 0 stays parked and unvisited.
            let mut win1 = Offscreen::new(ui, settings);
            win1.start(Initial::Plain(Some(RestoredSession {
                tabs: vec![device_sub.clone(), home.clone()],
                active: 1,
            })));
            assert!(
                win1.run_until(PATIENCE, |host| {
                    let keys = shell::tabs::tabs(host.app());
                    keys.len() == 2
                        && shell::tabs::shown_tab(host.app()) == keys[1]
                        && shell::tabs::tab_browser(host.app(), keys[0])
                            .and_then(|b| b.active_location())
                            == Some(device_sub.clone())
                        && host.app().browser.active_location() == Some(home.clone())
                }),
                "Window 1 must restore Tab 0 parked at device_sub while Tab 1 is active at home"
            );
            idle(&mut win1);

            // Also open an unvisited background Tab 2 at the device root in Window 1.
            let tab0 = shell::tabs::tabs(win1.app())[0];
            let tab1 = shell::tabs::tabs(win1.app())[1];
            let mut tab2 = tab1;
            win1.runtime().update(|app, tx| {
                tab2 = shell::tabs::open_background(app, device_root.clone(), 2, tx);
            });
            assert!(
                win1.run_until(PATIENCE, |host| {
                    shell::tabs::tab_browser(host.app(), tab2).and_then(|b| b.active_location())
                        == Some(device_root.clone())
                }),
                "Window 1 background Tab 2 must navigate to device_root without being visited"
            );
            idle(&mut win1);
            assert_eq!(shell::tabs::shown_tab(win1.app()), tab1);

            let win1_tab0_browser =
                Rc::clone(shell::tabs::tab_browser(win1.app(), tab0).expect("tab0 browser"));
            let win1_tab1_browser = Rc::clone(&win1.app().browser);
            let win1_tab2_browser =
                Rc::clone(shell::tabs::tab_browser(win1.app(), tab2).expect("tab2 browser"));

            let win1_wakes = Rc::new(Cell::new(0usize));
            let win1_wakes_cb = Rc::clone(&win1_wakes);
            let win1_id = shell::window_id(win1.app());
            queues::follow_with(
                win1_id,
                shell::window_later(win1.app()).downgrade(),
                move || win1_wakes_cb.set(win1_wakes_cb.get() + 1),
            );

            // Window 2 opens outside the device and initiates release.
            let mut win2 = Offscreen::new(ui, shell::share_settings(win1.app()));
            win2.app().open(other.clone());
            assert!(
                win2.run_until(PATIENCE, |host| {
                    host.app().browser.active_location() == Some(other.clone())
                }),
                "Window 2 must open outside the device"
            );
            idle(&mut win2);
            let win2_browser = Rc::clone(&win2.app().browser);

            let collected = collect_all_browsers(win2.app());
            assert_eq!(
                collected.len(),
                4,
                "collect_all_browsers must include every live tab across both windows without duplicates"
            );
            for expected in [
                &win1_tab0_browser,
                &win1_tab1_browser,
                &win1_tab2_browser,
                &win2_browser,
            ] {
                assert_eq!(
                    collected.iter().filter(|b| Rc::ptr_eq(b, expected)).count(),
                    1,
                    "each live browser must appear exactly once"
                );
            }
            drop(collected);

            // Releasing the device from Window 2 moves both unvisited Window 1 tabs to Home and wakes Window 1.
            win1_wakes.set(0);
            let mut way_back = None;
            win2.runtime().update(|app, tx| {
                way_back = Some(leave_device_across_all(app, &device_root, Some(tx)));
            });
            let way_back = way_back.expect("way_back returned");

            assert_eq!(
                win1_tab0_browser.active_location(),
                Some(home.clone()),
                "Window 1's unvisited restored Tab 0 must leave the device for Home"
            );
            assert_eq!(
                win1_tab2_browser.active_location(),
                Some(home.clone()),
                "Window 1's unvisited background Tab 2 must leave the device for Home"
            );
            assert_eq!(win1_tab1_browser.active_location(), Some(home.clone()));
            assert_eq!(win2_browser.active_location(), Some(other.clone()));
            assert!(
                win1_wakes.get() > 0,
                "moving a sibling window's tab off the device must wake that window"
            );

            // A failed unmount restores Window 1's unvisited tabs back to their previous device folders.
            win1_wakes.set(0);
            way_back.restore();
            assert_eq!(win1_tab0_browser.active_location(), Some(device_sub));
            assert_eq!(win1_tab2_browser.active_location(), Some(device_root));
            assert!(
                win1_wakes.get() > 0,
                "restoring a sibling window's tab must wake that window"
            );

            // Closing a parked tab prunes its dropped browser from collect_all_browsers.
            let tab2_weak = Rc::downgrade(&win1_tab2_browser);
            drop(win1_tab2_browser);
            win1.runtime().update(|app, tx| {
                assert!(shell::tabs::close(app, tab2, tx));
            });
            idle(&mut win1);
            assert_eq!(tab2_weak.strong_count(), 0);
            assert_eq!(
                collect_all_browsers(win2.app()).len(),
                3,
                "closed tab browser must be pruned"
            );

            // Dropping Window 1 unregisters all of its browsers from collect_all_browsers.
            queues::forget(win1_id);
            drop(win1_tab0_browser);
            drop(win1_tab1_browser);
            drop(win1);
            let remaining = collect_all_browsers(win2.app());
            assert_eq!(remaining.len(), 1);
            assert!(Rc::ptr_eq(&remaining[0], &win2_browser));
        },
    );
}

struct AsyncSlot<T> {
    inner: Rc<RefCell<(Option<T>, Option<std::task::Waker>)>>,
}

impl<T> Clone for AsyncSlot<T> {
    fn clone(&self) -> Self {
        Self {
            inner: Rc::clone(&self.inner),
        }
    }
}

impl<T> Default for AsyncSlot<T> {
    fn default() -> Self {
        Self {
            inner: Rc::new(RefCell::new((None, None))),
        }
    }
}

impl<T> AsyncSlot<T> {
    fn complete(&self, value: T) {
        let waker = {
            let mut state = self.inner.borrow_mut();
            state.0 = Some(value);
            state.1.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    async fn wait(self) -> T {
        std::future::poll_fn(|cx| {
            let mut state = self.inner.borrow_mut();
            if let Some(value) = state.0.take() {
                std::task::Poll::Ready(value)
            } else {
                state.1 = Some(cx.waker().clone());
                std::task::Poll::Pending
            }
        })
        .await
    }
}

fn header_activity_in(tree: &Value) -> Option<&Value> {
    let header = keyed(tree, "header")?;
    keyed(header, shell::ACTIVITY_KEY)
}

fn assert_header_activity(host: &mut crate::host::offscreen::Offscreen, expected: &str) {
    let tree = host.tree();
    let spinner = header_activity_in(&tree)
        .unwrap_or_else(|| panic!("expected header activity spinner ({expected}) in {tree}"));
    assert_eq!(spinner["role"], "progress-indicator");
    assert_eq!(spinner["name"], expected);
    assert_eq!(spinner["description"], expected);
    let help = host
        .runtime()
        .elements()
        .into_iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(shell::ACTIVITY_KEY))
        .and_then(|el| el.help);
    assert_eq!(help.as_deref(), Some(expected));
}

#[test]
fn held_release_shows_header_activity_after_hide_sidebar_collapse_and_tab_switch() {
    hosted(
        MODULE,
        "held_release_shows_header_activity_after_hide_sidebar_collapse_and_tab_switch",
        |mut host| {
            let root = fixture();
            host.app().open(Location::local(root.path()));
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().active_location() == Some(Location::local(root.path()))
            }));
            idle(&mut host);
            assert!(header_activity_in(&host.tree()).is_none());

            let gate: AsyncSlot<Result<(), glib::Error>> = AsyncSlot::default();
            let release_gate = gate.clone();
            let settled = Rc::new(Cell::new(false));
            let settled_cb = Rc::clone(&settled);
            let target = ReleaseTarget {
                key: ReleaseKey {
                    unix_device: Some("/dev/sdz1".to_owned()),
                    uuid: Some("slow-usb-uuid".to_owned()),
                    mount_root: None,
                    display_name: "Slow USB".to_owned(),
                },
                kind: ReleaseKind::Eject,
                unplug: true,
                sync_root: None,
                away_root: None,
            };
            host.runtime().update(move |app, tx| {
                let started = begin_release_with(
                    app,
                    target,
                    (
                        Some(tx),
                        Box::new(move || {
                            settled_cb.set(true);
                        }),
                    ),
                    move |_| release_gate.wait(),
                );
                assert!(started, "release should start");
            });
            idle(&mut host);
            assert_header_activity(&mut host, "Writing to device…");

            // Wait for the release progress overlay to appear, then click Hide.
            assert!(
                host.run_until(PATIENCE, |h| {
                    keyed(&h.tree(), "device-release-dialog").is_some()
                }),
                "release overlay should appear after the progress delay"
            );
            idle(&mut host);
            click_key(&mut host, "device-release-primary", false);
            assert!(
                host.run_until(PATIENCE, |h| {
                    keyed(&h.tree(), "device-release-dialog").is_none()
                }),
                "Hide should dismiss the release overlay"
            );
            assert_header_activity(&mut host, "Writing to device…");

            // Collapsing the sidebar to Rail and then Hidden keeps the header spinner visible.
            for _ in 0..2 {
                host.runtime().update(|app, tx| {
                    let _ =
                        crate::commands::run(app, "toggle-sidebar", crate::commands::On::Focus, tx);
                });
                idle(&mut host);
                assert_header_activity(&mut host, "Writing to device…");
            }

            // Opening and switching to another tab keeps the window-scoped spinner visible.
            let second_dir = fixture();
            let second_loc = Location::local(second_dir.path());
            host.runtime().update({
                let second_loc = second_loc.clone();
                move |app, tx| {
                    let _ = shell::tabs::open(app, Some(second_loc), 1, tx);
                }
            });
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().active_location() == Some(second_loc.clone())
            }));
            idle(&mut host);
            assert_header_activity(&mut host, "Writing to device…");

            // Completing the release clears the header activity indicator.
            gate.complete(Ok(()));
            assert!(
                host.run_until(PATIENCE, |h| {
                    settled.get() && header_activity_in(&h.tree()).is_none()
                }),
                "header activity spinner should clear once the release completes"
            );
            clear_pending_for_test();
        },
    );
}

#[test]
fn foreign_mount_wait_shows_connecting_header_activity_and_clears_on_outcome() {
    hosted(
        MODULE,
        "foreign_mount_wait_shows_connecting_header_activity_and_clears_on_outcome",
        |mut host| {
            let root = fixture();
            host.app().open(Location::local(root.path()));
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().active_location() == Some(Location::local(root.path()))
            }));
            idle(&mut host);

            for expected_outcome in [
                ForeignVolumeWaitOutcome::Mounted,
                ForeignVolumeWaitOutcome::StillLocked,
            ] {
                let gate: AsyncSlot<ForeignVolumeWaitOutcome> = AsyncSlot::default();
                let wait_gate = gate.clone();
                let observed = Rc::new(Cell::new(None));
                let observed_cb = Rc::clone(&observed);
                let window_later = shell::window_later(host.app()).downgrade();
                glib::MainContext::default().spawn_local(async move {
                    let outcome = run_foreign_mount_wait(window_later, wait_gate.wait()).await;
                    observed_cb.set(Some(outcome));
                });

                assert!(
                    host.run_until(PATIENCE, |h| header_activity_in(&h.tree()).is_some()),
                    "header spinner should appear during foreign-mount wait ({expected_outcome:?})"
                );
                assert_header_activity(&mut host, "Connecting…");

                gate.complete(expected_outcome);
                assert!(
                    host.run_until(PATIENCE, |h| {
                        observed.get() == Some(expected_outcome)
                            && header_activity_in(&h.tree()).is_none()
                    }),
                    "header spinner should clear after foreign-mount wait resolves ({expected_outcome:?})"
                );
            }
        },
    );
}

#[test]
fn overlapping_header_activities_stay_visible_until_last_guard_drops_and_survive_window_close() {
    hosted(
        MODULE,
        "overlapping_header_activities_stay_visible_until_last_guard_drops_and_survive_window_close",
        |mut host| {
            let root = fixture();
            host.app().open(Location::local(root.path()));
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().active_location() == Some(Location::local(root.path()))
            }));
            idle(&mut host);

            let first = Rc::new(RefCell::new(None));
            let second = Rc::new(RefCell::new(None));
            host.runtime().update({
                let first = Rc::clone(&first);
                let second = Rc::clone(&second);
                move |app, _| {
                    *first.borrow_mut() = Some(shell::begin_activity(app, "Writing to device…"));
                    *second.borrow_mut() = Some(shell::begin_activity(app, "Connecting…"));
                }
            });
            idle(&mut host);
            // Latest active description takes precedence.
            assert_header_activity(&mut host, "Connecting…");

            // Dropping the latest guard reveals the earlier still-active description.
            second.borrow_mut().take();
            idle(&mut host);
            assert_header_activity(&mut host, "Writing to device…");

            // Dropping the first while a newer guard is held keeps the newer one until it drops.
            host.runtime().update({
                let second = Rc::clone(&second);
                move |app, _| {
                    *second.borrow_mut() = Some(shell::begin_activity(app, "Connecting…"));
                }
            });
            idle(&mut host);
            assert_header_activity(&mut host, "Connecting…");
            first.borrow_mut().take();
            idle(&mut host);
            assert_header_activity(&mut host, "Connecting…");
            second.borrow_mut().take();
            idle(&mut host);
            assert!(header_activity_in(&host.tree()).is_none());

            // Dropping a guard after its window closes must not panic or leak.
            let leaked_past_close = Rc::new(RefCell::new(None));
            host.runtime().update({
                let leaked_past_close = Rc::clone(&leaked_past_close);
                move |app, _| {
                    *leaked_past_close.borrow_mut() =
                        Some(shell::begin_activity(app, "Writing to device…"));
                }
            });
            idle(&mut host);
            assert_header_activity(&mut host, "Writing to device…");
            drop(host);
            drop(leaked_past_close.borrow_mut().take());
        },
    );
}

#[test]
fn mount_release_capabilities_and_menu_info_gate_network_disconnect_on_can_unmount() {
    let cases = [
        ((true, false, true), (None, true)),
        ((true, true, true), (None, true)),
        ((true, false, false), (None, false)),
        ((true, true, false), (None, false)),
        ((false, true, true), (Some(MediaRelease::EjectMount), false)),
        (
            (false, false, true),
            (Some(MediaRelease::UnmountMount), false),
        ),
        ((false, false, false), (None, false)),
    ];
    for ((network, can_eject, can_unmount), expected) in cases {
        assert_eq!(
            mount_release_capabilities(network, can_eject, can_unmount),
            expected,
            "network={network}, can_eject={can_eject}, can_unmount={can_unmount}",
        );
    }

    let mut share_unmountable = synthetic_device(
        "dav-rw",
        "WebDAV Share",
        Some(Location::uri("davs://cloud.local/rw")),
        None,
        None,
        false,
        true,
    );
    share_unmountable.can_disconnect = true;

    let mut share_fixed = synthetic_device(
        "dav-ro",
        "WebDAV NoUnmount",
        Some(Location::uri("davs://cloud.local/ro")),
        None,
        None,
        false,
        true,
    );
    share_fixed.can_disconnect = false;

    let local = synthetic_device(
        "usb",
        "USB Drive",
        Some(Location::local("/media/usb")),
        None,
        Some(MediaRelease::UnmountMount),
        false,
        false,
    );

    let devices = Devices {
        seen: vec![vec![local], vec![share_unmountable, share_fixed]],
        ..Devices::default()
    };

    let rw_info = devices.menu_info("dav-rw").expect("unmountable share info");
    assert!(rw_info.network);
    assert!(rw_info.can_disconnect);

    let ro_info = devices.menu_info("dav-ro").expect("fixed share info");
    assert!(ro_info.network);
    assert!(!ro_info.can_disconnect);

    let local_info = devices.menu_info("usb").expect("local mount info");
    assert!(!local_info.network);
    assert!(!local_info.can_disconnect);
}

#[test]
fn network_share_context_menu_and_disconnect_action_respect_can_disconnect() {
    hosted(
        MODULE,
        "network_share_context_menu_and_disconnect_action_respect_can_disconnect",
        |mut host| {
            let events: Rc<RefCell<Vec<(String, &'static str)>>> = Rc::default();
            let make_share = |id: &str, name: &str, uri: &str, can_disconnect: bool| {
                let mut seen =
                    synthetic_device(id, name, Some(Location::uri(uri)), None, None, false, true);
                seen.can_disconnect = can_disconnect;
                seen.source = Source::SyntheticObserved {
                    tag: id.to_owned(),
                    events: Rc::clone(&events),
                };
                seen
            };

            host.runtime().update(|app, _| {
                seed_for_test(
                    app,
                    vec![vec![
                        make_share("dav-rw", "WebDAV Share", "davs://cloud.local/rw", true),
                        make_share("dav-ro", "WebDAV NoUnmount", "davs://cloud.local/ro", false),
                    ]],
                );
            });
            idle(&mut host);

            let menu_labels = |host: &crate::host::offscreen::Offscreen| -> Vec<String> {
                let tree = host.tree();
                all(&tree, &|node| {
                    text(node, "role").starts_with("menu-item")
                        && text(node, "key").starts_with("sidebar-menu")
                })
                .iter()
                .map(|row| text(row, "name"))
                .collect()
            };

            // Non-unmountable share omits Disconnect and has no empty trailing section.
            click_key(&mut host, "sidebar-device-dav-ro", true);
            assert!(host.run_until(PATIENCE, |h| {
                menu_labels(h) == ["Open in New Tab", "Properties"]
            }));
            let ro_model = host
                .app()
                .sidebar
                .menu
                .model()
                .expect("fixed share menu open");
            assert_eq!(ro_model.sections.len(), 2);
            assert!(ro_model.sections.iter().all(|s| !s.items.is_empty()));
            press(&mut host, Key::Escape, Mods::default());
            idle(&mut host);

            // Unmountable share offers Disconnect in its own third section.
            click_key(&mut host, "sidebar-device-dav-rw", true);
            assert!(host.run_until(PATIENCE, |h| {
                menu_labels(h) == ["Open in New Tab", "Properties", "Disconnect"]
            }));
            let rw_model = host
                .app()
                .sidebar
                .menu
                .model()
                .expect("unmountable share menu open");
            assert_eq!(rw_model.sections.len(), 3);
            assert!(rw_model.sections.iter().all(|s| !s.items.is_empty()));

            // Flipping can_disconnect to false while the menu is open removes Disconnect live.
            host.runtime().update(|app, tx| {
                seed_for_test_tx(
                    app,
                    vec![vec![
                        make_share("dav-rw", "WebDAV Share", "davs://cloud.local/rw", false),
                        make_share("dav-ro", "WebDAV NoUnmount", "davs://cloud.local/ro", false),
                    ]],
                    tx,
                );
            });
            idle(&mut host);
            assert!(host.run_until(PATIENCE, |h| {
                menu_labels(h) == ["Open in New Tab", "Properties"]
            }));
            let updated_model = host
                .app()
                .sidebar
                .menu
                .model()
                .expect("updated share menu open");
            assert_eq!(updated_model.sections.len(), 2);
            assert!(updated_model.sections.iter().all(|s| !s.items.is_empty()));
            press(&mut host, Key::Escape, Mods::default());
            idle(&mut host);

            // Direct disconnect invocation is blocked when can_disconnect is false, allowed when true.
            host.runtime().update(|app, tx| {
                seed_for_test_tx(
                    app,
                    vec![vec![
                        make_share("dav-rw", "WebDAV Share", "davs://cloud.local/rw", true),
                        make_share("dav-ro", "WebDAV NoUnmount", "davs://cloud.local/ro", false),
                    ]],
                    tx,
                );
                disconnect(app, "dav-ro", tx);
                disconnect(app, "dav-rw", tx);
            });
            assert_eq!(
                *events.borrow(),
                vec![("dav-rw".to_owned(), "disconnect")],
                "disconnect must ignore non-unmountable network shares and run for unmountable ones"
            );
        },
    );
}
