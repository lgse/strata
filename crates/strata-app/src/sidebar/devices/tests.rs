// SPDX-License-Identifier: MIT

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};

use gio::prelude::*;
use rune::{Key, Mods, Tx};
use serde_json::Value;
use strata_components::sidebar::LockState;
use strata_core::model::Location;
use strata_desktop::tabs_session::RestoredSession;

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
    App, drive_dialogs,
    host::{offscreen::Offscreen, queues},
    launch::{self, Initial},
    shell,
    sidebar::{
        keys::DEVICES_HEADING,
        menu::{
            DISCONNECT, EJECT, FORMAT, LOCK, MOUNT, OPEN_IN_TAB, PROPERTIES, SET_LABEL, UNLOCK,
            UNMOUNT, device_rows,
        },
        tests::{click_key, hide_all_places, keyed, open_local},
    },
    slots::Inbox,
    startup::{self, UiThread},
    test_support::{
        PATIENCE, fixture, hosted, in_own_process,
        view::{all, idle, press, text},
    },
};

const MODULE: &str = "sidebar::devices::tests";
type Events = Rc<RefCell<Vec<(String, &'static str)>>>;
const EJV: Option<MediaRelease> = Some(MediaRelease::EjectVolume);

fn act<T>(host: &mut Offscreen, f: impl FnOnce(&mut App, &mut Tx) -> T) -> T {
    let mut out = None;
    host.runtime().update(|a, tx| out = Some(f(a, tx)));
    idle(host);
    out.unwrap()
}

fn rkey(dev: Option<&str>, uuid: Option<&str>, root: Option<&str>, name: &str) -> ReleaseKey {
    ReleaseKey {
        unix_device: dev.map(str::to_owned),
        uuid: uuid.map(str::to_owned),
        mount_root: root.map(Into::into),
        display_name: name.to_owned(),
    }
}

fn dids(dev: Option<&str>, uuid: Option<&str>, root: Option<&str>) -> DeviceIds {
    DeviceIds {
        unix_device: dev.map(str::to_owned),
        uuid: uuid.map(str::to_owned),
        mount_root: root.map(Into::into),
    }
}

fn dev(
    id: &str,
    name: &str,
    root: Option<Location>,
    lock: Option<LockState>,
    release: Option<MediaRelease>,
) -> Seen {
    let mount_root = root
        .as_ref()
        .and_then(Location::native_path)
        .map(ToOwned::to_owned);
    Seen {
        id: id.into(),
        name: name.into(),
        label_id: None,
        description: root
            .as_ref()
            .map(Location::display_path)
            .unwrap_or_else(|| format!("/dev/{id}")),
        ids: DeviceIds {
            unix_device: Some(format!("/dev/{id}")),
            uuid: None,
            mount_root,
        },
        can_mount: root.is_none(),
        root,
        release,
        lock,
        can_format: false,
        has_properties: true,
        network: false,
        can_disconnect: false,
        source: Source::Synthetic,
    }
}

fn net_dev(id: &str, uri: &str, disc: bool, events: Option<&Events>) -> Seen {
    let mut s = dev(id, id, Some(Location::uri(uri)), None, None);
    (s.has_properties, s.network, s.can_disconnect) = (false, true, disc);
    if let Some(ev) = events {
        s.source = Source::SyntheticObserved {
            tag: id.into(),
            events: Rc::clone(ev),
        };
    }
    s
}

fn drive(sort_key: Option<&str>, name: &str, id: &str) -> DeviceHome {
    DeviceHome::Drive(DriveRank {
        sort_key: sort_key.map(str::to_owned),
        name: name.into(),
        identity: Some(id.into()),
    })
}

fn nvme() -> DeviceHome {
    drive(Some("00coldplug/00fixed/nvme0"), "SSD", "/dev/nvme0n1")
}

fn usb() -> DeviceHome {
    drive(Some("00coldplug/12removable/sd____a"), "USB", "/dev/sda")
}

fn focus_state(host: &mut Offscreen) -> (Option<String>, bool) {
    let mut out = (None, false);
    host.runtime()
        .update(|_, tx| out = (tx.focused().map(str::to_owned), tx.focus_visible()));
    out
}

fn menu_items(host: &Offscreen) -> Vec<String> {
    all(&host.tree(), &|n| {
        text(n, "key").starts_with("sidebar-menu-item")
    })
    .into_iter()
    .map(|n| text(n, "name"))
    .collect()
}

fn open_menu_by_keys(host: &mut Offscreen, row_key: &str) {
    act(host, |_, tx| tx.focus(row_key, true));
    press(host, Key::ContextMenu, Mods::default());
    assert!(host.run_until(PATIENCE, |h| {
        keyed(&h.tree(), "sidebar-menu-menu").is_some()
    }));
}

fn cloned_row(
    tag: &str,
    uuid: &str,
    root: Option<Location>,
    ev: &Events,
) -> (DevicePlacement, Seen) {
    let uri = root
        .as_ref()
        .map(|l| format!("file://{}", l.display_path()));
    let id = volume_row_id(VolumeRowKey {
        unix_device: None,
        uuid: Some(uuid),
        drive_identifier: None,
        root_uri: uri.as_deref(),
        name: "Clone",
    });
    let mut seen = dev(&id, "Clone", root.clone(), None, EJV);
    seen.label_id = label_identity(Some(uuid), uri.as_deref());
    seen.ids = DeviceIds {
        unix_device: None,
        uuid: Some(uuid.into()),
        mount_root: root
            .as_ref()
            .and_then(Location::native_path)
            .map(ToOwned::to_owned),
    };
    seen.can_format = true;
    seen.source = Source::SyntheticObserved {
        tag: tag.into(),
        events: Rc::clone(ev),
    };
    (
        DevicePlacement {
            home: DeviceHome::NoDrive,
            name: "Clone".into(),
            identity: Some(id),
        },
        seen,
    )
}

#[test]
fn unit_device_capabilities_crypto_udisks2_unlock_release_and_menus() {
    // Release, mount, path-containment, display labels, identities, loops, and network shares.
    assert_eq!(release_action(true, false, true), EJV);
    assert_eq!(
        release_action(false, true, true),
        Some(MediaRelease::EjectMount)
    );
    assert_eq!(
        release_action(false, false, true),
        Some(MediaRelease::UnmountMount)
    );
    assert_eq!(mount_release_capabilities(true, false, true), (None, true));
    assert_eq!(
        mount_release_capabilities(false, true, true),
        (Some(MediaRelease::EjectMount), false)
    );

    let stick = Location::local("/run/media/me/stick");
    assert!(
        leaves(&Location::local("/run/media/me/stick/a"), &stick)
            && !leaves(&Location::local("/run/media/me/stick2"), &stick)
    );

    let labels = HashMap::from([
        ("v:1".into(), "Photos".into()),
        ("v:2".into(), "Bad\u{7}".into()),
    ]);
    assert_eq!(
        (
            display_name(Some("v:1"), "D", &labels),
            display_name(Some("v:2"), "D", &labels)
        ),
        ("Photos".into(), "D".into())
    );
    assert_eq!(
        device_identity(Some(" "), Some("AB"), Some("d")).as_deref(),
        Some("AB")
    );
    assert_eq!(
        label_identity(Some(""), Some("file:///m")).as_deref(),
        Some("root:file:///m")
    );
    assert!(is_system_loop(Some("loop"), false) && !is_system_loop(Some("loop"), true));
    assert!(
        is_network_share(&Location::uri("SFTP://h/s"))
            && !is_network_share(&Location::uri("mtp://p/"))
    );

    // Crypto detection, UUID normalization, orphan detection, secret lookups, and UDisks2 Lock.
    let empty = BlockCryptoRef::default();
    let (luks, fs) = (
        "01234567-89ab-cdef-0123-456789abcdef",
        "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee",
    );
    let dm = BlockCryptoRef {
        dm_uuid: Some("CRYPT-LUKS2-0123456789abcdef0123456789abcdef-v"),
        ..empty
    };
    let usage = BlockCryptoRef {
        id_fs_usage: Some("crypto"),
        ..empty
    };
    assert!(is_encrypted_device(
        &["changes-prevent-symbolic"],
        None,
        empty
    ));
    assert!(is_encrypted_device(
        &[],
        Some(gio::DriveStartStopType::Password),
        empty
    ));
    assert!(is_encrypted_device(&[], None, dm) && is_encrypted_device(&[], None, usage));
    assert!(!is_encrypted_device(&["drive-harddisk"], None, empty));
    assert!(encrypted_device_is_locked(
        &["changes-prevent-symbolic"],
        true,
        true
    ));
    assert!(
        !encrypted_device_is_locked(&[], false, true)
            && encrypted_device_is_locked(&[], false, false)
    );

    assert_eq!(
        luks_uuid_from_dm_uuid(dm.dm_uuid.unwrap()).as_deref(),
        Some(luks)
    );
    assert_eq!(
        luks_uuid_from_unix_device(&format!("/dev/mapper/luks-{luks}")).as_deref(),
        Some(luks)
    );
    assert_eq!(
        normalize_luks_uuid("0123456789ABCDEF0123456789abcdef").as_deref(),
        Some(luks)
    );
    assert_eq!(normalize_luks_uuid("bad"), None);
    assert_eq!(crypto_password_uuid(Some(fs), None, empty, false), None);
    assert_eq!(
        crypto_password_uuid(Some(fs), None, dm, false).as_deref(),
        Some(luks)
    );

    let ids = vec!["/dev/sdb".into()];
    assert!(password_drive_is_orphaned(
        gio::DriveStartStopType::Password,
        Some("/dev/sdc"),
        &ids,
        false
    ));
    assert!(!password_drive_is_orphaned(
        gio::DriveStartStopType::Password,
        Some("/dev/sdb"),
        &ids,
        false
    ));
    assert!(!password_drive_is_orphaned(
        gio::DriveStartStopType::Password,
        Some("/dev/sdc"),
        &ids,
        true
    ));

    assert!(luks_password_lookups(luks).contains(&("gvfs-luks-uuid", luks.into())));
    assert_eq!(
        forget_failure_from_delete_prompt("/p/1"),
        Err(ForgetCachedPasswordError::NeedsConfirmation)
    );
    assert_eq!(
        forget_failure_from_search(2),
        Err(ForgetCachedPasswordError::ItemLocked)
    );

    let mut locked_obj = None;
    let op = |p| glib::variant::ObjectPath::try_from(p).unwrap();
    let (dm_p, sda3) = (
        "/org/freedesktop/UDisks2/block_devices/dm_2",
        "/org/freedesktop/UDisks2/block_devices/sda3",
    );
    let res = lock_encrypted_device(Some("/dev/dm-2"), None, |path, _, method, params| {
        match (path, method) {
            (_, "ResolveDevice") => Ok((vec![op(dm_p)],).to_variant()),
            (p, "Get") if p == dm_p => {
                assert_eq!(
                    params.get::<(String, String)>().unwrap().1,
                    "CryptoBackingDevice"
                );
                Ok((op(sda3).to_variant(),).to_variant())
            }
            (p, "Get") if p == sda3 => Ok((op(dm_p).to_variant(),).to_variant()),
            (p, "Lock") if p == sda3 => {
                locked_obj = Some(path.to_owned());
                Ok(().to_variant())
            }
            other => Err(LockDeviceError::CommandFailed(format!("{other:?}"))),
        }
    });
    assert_eq!((res, locked_obj.as_deref()), (Ok(()), Some(sda3)));

    // Unlock/release error classification, follow-up decisions, key matching, and re-entry guards.
    let err = |k, m| glib::Error::new(k, m);
    assert!(device_volume_mount_is_ready(
        &Err(err(gio::IOErrorEnum::AlreadyMounted, "")),
        false
    ));
    assert!(!device_volume_mount_is_ready(
        &Err(err(gio::IOErrorEnum::Failed, "")),
        false
    ));
    assert!(volume_error_is_authentication_failure(&err(
        gio::IOErrorEnum::Failed,
        "No key available with this passphrase."
    )));
    assert!(volume_error_is_in_flight_mount(&err(
        gio::IOErrorEnum::Pending,
        ""
    )));
    let vault = Location::local("/media/vault");
    assert_eq!(
        unlock_view_follow_up(Some(&Location::local("/media/vault/s")), &vault, true, true),
        UnlockViewFollowUp::Reload
    );
    assert_eq!(
        unlock_view_follow_up(Some(&Location::local("/home/m")), &vault, true, false),
        UnlockViewFollowUp::Navigate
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

    assert!(decide_gio(ReleaseKind::Eject, None, Ok(()), true).safe_to_remove);
    assert!(!decide_gio(ReleaseKind::Lock, None, Ok(()), true).safe_to_remove);
    let aborted = err(gio::IOErrorEnum::Failed, "Operation aborted by user");
    assert!(
        release_error_is_quiet(&aborted)
            && decide_gio(ReleaseKind::Unmount, None, Err(aborted), false)
                .dialog_title
                .is_none()
    );
    let busy = decide_gio(
        ReleaseKind::Unmount,
        Some("1 process"),
        Err(err(gio::IOErrorEnum::Busy, "Busy")),
        false,
    );
    assert!(
        busy.dialog_message
            .as_deref()
            .is_some_and(|m| m.contains("1 process"))
    );
    assert!(body_for_progress(Some("Syncing")).contains("Syncing"));

    let u2 = rkey(None, Some("SAME"), Some("/m/2"), "C");
    assert!(!device_matches(
        &u2,
        &dids(None, Some("SAME"), Some("/m/1"))
    ));
    assert!(device_matches(&u2, &dids(None, Some("SAME"), Some("/m/2"))));
    assert!(!device_matches(
        &rkey(Some("/dev/sdc1"), Some("SAME"), Some("/m/2"), "C"),
        &dids(Some("/dev/sdb1"), Some("SAME"), Some("/m/1"))
    ));

    let g1 = LockGuard::acquire("vault-g").unwrap();
    assert!(LockGuard::acquire("vault-g").is_none());
    drop(g1);
    assert!(LockGuard::acquire("vault-g").is_some());

    let inbox = Inbox::<App>::new();
    let dead = inbox.later().downgrade();
    drop(inbox);
    let keys = DeviceKeys::new([Some("/dev/mapper/vault-g".into())], []);
    let u1 = UnlockSlotGuard::acquire(dead.clone(), keys.clone()).unwrap();
    assert!(UnlockSlotGuard::acquire(dead.clone(), keys.clone()).is_none());
    drop(u1);
    assert!(UnlockSlotGuard::acquire(dead, keys).is_some());

    // Context menu matrix across device states.
    const M: u8 = 1;
    const F: u8 = 2;
    const L: u8 = 4;
    const P: u8 = 8;
    const N: u8 = 16;
    const D: u8 = 32;
    const W: u8 = 64;
    let mk = |root: Option<&str>, lock, release, b: u8| DeviceMenuInfo {
        id: "d".into(),
        root: root.map(|r| {
            if r.contains("://") {
                Location::uri(r)
            } else {
                Location::local(r)
            }
        }),
        lock,
        release,
        can_mount: b & M != 0,
        can_format: b & F != 0,
        can_label: b & L != 0,
        has_properties: b & P != 0,
        network: b & N != 0,
        can_disconnect: b & D != 0,
        pending: b & W != 0,
    };
    let (um, lkd, unl) = (
        Some(MediaRelease::UnmountMount),
        Some(LockState::Locked),
        Some(LockState::Unlocked),
    );
    let cases: &[(DeviceMenuInfo, bool, &[&[crate::sidebar::menu::MenuRow]])] = &[
        (
            mk(None, lkd, EJV, M | F | L | P),
            false,
            &[&[UNLOCK, EJECT, FORMAT, SET_LABEL, PROPERTIES]],
        ),
        (
            mk(Some("/m"), unl, EJV, F | L | P),
            false,
            &[
                &[OPEN_IN_TAB],
                &[LOCK, EJECT, FORMAT, SET_LABEL, PROPERTIES],
            ],
        ),
        (
            mk(None, unl, EJV, M | F | P),
            false,
            &[&[LOCK, EJECT, MOUNT, FORMAT, PROPERTIES]],
        ),
        (
            mk(None, None, None, M | F | L | P),
            false,
            &[&[MOUNT, FORMAT, SET_LABEL, PROPERTIES]],
        ),
        (
            mk(Some("/m"), None, um, L | P),
            false,
            &[&[OPEN_IN_TAB], &[UNMOUNT, SET_LABEL, PROPERTIES]],
        ),
        (
            mk(Some("smb://n/p"), None, None, N | D),
            false,
            &[&[OPEN_IN_TAB], &[PROPERTIES], &[DISCONNECT]],
        ),
        (
            mk(Some("smb://n/p"), None, None, N | D),
            true,
            &[&[PROPERTIES], &[DISCONNECT]],
        ),
        (mk(Some("smb://n/p"), None, None, N), true, &[&[PROPERTIES]]),
        (mk(Some("/m"), unl, EJV, F | L | P | W), false, &[]),
    ];
    for (info, ch, exp) in cases {
        let want: Vec<Vec<_>> = exp.iter().map(|s| s.to_vec()).collect();
        assert_eq!(device_rows(info, *ch), want);
    }
}

#[test]
fn drive_grouping_row_id_disambiguation_dividers_and_smb_domain_dedup() {
    let row = |h: &DeviceHome, n: &str, id: &str| {
        (
            DevicePlacement {
                home: h.clone(),
                name: n.into(),
                identity: Some(id.into()),
            },
            format!("{n} {id}"),
        )
    };
    let hot = drive(Some("01hotplug/1793861841"), "Stick", "/dev/sdc");
    let grouped: Vec<Vec<String>> = group_by_drive(vec![
        row(&DeviceHome::Network, "Share", "smb://n/s"),
        row(&DeviceHome::NoDrive, "Bak", "/mnt/b"),
        row(&hot, "Stick", "/dev/sdc1"),
        row(&usb(), "T2", "/dev/sda1"),
        row(&nvme(), "Win", "/dev/nvme0n1p10"),
        row(&nvme(), "Win", "/dev/nvme0n1p2"),
    ])
    .into_iter()
    .map(|v| v.into_iter().collect())
    .collect();
    assert_eq!(grouped[0], ["Win /dev/nvme0n1p2", "Win /dev/nvme0n1p10"]);
    assert_eq!(grouped.len(), 5);

    let ev: Events = Rc::default();
    let (u1, u2) = (Location::local("/tmp/m/1"), Location::local("/tmp/m/2"));
    let ids = |g: &[Vec<Seen>]| g.iter().flatten().map(|s| s.id.clone()).collect::<Vec<_>>();
    let fwd = finalize_rows(vec![
        cloned_row("c1", "S", Some(u1.clone()), &ev),
        cloned_row("c2", "S", Some(u2.clone()), &ev),
    ]);
    let rev = finalize_rows(vec![
        cloned_row("c2", "S", Some(u2), &ev),
        cloned_row("c1", "S", Some(u1), &ev),
    ]);
    assert_eq!(ids(&fwd), ids(&rev));

    let mut dups = vec![vec![
        dev("U", "C", None, None, None),
        dev("U#2", "C", None, None, None),
        dev("U", "C", None, None, None),
    ]];
    disambiguate_ids(&mut dups);
    assert_eq!(ids(&dups), ["U", "U#2", "U#3"]);

    clear_pending_for_test();
    let prow = |home, id: &str, net| {
        let s = if net {
            net_dev(id, &format!("smb://n/{id}"), true, None)
        } else {
            dev(
                id,
                id,
                Some(Location::local(format!("/m/{id}"))),
                None,
                None,
            )
        };
        (
            DevicePlacement {
                home,
                name: id.into(),
                identity: Some(id.into()),
            },
            s,
        )
    };
    let gs = finalize_rows(vec![
        prow(DeviceHome::Network, "share", true),
        prow(usb(), "sda1", false),
        prow(nvme(), "nvme1", false),
    ]);
    push_pending_for_test(
        rkey(Some("/dev/sda1"), None, None, "sda1"),
        ReleaseKind::Eject,
    );
    push_pending_for_test(
        rkey(Some("/dev/sdz1"), None, None, "Gone"),
        ReleaseKind::Eject,
    );
    let mut devs = Devices {
        seen: vec![vec![], gs[0].clone(), vec![], gs[1].clone(), gs[2].clone()],
        ..Devices::default()
    };
    let summ = |d: &Devices| {
        d.shown()
            .iter()
            .map(|r| (r.id.clone(), r.divider_before, r.pending))
            .collect::<Vec<_>>()
    };
    devs.dress(&HashMap::new());
    assert_eq!(
        summ(&devs),
        [
            ("nvme1".into(), false, false),
            ("sda1".into(), true, true),
            ("share".into(), true, false),
            ("releasing-0".into(), false, true)
        ]
    );
    devs.seen.clear();
    devs.dress(&HashMap::new());
    assert_eq!(
        summ(&devs),
        [
            ("releasing-0".into(), false, true),
            ("releasing-1".into(), false, true)
        ]
    );
    clear_pending_for_test();

    let mounts = deduplicate_mount_roots(
        [
            (gio::File::for_uri("smb://D;alice@c/s"), "A"),
            (gio::File::for_uri("smb://D;bob@c/s"), "B"),
        ],
        false,
    );
    assert!(mounts.len() == 2 && mounts[0].0.display_path() != mounts[1].0.display_path());
}

#[test]
fn encrypted_rows_disconnect_live_menu_unplug_and_focus_recovery() {
    hosted(
        MODULE,
        "encrypted_rows_disconnect_live_menu_unplug_and_focus_recovery",
        |mut host| {
            let folder = fixture();
            let root = Location::local(folder.path());
            open_local(&mut host, folder.path());
            clear_pending_for_test();

            let ev: Events = Rc::default();
            push_pending_for_test(
                rkey(Some("/dev/gone"), None, None, "Ghost USB"),
                ReleaseKind::Eject,
            );
            let vl = dev("vault-locked", "Enc", None, Some(LockState::Locked), EJV);
            let vo = dev(
                "vault-open",
                "Vault",
                Some(root.clone()),
                Some(LockState::Unlocked),
                EJV,
            );
            let shares = |rw: bool| {
                vec![
                    net_dev("dav-rw", "davs://c/rw", rw, Some(&ev)),
                    net_dev("dav-ro", "davs://c/ro", false, Some(&ev)),
                ]
            };
            act(&mut host, |a, _| {
                seed_for_test(a, vec![vec![vl, vo], shares(true)])
            });

            let tree = host.tree();
            assert_eq!(
                text(
                    keyed(&tree, "sidebar-device-vault-locked-lock").unwrap(),
                    "name"
                ),
                "Unlock"
            );
            assert_eq!(
                text(
                    keyed(&tree, "sidebar-device-vault-open-lock").unwrap(),
                    "name"
                ),
                "Lock"
            );
            assert_eq!(
                text(keyed(&tree, "sidebar-device-releasing-0").unwrap(), "name"),
                "Ghost USB"
            );

            click_key(&mut host, "sidebar-device-vault-open", true);
            click_key(&mut host, "sidebar-menu-item-properties", false);
            assert!(drive_dialogs::is_open(host.app()));
            press(&mut host, Key::Escape, Mods::default());

            // Live network disconnect capability change updates open menu & gates disconnect().
            click_key(&mut host, "sidebar-device-dav-rw", true);
            assert_eq!(
                menu_items(&host),
                ["Open in New Tab", "Properties", "Disconnect"]
            );
            act(&mut host, |a, tx| {
                seed_for_test_tx(a, vec![shares(false)], tx)
            });
            assert_eq!(menu_items(&host), ["Open in New Tab", "Properties"]);
            press(&mut host, Key::Escape, Mods::default());
            act(&mut host, |a, tx| {
                seed_for_test_tx(a, vec![shares(true)], tx);
                disconnect(a, "dav-ro", tx);
                disconnect(a, "dav-rw", tx);
            });
            assert_eq!(*ev.borrow(), vec![("dav-rw".into(), "disconnect")]);

            // Mounted <-> unmounted updates open menu in place without losing focus.
            let mk =
                |id: &str, mounted: bool| dev(id, id, mounted.then(|| root.clone()), None, EJV);
            act(&mut host, |a, tx| {
                seed_for_test_tx(a, vec![vec![mk("ephemeral", true), mk("backup", true)]], tx)
            });
            open_menu_by_keys(&mut host, "sidebar-device-backup");
            act(&mut host, |a, tx| {
                seed_for_test_tx(
                    a,
                    vec![vec![mk("ephemeral", true), mk("backup", false)]],
                    tx,
                )
            });
            assert!(
                host.app().sidebar.menu.is_open()
                    && menu_items(&host) == ["Eject", "Mount", "Properties"]
            );
            assert!(
                focus_state(&mut host)
                    .0
                    .as_deref()
                    .is_some_and(|k| k.starts_with("sidebar-menu-item-"))
            );
            act(&mut host, |a, tx| {
                seed_for_test_tx(a, vec![vec![mk("ephemeral", true), mk("backup", true)]], tx)
            });
            let tabs_before = shell::tabs::tabs(host.app()).len();
            click_key(&mut host, "sidebar-menu-item-open-in-tab", false);
            assert_eq!(shell::tabs::tabs(host.app()).len(), tabs_before + 1);

            // Unplug & pending release close open menu and keep focus live (including sole-device fallback to view).
            act(&mut host, |a, tx| {
                seed_for_test_tx(a, vec![vec![mk("ephemeral", true), mk("backup", true)]], tx)
            });
            click_key(&mut host, "sidebar-device-ephemeral", true);
            act(&mut host, |a, tx| {
                seed_for_test_tx(a, vec![vec![mk("backup", true)]], tx)
            });
            assert!(
                !host.app().sidebar.menu.is_open()
                    && focus_state(&mut host) == (Some("sidebar-device-backup".into()), false)
            );

            let rk = rkey(
                Some("/dev/backup"),
                None,
                root.native_path().and_then(|p| p.to_str()),
                "backup",
            );
            open_menu_by_keys(&mut host, "sidebar-device-backup");
            push_pending_for_test(rk, ReleaseKind::Eject);
            act(&mut host, |a, tx| super::redress(a, Some(tx)));
            assert!(
                !host.app().sidebar.menu.is_open()
                    && focus_state(&mut host) == (Some(DEVICES_HEADING.into()), true)
            );
            clear_pending_for_test();
            act(&mut host, |a, tx| {
                hide_all_places(a);
                seed_for_test_tx(a, vec![vec![mk("backup", true)]], tx);
            });
            assert_eq!(
                host.app().sidebar.first_key().as_deref(),
                Some(DEVICES_HEADING)
            );
            open_menu_by_keys(&mut host, "sidebar-device-backup");
            act(&mut host, |a, tx| seed_for_test_tx(a, Vec::new(), tx));
            assert_eq!(
                focus_state(&mut host).0.as_deref(),
                shell::view_focus(host.app())
            );
        },
    );
}

#[test]
fn duplicate_uuid_devices_route_clicks_eject_menus_and_pending_independently() {
    hosted(
        MODULE,
        "duplicate_uuid_devices_route_clicks_eject_menus_and_pending_independently",
        |mut host| {
            let root = fixture();
            let (dir1, dir2) = (root.path().join("usb1"), root.path().join("usb2"));
            std::fs::create_dir_all(&dir1).unwrap();
            std::fs::create_dir_all(&dir2).unwrap();
            let (usb1, usb2) = (Location::local(&dir1), Location::local(&dir2));
            let ev: Events = Rc::default();
            clear_pending_for_test();

            let groups = finalize_rows(vec![
                cloned_row("c1", "SAME", Some(usb1), &ev),
                cloned_row("c2", "SAME", Some(usb2.clone()), &ev),
                cloned_row("u1", "UNM", None, &ev),
                cloned_row("u2", "UNM", None, &ev),
            ]);
            let (id1, id2, unm2) = (
                groups[0][0].id.clone(),
                groups[0][1].id.clone(),
                groups[0][3].id.clone(),
            );
            act(&mut host, |a, _| {
                shell::saved(a).change(|s| {
                    s.device_labels
                        .insert("volume:SAME".into(), "Labeled".into());
                });
                seed_for_test(a, groups);
            });
            assert!(all(&host.tree(), &|n| text(n, "key").contains("#dup")).is_empty());
            assert_eq!(
                text(
                    keyed(&host.tree(), &format!("sidebar-device-{id2}")).unwrap(),
                    "name"
                ),
                "Labeled"
            );

            click_key(&mut host, &format!("sidebar-device-{id2}"), false);
            assert_eq!(host.app().browser.active_location(), Some(usb2.clone()));
            click_key(&mut host, &format!("sidebar-device-{id2}-eject"), false);
            assert_eq!(*ev.borrow(), vec![("c2".into(), "release")]);

            click_key(&mut host, &format!("sidebar-device-{id2}"), true);
            click_key(&mut host, "sidebar-menu-item-properties", false);
            assert_eq!(
                drive_dialogs::shown_properties_mount_path(host.app()).as_deref(),
                usb2.native_path()
            );
            press(&mut host, Key::Escape, Mods::default());

            ev.borrow_mut().clear();
            click_key(&mut host, &format!("sidebar-device-{unm2}"), false);
            assert_eq!(*ev.borrow(), vec![("u2".into(), "mount")]);

            push_pending_for_test(
                rkey(None, Some("SAME"), dir2.to_str(), "Labeled"),
                ReleaseKind::Eject,
            );
            act(&mut host, |a, tx| super::redress(a, Some(tx)));
            let shown = host.app().sidebar.devices.shown();
            assert!(
                !shown.iter().find(|d| d.id == id1).unwrap().pending
                    && shown.iter().find(|d| d.id == id2).unwrap().pending
            );
            clear_pending_for_test();
        },
    );
}

#[test]
fn parked_and_unstarted_tabs_sync_probes_releases_and_skip_unchanged_switches() {
    hosted(
        MODULE,
        "parked_and_unstarted_tabs_sync_probes_releases_and_skip_unchanged_switches",
        |mut host| {
            let folder = fixture();
            let root = Location::local(folder.path());
            open_local(&mut host, folder.path());
            assert!(host.run_until(PATIENCE, |h| h.app().sidebar.is_started()));
            clear_pending_for_test();
            clear_held_for_test();
            clear_crypto_hints_for_test();

            let (reads, swapped) = (Rc::new(Cell::new(0usize)), Rc::new(Cell::new(false)));
            let (rcb, scb, rloc) = (Rc::clone(&reads), Rc::clone(&swapped), root.clone());
            let _listing = install_test_listing(move |_| {
                rcb.set(rcb.get() + 1);
                if scb.get() {
                    return vec![vec![dev("backup", "Backup", None, None, EJV)]];
                }
                let mut rows = Vec::new();
                if !held_known_for_test("/dev/liveiso") {
                    rows.push(dev("liveiso", "ISO", None, None, EJV));
                }
                let hint = crypto_hint_known_for_test("/dev/vault");
                let lock = is_encrypted_device(&[], None, hint.as_ref()).then_some(
                    if encrypted_device_is_locked(&[], false, hint.cleartext_open) {
                        LockState::Locked
                    } else {
                        LockState::Unlocked
                    },
                );
                rows.push(dev("vault", "Vault", Some(rloc.clone()), lock, EJV));
                vec![rows]
            });

            let summ = |a: &App| {
                a.sidebar
                    .devices
                    .shown()
                    .iter()
                    .map(|d| (d.id.clone(), d.lock, d.pending))
                    .collect::<Vec<_>>()
            };
            let tab1 = shell::tabs::shown_tab(host.app());
            act(&mut host, |a, tx| {
                super::refresh(a, Some(tx));
                tx.focus("sidebar-place-home", true);
            });
            let (tab2, tab3) = act(&mut host, |a, tx| {
                (
                    shell::tabs::open(a, Some(root.clone()), 1, tx),
                    shell::tabs::open_background(a, root.clone(), 2, tx),
                )
            });

            record_held_for_test("/dev/liveiso", true);
            record_crypto_hint_for_test(
                "/dev/vault",
                BlockCryptoHint {
                    id_fs_usage: Some("crypto".into()),
                    ..BlockCryptoHint::default()
                },
            );
            idle(&mut host);
            assert_eq!(
                summ(host.app()),
                vec![("vault".into(), Some(LockState::Locked), false)]
            );

            act(&mut host, |a, tx| assert!(shell::tabs::show(a, tab1, tx)));
            assert_eq!(
                summ(host.app()),
                vec![("vault".into(), Some(LockState::Locked), false)]
            );
            assert_eq!(
                focus_state(&mut host).0.as_deref(),
                Some("sidebar-place-home")
            );

            let before = reads.get();
            act(&mut host, |a, tx| {
                assert!(shell::tabs::show(a, tab2, tx));
                assert!(shell::tabs::show(a, tab1, tx));
            });
            assert_eq!(reads.get(), before);

            push_pending_for_test(
                rkey(
                    Some("/dev/vault"),
                    None,
                    root.native_path().and_then(|p| p.to_str()),
                    "Vault",
                ),
                ReleaseKind::Eject,
            );
            refresh_all_sidebars();
            idle(&mut host);
            assert_eq!(
                summ(host.app()),
                vec![("vault".into(), Some(LockState::Locked), true)]
            );

            clear_pending_for_test();
            swapped.set(true);
            refresh_all_sidebars();
            idle(&mut host);
            for tab in [tab2, tab3] {
                act(&mut host, |a, tx| assert!(shell::tabs::show(a, tab, tx)));
                assert!(
                    host.app().sidebar.is_started()
                        && summ(host.app()) == vec![("backup".into(), None, false)]
                );
            }
            clear_held_for_test();
            clear_crypto_hints_for_test();
        },
    );
}

#[test]
fn cross_window_release_moves_unvisited_restored_and_background_tabs_off_device() {
    in_own_process(
        &format!(
            "{MODULE}::cross_window_release_moves_unvisited_restored_and_background_tabs_off_device"
        ),
        &[],
        || {
            let root = fixture();
            let (dev_p, other_p) = (root.path().join("usb"), root.path().join("other"));
            let sub_p = dev_p.join("photos");
            std::fs::create_dir_all(&sub_p).unwrap();
            std::fs::create_dir_all(&other_p).unwrap();
            let (dev_l, sub, home) = (
                Location::local(&dev_p),
                Location::local(&sub_p),
                Location::local(launch::home_directory()),
            );

            let ui = UiThread::claim().unwrap();
            let mut settings = startup::load_settings();
            settings.change(|p| p.restore_tabs = true);
            let mut win1 = Offscreen::new(ui, settings);
            win1.start(Initial::Plain(Some(RestoredSession {
                tabs: vec![sub.clone(), home.clone()],
                active: 1,
            })));
            assert!(win1.run_until(PATIENCE, |h| {
                let k = shell::tabs::tabs(h.app());
                k.len() == 2
                    && shell::tabs::tab_browser(h.app(), k[0]).and_then(|b| b.active_location())
                        == Some(sub.clone())
            }));
            let tab0 = shell::tabs::tabs(win1.app())[0];
            let tab2 = act(&mut win1, |a, tx| {
                shell::tabs::open_background(a, dev_l.clone(), 2, tx)
            });
            assert!(win1.run_until(PATIENCE, |h| {
                shell::tabs::tab_browser(h.app(), tab2).and_then(|b| b.active_location())
                    == Some(dev_l.clone())
            }));
            let (b0, b2) = (
                Rc::clone(shell::tabs::tab_browser(win1.app(), tab0).unwrap()),
                Rc::clone(shell::tabs::tab_browser(win1.app(), tab2).unwrap()),
            );

            let wakes = Rc::new(Cell::new(0usize));
            let wcb = Rc::clone(&wakes);
            let w1_id = shell::window_id(win1.app());
            queues::follow_with(
                w1_id,
                shell::window_later(win1.app()).downgrade(),
                move || wcb.set(wcb.get() + 1),
            );

            let mut win2 = Offscreen::new(ui, shell::share_settings(win1.app()));
            open_local(&mut win2, &other_p);
            assert_eq!(collect_all_browsers(win2.app()).len(), 4);

            wakes.set(0);
            let back = act(&mut win2, |a, tx| {
                leave_device_across_all(a, &dev_l, Some(tx))
            });
            assert_eq!(
                (b0.active_location(), b2.active_location()),
                (Some(home.clone()), Some(home))
            );
            assert!(wakes.get() > 0);
            wakes.set(0);
            back.restore();
            assert_eq!(
                (b0.active_location(), b2.active_location()),
                (Some(sub), Some(dev_l))
            );
            assert!(wakes.get() > 0);

            let weak2 = Rc::downgrade(&b2);
            drop(b2);
            act(&mut win1, |a, tx| assert!(shell::tabs::close(a, tab2, tx)));
            assert_eq!(
                (weak2.strong_count(), collect_all_browsers(win2.app()).len()),
                (0, 3)
            );
            queues::forget(w1_id);
            drop((b0, win1));
            assert_eq!(collect_all_browsers(win2.app()).len(), 1);
        },
    );
}

#[derive(Clone)]
struct Slot<T>(Rc<RefCell<(Option<T>, Option<std::task::Waker>)>>);
impl<T> Slot<T> {
    fn new() -> Self {
        Self(Rc::new(RefCell::new((None, None))))
    }
    fn set(&self, v: T) {
        let w = {
            let mut s = self.0.borrow_mut();
            s.0 = Some(v);
            s.1.take()
        };
        if let Some(w) = w {
            w.wake();
        }
    }
    async fn wait(self) -> T {
        std::future::poll_fn(|cx| {
            let mut s = self.0.borrow_mut();
            s.0.take().map_or_else(
                || {
                    s.1 = Some(cx.waker().clone());
                    std::task::Poll::Pending
                },
                std::task::Poll::Ready,
            )
        })
        .await
    }
}

#[test]
fn header_activity_covers_held_release_foreign_wait_and_overlapping_guards() {
    hosted(
        MODULE,
        "header_activity_covers_held_release_foreign_wait_and_overlapping_guards",
        |mut host| {
            let root = fixture();
            open_local(&mut host, root.path());
            let sp = |h: &Offscreen| {
                keyed(&h.tree(), "header").and_then(|hdr| keyed(hdr, shell::ACTIVITY_KEY).cloned())
            };
            let check = |h: &Offscreen, exp: &str| {
                let n = sp(h).unwrap();
                assert_eq!(
                    (&n["role"], &n["name"]),
                    (&Value::from("progress-indicator"), &Value::from(exp))
                );
            };
            assert!(sp(&host).is_none());

            let (gate, settled) = (
                Slot::<Result<(), glib::Error>>::new(),
                Rc::new(Cell::new(false)),
            );
            let (rg, scb) = (gate.clone(), Rc::clone(&settled));
            let target = ReleaseTarget {
                key: rkey(Some("/dev/sdz1"), Some("slow"), None, "USB"),
                kind: ReleaseKind::Eject,
                unplug: true,
                sync_root: None,
                away_root: None,
            };
            act(&mut host, move |a, tx| {
                assert!(begin_release_with(
                    a,
                    target,
                    (Some(tx), Box::new(move || scb.set(true))),
                    move |_| rg.wait()
                ))
            });
            check(&host, "Writing to device…");
            assert!(host.run_until(PATIENCE, |h| {
                keyed(&h.tree(), "device-release-dialog").is_some()
            }));
            click_key(&mut host, "device-release-primary", false);
            assert!(host.run_until(PATIENCE, |h| {
                keyed(&h.tree(), "device-release-dialog").is_none()
            }));
            act(&mut host, |a, tx| {
                let _ = crate::commands::run(a, "toggle-sidebar", crate::commands::On::Focus, tx);
            });
            check(&host, "Writing to device…");
            gate.set(Ok(()));
            assert!(host.run_until(PATIENCE, |h| settled.get() && sp(h).is_none()));

            let (wgate, obs) = (
                Slot::<ForeignVolumeWaitOutcome>::new(),
                Rc::new(Cell::new(None)),
            );
            let (wg, ocb, later) = (
                wgate.clone(),
                Rc::clone(&obs),
                shell::window_later(host.app()).downgrade(),
            );
            glib::MainContext::default().spawn_local(async move {
                ocb.set(Some(run_foreign_mount_wait(later, wg.wait()).await));
            });
            assert!(host.run_until(PATIENCE, |h| sp(h).is_some()));
            check(&host, "Connecting…");
            wgate.set(ForeignVolumeWaitOutcome::Mounted);
            assert!(host.run_until(PATIENCE, |h| obs.get()
                == Some(ForeignVolumeWaitOutcome::Mounted)
                && sp(h).is_none()));

            let (g1, g2) = act(&mut host, |a, _| {
                (
                    shell::begin_activity(a, "Writing to device…"),
                    shell::begin_activity(a, "Connecting…"),
                )
            });
            check(&host, "Connecting…");
            drop(g2);
            idle(&mut host);
            check(&host, "Writing to device…");
            drop((host, g1));
            clear_pending_for_test();
        },
    );
}
