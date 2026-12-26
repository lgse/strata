// SPDX-License-Identifier: MIT

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};

use gio::prelude::*;
use rune::{Key, Mods, Tx};
use serde_json::Value;
use strata_components::sidebar::{ItemId, LockState};
use strata_core::model::Location;
use strata_desktop::tabs_session::RestoredSession;
use strata_test_support::{capture_logs, captured_event};

use super::{
    DeviceMenuInfo, MediaRelease,
    crypto::{
        BlockCryptoHint, BlockCryptoRef, clear_crypto_hints_for_test, crypto_hint_known_for_test,
        crypto_password_uuid, encrypted_device_is_locked, is_encrypted_device,
        luks_uuid_from_dm_uuid, password_drive_is_orphaned, record_crypto_hint_for_test,
    },
    disconnect, display_name, install_test_listing, install_test_listing_with_system, leaves,
    listing::{
        Seen, Source, VolumeRowKey, deduplicate_mount_roots, finalize_rows, label_identity,
        mount_release_capabilities, volume_row_id,
    },
    lock::{
        ForgetCachedPasswordError, LockDeviceError, LockGuard, forget_failure_from_delete_prompt,
        forget_failure_from_search, lock_encrypted_device, luks_password_lookups,
    },
    order::{DeviceHome, DevicePlacement, DriveRank, group_by_drive},
    probes::{clear_held_for_test, held_known_for_test, needs_administrator, record_held_for_test},
    release::{
        DeviceIds, ReleaseKey, ReleaseKind, ReleaseTarget, begin_release_with,
        clear_pending_for_test, collect_all_browsers, device_matches, leave_device_across_all,
        push_pending_for_test, refresh_all_sidebars,
    },
    seed_for_test, seed_for_test_tx, system_mounts,
    unlock::{
        DeviceKeys, ForeignVolumeWaitOutcome, UnlockSlotGuard, resolve_mount_roots,
        run_foreign_mount_wait, show_unresolvable_mount_root, warn_unresolvable_mount_root,
    },
};
use crate::{
    App, drive_dialogs, error_dialog,
    host::offscreen::Offscreen,
    launch::{self, Initial},
    shell,
    sidebar::{
        keys::DEVICES_HEADING,
        menu::{
            DISCONNECT, EJECT, FORMAT, HIDE_DRIVE, LOCK, MOUNT, OPEN_IN_TAB, PROPERTIES, SET_LABEL,
            UNLOCK, UNMOUNT, device_rows,
        },
        plugins::tests::{SHOWN, Shown, one_item_section},
        tests::{click_key, hide_all_places, keyed, open_local},
    },
    slots::Inbox,
    startup::{self, UiThread},
    test_support::{
        PATIENCE, fixture, hosted, hosted_with_source, in_own_process,
        remote::{RemoteFileSource, remote_directory_entry},
        view::{all, idle, press, text},
    },
};

const MODULE: &str = "sidebar::devices::tests";
type Events = Rc<RefCell<Vec<(String, &'static str)>>>;
const EJV: Option<MediaRelease> = Some(MediaRelease::EjectVolume);

fn act<T>(h: &mut Offscreen, f: impl FnOnce(&mut App, &mut Tx) -> T) -> T {
    let mut out = None;
    h.runtime().update(|a, tx| out = Some(f(a, tx)));
    idle(h);
    out.unwrap()
}
fn wait(h: &mut Offscreen, f: impl Fn(&Offscreen) -> bool) {
    assert!(h.run_until(PATIENCE, f));
}
fn seed(h: &mut Offscreen, groups: Vec<Vec<Seen>>) {
    act(h, |a, tx| seed_for_test_tx(a, groups, tx));
}
fn rkey(dev: Option<&str>, uuid: Option<&str>, root: Option<&str>, name: &str) -> ReleaseKey {
    ReleaseKey {
        unix_device: dev.map(str::to_owned),
        uuid: uuid.map(str::to_owned),
        mount_root: root.map(Into::into),
        display_name: name.into(),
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
        .map(Into::into);
    let description = root
        .as_ref()
        .map_or_else(|| format!("/dev/{id}"), Location::display_path);
    Seen {
        id: id.into(),
        name: name.into(),
        label_id: None,
        description,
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
        system_mount: false,
        source: Source::Synthetic,
    }
}
fn net_dev(id: &str, uri: &str, disc: bool, ev: &Events) -> Seen {
    let mut s = dev(id, id, Some(Location::uri(uri)), None, None);
    (s.has_properties, s.network, s.can_disconnect) = (false, true, disc);
    s.source = Source::SyntheticObserved {
        tag: id.into(),
        events: Rc::clone(ev),
    };
    s
}
fn focus_state(h: &mut Offscreen) -> (Option<String>, bool) {
    let mut out = (None, false);
    h.runtime()
        .update(|_, tx| out = (tx.focused().map(str::to_owned), tx.focus_visible()));
    out
}
fn menu_items(h: &Offscreen) -> Vec<String> {
    all(&h.tree(), &|n| {
        text(n, "key").starts_with("sidebar-menu-item")
    })
    .into_iter()
    .map(|n| text(n, "name"))
    .collect()
}
fn open_menu(h: &mut Offscreen, row_key: &str) {
    act(h, |_, tx| tx.focus(row_key, true));
    press(h, Key::ContextMenu, Mods::default());
    wait(h, |h| keyed(&h.tree(), "sidebar-menu-menu").is_some());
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
            .map(Into::into),
    };
    seen.can_format = true;
    seen.source = Source::SyntheticObserved {
        tag: tag.into(),
        events: Rc::clone(ev),
    };
    (
        DevicePlacement {
            home: DeviceHome::NoDrive,
            rank: 1,
            name: "Clone".into(),
            identity: Some(id),
        },
        seen,
    )
}

#[test]
fn unit_device_crypto_udisks2_release_guards_and_grouping() {
    let power_off = Some(MediaRelease::PowerOffDrive);
    for (network, eject, stop, release) in [
        (true, false, true, None),
        (false, true, true, power_off),
        (false, true, false, Some(MediaRelease::EjectMount)),
        (false, false, true, power_off),
        (false, false, false, Some(MediaRelease::UnmountMount)),
    ] {
        let want = (release, network);
        assert_eq!(mount_release_capabilities(network, eject, stop, true), want);
    }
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

    let (empty, pw) = (BlockCryptoRef::default(), gio::DriveStartStopType::Password);
    let (luks, fs) = (
        "01234567-89ab-cdef-0123-456789abcdef",
        "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee",
    );
    let dm = BlockCryptoRef {
        dm_uuid: Some("CRYPT-LUKS2-0123456789abcdef0123456789abcdef-v"),
        ..empty
    };
    assert_eq!(
        luks_uuid_from_dm_uuid(dm.dm_uuid.unwrap()).as_deref(),
        Some(luks)
    );
    assert_eq!(crypto_password_uuid(Some(fs), None, empty, false), None);
    assert_eq!(
        crypto_password_uuid(Some(fs), None, dm, false).as_deref(),
        Some(luks)
    );
    let seen_ids = vec!["/dev/sdb".into()];
    assert!(
        password_drive_is_orphaned(pw, Some("/dev/sdc"), &seen_ids, false)
            && !password_drive_is_orphaned(pw, Some("/dev/sdb"), &seen_ids, false)
    );
    assert!(luks_password_lookups(luks).contains(&("gvfs-luks-uuid", luks.into())));
    assert_eq!(
        (
            forget_failure_from_delete_prompt("/p/1"),
            forget_failure_from_search(2)
        ),
        (
            Err(ForgetCachedPasswordError::NeedsConfirmation),
            Err(ForgetCachedPasswordError::ItemLocked)
        )
    );

    let mut locked_obj = None;
    let op = |p| glib::variant::ObjectPath::try_from(p).unwrap();
    let (dm_p, sda3) = (
        "/org/freedesktop/UDisks2/block_devices/dm_2",
        "/org/freedesktop/UDisks2/block_devices/sda3",
    );
    let res = lock_encrypted_device(Some("/dev/dm-2"), None, |path, _, m, params| {
        match (path, m) {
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

    let dids = |d: Option<&str>, r: &str| DeviceIds {
        unix_device: d.map(str::to_owned),
        uuid: Some("SAME".into()),
        mount_root: Some(r.into()),
    };
    let u2 = rkey(None, Some("SAME"), Some("/m/2"), "C");
    assert!(!device_matches(&u2, &dids(None, "/m/1")) && device_matches(&u2, &dids(None, "/m/2")));
    assert!(!device_matches(
        &rkey(Some("/dev/sdc1"), Some("SAME"), Some("/m/2"), "C"),
        &dids(Some("/dev/sdb1"), "/m/1")
    ));

    let g1 = LockGuard::acquire("v").unwrap();
    assert!(LockGuard::acquire("v").is_none());
    drop(g1);
    assert!(LockGuard::acquire("v").is_some());
    let inbox = Inbox::<App>::new();
    let dead = inbox.later().downgrade();
    drop(inbox);
    let keys = DeviceKeys::new([Some("/dev/mapper/v".into())], []);
    let u1 = UnlockSlotGuard::acquire(dead.clone(), keys.clone()).unwrap();
    assert!(UnlockSlotGuard::acquire(dead.clone(), keys.clone()).is_none());
    drop(u1);
    assert!(UnlockSlotGuard::acquire(dead, keys).is_some());

    let drv = |k: &str, id: &str| {
        DeviceHome::Drive(DriveRank {
            sort_key: Some(k.into()),
            name: id.into(),
            identity: Some(id.into()),
        })
    };
    let (nvme, usb) = (
        drv("00coldplug/00fixed/nvme0", "/dev/nvme0n1"),
        drv("00coldplug/12removable/sd____a", "/dev/sda"),
    );
    let pl = |h: &DeviceHome, id: &str| DevicePlacement {
        home: h.clone(),
        rank: 1,
        name: id.into(),
        identity: Some(id.into()),
    };
    let grouped = group_by_drive(vec![
        (pl(&DeviceHome::Network, "s"), "s"),
        (pl(&usb, "sda1"), "sda1"),
        (pl(&nvme, "/dev/nvme0n1p10"), "p10"),
        (pl(&nvme, "/dev/nvme0n1p2"), "p2"),
    ]);
    assert_eq!(
        (grouped.len(), grouped[0].as_slice()),
        (3, &["p2", "p10"][..])
    );

    let mounts = deduplicate_mount_roots(
        [
            (gio::File::for_uri("smb://D;alice@c/s"), "A"),
            (gio::File::for_uri("smb://D;bob@c/s"), "B"),
        ],
        false,
    );
    assert!(mounts.len() == 2 && mounts[0].0.display_path() != mounts[1].0.display_path());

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
        can_hide: false,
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
fn devices_rows_menus_duplicate_uuids_focus_and_parked_tab_sync() {
    hosted(
        MODULE,
        "devices_rows_menus_duplicate_uuids_focus_and_parked_tab_sync",
        run_devices_hosted,
    );
}
fn run_devices_hosted(mut host: Offscreen) {
    let folder = fixture();
    let (dir1, dir2) = (folder.path().join("usb1"), folder.path().join("usb2"));
    std::fs::create_dir_all(&dir1).unwrap();
    std::fs::create_dir_all(&dir2).unwrap();
    let (root, usb1, usb2) = (
        Location::local(folder.path()),
        Location::local(&dir1),
        Location::local(&dir2),
    );
    open_local(&mut host, folder.path());
    wait(&mut host, |h| h.app().sidebar.is_started());
    clear_pending_for_test();

    let ev: Events = Rc::default();
    push_pending_for_test(
        rkey(Some("/dev/gone"), None, None, "Ghost USB"),
        ReleaseKind::Eject,
    );
    let shares = |rw| vec![net_dev("dav-rw", "davs://c/rw", rw, &ev)];
    seed(
        &mut host,
        vec![
            vec![
                dev("vault-locked", "Enc", None, Some(LockState::Locked), EJV),
                dev(
                    "vault-open",
                    "Vault",
                    Some(root.clone()),
                    Some(LockState::Unlocked),
                    EJV,
                ),
            ],
            shares(true),
        ],
    );
    let tree = host.tree();
    for (k, exp) in [
        ("sidebar-device-vault-locked-lock", "Unlock"),
        ("sidebar-device-vault-open-lock", "Lock"),
        ("sidebar-device-releasing-0", "Ghost USB"),
    ] {
        assert_eq!(text(keyed(&tree, k).unwrap(), "name"), exp);
    }
    clear_pending_for_test();

    click_key(&mut host, "sidebar-device-dav-rw", true);
    assert_eq!(
        menu_items(&host),
        ["Open in New Tab", "Properties", "Disconnect"]
    );
    seed(&mut host, vec![shares(false)]);
    assert_eq!(menu_items(&host), ["Open in New Tab", "Properties"]);
    press(&mut host, Key::Escape, Mods::default());
    act(&mut host, |a, tx| {
        seed_for_test_tx(a, vec![shares(true)], tx);
        disconnect(a, "dav-rw", tx);
    });
    assert_eq!(*ev.borrow(), vec![("dav-rw".into(), "disconnect")]);

    ev.borrow_mut().clear();
    let groups = finalize_rows(vec![
        cloned_row("c1", "SAME", Some(usb1), &ev),
        cloned_row("c2", "SAME", Some(usb2.clone()), &ev),
        cloned_row("u1", "UNM", None, &ev),
    ]);
    let (id1, id2, unm) = (
        groups[0][0].id.clone(),
        groups[0][1].id.clone(),
        groups[0][2].id.clone(),
    );
    act(&mut host, |a, _| {
        shell::saved(a).change(|s| {
            _ = s
                .device_labels
                .insert("volume:SAME".into(), "Labeled".into())
        });
        seed_for_test(a, groups);
    });
    assert!(all(&host.tree(), &|n| text(n, "key").contains("#dup")).is_empty());
    let key2 = format!("sidebar-device-{id2}");
    assert_eq!(text(keyed(&host.tree(), &key2).unwrap(), "name"), "Labeled");
    click_key(&mut host, &format!("{key2}-eject"), false);
    assert_eq!(*ev.borrow(), vec![("c2".into(), "release")]);
    click_key(&mut host, &key2, true);
    click_key(&mut host, "sidebar-menu-item-properties", false);
    assert_eq!(
        drive_dialogs::shown_properties_mount_path(host.app()).as_deref(),
        usb2.native_path()
    );
    press(&mut host, Key::Escape, Mods::default());
    ev.borrow_mut().clear();
    click_key(&mut host, &format!("sidebar-device-{unm}"), false);
    assert_eq!(*ev.borrow(), vec![("u1".into(), "mount")]);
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

    {
        clear_crypto_hints_for_test();
        clear_held_for_test();
        let swapped = Rc::new(Cell::new(false));
        let (scb, rloc) = (Rc::clone(&swapped), root.clone());
        let _listing = install_test_listing(move |_| {
            if scb.get() {
                return vec![vec![dev("backup", "Backup", None, None, EJV)]];
            }
            let hint = crypto_hint_known_for_test("/dev/vault");
            let lock = is_encrypted_device(&[], None, hint.as_ref()).then_some(
                if encrypted_device_is_locked(&[], false, hint.cleartext_open) {
                    LockState::Locked
                } else {
                    LockState::Unlocked
                },
            );
            let mut row = dev("vault", "Vault", Some(rloc.clone()), lock, EJV);
            if held_known_for_test("/dev/vault") {
                row.release = None;
            }
            vec![vec![row]]
        });
        let summ = |a: &App| {
            a.sidebar
                .devices
                .shown()
                .iter()
                .map(|d| (d.id.clone(), d.lock, d.release.is_some()))
                .collect::<Vec<_>>()
        };
        let tab1 = shell::tabs::shown_tab(host.app());
        act(&mut host, |a, tx| {
            super::refresh(a, Some(tx));
            tx.focus("sidebar-place-home", true);
        });
        let tab2 = act(&mut host, |a, tx| {
            shell::tabs::open_background(a, root.clone(), 1, tx)
        });
        act(&mut host, |a, tx| assert!(shell::tabs::show(a, tab2, tx)));
        record_crypto_hint_for_test(
            "/dev/vault",
            BlockCryptoHint {
                id_fs_usage: Some("crypto".into()),
                ..BlockCryptoHint::default()
            },
        );
        record_held_for_test("/dev/vault", true);
        idle(&mut host);
        act(&mut host, |a, tx| assert!(shell::tabs::show(a, tab1, tx)));
        assert_eq!(
            summ(host.app()),
            vec![("vault".into(), Some(LockState::Locked), false)]
        );
        assert_eq!(
            focus_state(&mut host).0.as_deref(),
            Some("sidebar-place-home")
        );
        swapped.set(true);
        refresh_all_sidebars();
        idle(&mut host);
        act(&mut host, |a, tx| assert!(shell::tabs::show(a, tab2, tx)));
        assert!(
            host.app().sidebar.is_started()
                && summ(host.app()) == vec![("backup".into(), None, true)]
        );
        clear_crypto_hints_for_test();
        clear_held_for_test();
    }

    let mk = |id: &str, m: bool| dev(id, id, m.then(|| root.clone()), None, EJV);
    seed(&mut host, vec![vec![mk("backup", true)]]);
    open_menu(&mut host, "sidebar-device-backup");
    seed(&mut host, vec![vec![mk("backup", false)]]);
    assert!(
        host.app().sidebar.menu.is_open() && menu_items(&host) == ["Eject", "Mount", "Properties"]
    );
    assert!(
        focus_state(&mut host)
            .0
            .as_deref()
            .is_some_and(|k| k.starts_with("sidebar-menu-item-"))
    );

    host.runtime().pointer_move(0.0, 0.0);
    press(&mut host, Key::Escape, Mods::default());
    seed(&mut host, vec![vec![mk("backup", true)]]);
    open_menu(&mut host, "sidebar-device-backup");
    push_pending_for_test(
        rkey(
            Some("/dev/backup"),
            None,
            root.native_path().and_then(|p| p.to_str()),
            "backup",
        ),
        ReleaseKind::Eject,
    );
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
    open_menu(&mut host, "sidebar-device-backup");
    seed(&mut host, Vec::new());
    assert_eq!(
        focus_state(&mut host).0.as_deref(),
        shell::view_focus(host.app())
    );
}

#[test]
fn cross_window_release_moves_restored_and_background_tabs_off_device() {
    let path =
        format!("{MODULE}::cross_window_release_moves_restored_and_background_tabs_off_device");
    in_own_process(&path, &[], run_cross_window_release);
}
fn run_cross_window_release() {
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
    let tab_loc = |a: &App, t| shell::tabs::tab_browser(a, t).and_then(|b| b.active_location());
    wait(&mut win1, |h| {
        let k = shell::tabs::tabs(h.app());
        k.len() == 2 && tab_loc(h.app(), k[0]) == Some(sub.clone())
    });
    let tab0 = shell::tabs::tabs(win1.app())[0];
    let tab2 = act(&mut win1, |a, tx| {
        shell::tabs::open_background(a, dev_l.clone(), 2, tx)
    });
    wait(&mut win1, |h| tab_loc(h.app(), tab2) == Some(dev_l.clone()));
    let (b0, b2) = (
        Rc::clone(shell::tabs::tab_browser(win1.app(), tab0).unwrap()),
        Rc::clone(shell::tabs::tab_browser(win1.app(), tab2).unwrap()),
    );

    let mut win2 = Offscreen::new(ui, shell::share_settings(win1.app()));
    open_local(&mut win2, &other_p);
    assert_eq!(collect_all_browsers(win2.app()).len(), 4);

    let back = act(&mut win2, |a, tx| {
        leave_device_across_all(a, &dev_l, Some(tx))
    });
    assert_eq!(
        (b0.active_location(), b2.active_location()),
        (Some(home.clone()), Some(home))
    );
    back.restore();
    assert_eq!(
        (b0.active_location(), b2.active_location()),
        (Some(sub), Some(dev_l))
    );
}

#[test]
fn fstab_entry_needs_an_administrator_unless_it_names_users() {
    for (options, expected) in [
        (None, true),
        (Some("rw,relatime,x-gvfs-show"), true),
        (Some("defaults,nofail,user_xattr"), true),
        (Some("rw,user,noauto"), false),
        (Some("users"), false),
    ] {
        assert_eq!(needs_administrator(options), expected, "{options:?}");
    }
}

#[test]
fn system_mount_offers_unmount_from_its_menu_only() {
    hosted(
        MODULE,
        "system_mount_offers_unmount_from_its_menu_only",
        run_system_mount_row,
    );
}
fn run_system_mount_row(mut host: Offscreen) {
    let folder = fixture();
    open_local(&mut host, folder.path());
    wait(&mut host, |h| h.app().sidebar.is_started());
    let ev: Events = Rc::default();
    let disk = |id: &str, system_mount, lock| {
        let root = folder.path().join(id);
        std::fs::create_dir_all(&root).unwrap();
        let unmount = Some(MediaRelease::UnmountMount);
        let mut seen = dev(id, id, Some(Location::local(&root)), lock, unmount);
        seen.system_mount = system_mount;
        seen.source = Source::SyntheticObserved {
            tag: id.into(),
            events: Rc::clone(&ev),
        };
        seen
    };
    seed(
        &mut host,
        vec![vec![
            disk("fstab", true, None),
            disk("vault", true, Some(LockState::Unlocked)),
            disk("usb", false, None),
        ]],
    );
    let tree = host.tree();
    let drawn = |key: &str| keyed(&tree, key).is_some();
    assert!(
        !drawn("sidebar-device-fstab-eject")
            && !drawn("sidebar-device-vault-eject")
            && drawn("sidebar-device-vault-lock")
            && drawn("sidebar-device-usb-eject")
    );

    click_key(&mut host, "sidebar-device-fstab", true);
    assert!(menu_items(&host).contains(&"Unmount".to_owned()));
    click_key(&mut host, "sidebar-menu-item-device-unmount", false);
    assert_eq!(*ev.borrow(), vec![("fstab".into(), "release")]);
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
        run_header_activity,
    );
}
fn run_header_activity(mut host: Offscreen) {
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
    wait(&mut host, |h| {
        keyed(&h.tree(), "device-release-dialog").is_some()
    });
    click_key(&mut host, "device-release-primary", false);
    wait(&mut host, |h| {
        keyed(&h.tree(), "device-release-dialog").is_none()
    });
    act(&mut host, |a, tx| {
        let _ = crate::commands::run(a, "toggle-sidebar", crate::commands::On::Focus, tx);
    });
    check(&host, "Writing to device…");
    gate.set(Ok(()));
    wait(&mut host, |h| settled.get() && sp(h).is_none());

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
    wait(&mut host, |h| sp(h).is_some());
    check(&host, "Connecting…");
    wgate.set(ForeignVolumeWaitOutcome::Mounted);
    wait(&mut host, |h| {
        obs.get() == Some(ForeignVolumeWaitOutcome::Mounted) && sp(h).is_none()
    });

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
}

#[test]
fn unresolvable_mounted_root_logs_redacted_warn_and_shows_dialog_when_requested() {
    hosted(
        MODULE,
        "unresolvable_mounted_root_logs_redacted_warn_and_shows_dialog_when_requested",
        |mut host| {
            let mut sanitized = String::new();
            let logs = capture_logs(|| {
                sanitized = warn_unresolvable_mount_root(
                    "smb://alice:s3cret@[usb:001,002]/My Share?tok=1#frag",
                );
            });
            assert_eq!(sanitized, "smb://[usb:001,002]/My Share");
            let warn = captured_event(&logs, "mounted volume root could not be resolved");
            assert!(
                warn.split_whitespace().next() == Some("WARN")
                    && warn.contains("smb://[usb:001,002]/My Share"),
                "{logs}"
            );
            assert!(
                ["alice", "s3cret", "tok", "frag"]
                    .iter()
                    .all(|secret| !logs.contains(secret)),
                "{logs}"
            );

            for (user_asked, dismissed) in [(false, false), (true, true)] {
                let target = sanitized.clone();
                act(&mut host, move |app, _| {
                    show_unresolvable_mount_root(app, target, user_asked, dismissed);
                });
                assert!(
                    error_dialog::shown_details(host.app()).is_none(),
                    "user_asked={user_asked}, dismissed={dismissed}"
                );
            }

            let target = sanitized.clone();
            act(&mut host, move |app, _| {
                show_unresolvable_mount_root(app, target, true, false);
            });
            let details = error_dialog::shown_details(host.app()).expect("error dialog shown");
            assert_eq!(details.2, "Unable to mount volume");
            assert_eq!(
                details.4,
                "The requested location is unavailable\nsmb://[usb:001,002]/My Share"
            );

            let unresolvable_successor = gio::File::for_uri("smb://[usb:001,002]/share");
            let failed = resolve_mount_roots(None, || Some(unresolvable_successor.clone()))
                .expect_err("unresolvable successor mount root should be returned as Err");
            assert_eq!(failed.uri(), "smb://[usb:001,002]/share");
            let resolved_successor =
                resolve_mount_roots(None, || Some(gio::File::for_uri("mtp://[usb:001,002]/")))
                    .expect("valid successor mount root should resolve");
            assert_eq!(
                resolved_successor,
                Some(Location::uri("mtp://[usb:001,002]/"))
            );
            assert!(
                resolve_mount_roots(None, || None)
                    .expect("no mount root returns Ok(None)")
                    .is_none()
            );
        },
    );
}

#[test]
fn follow_highlights_mounted_bracketed_device_across_trailing_slash() {
    let source = RemoteFileSource::new();
    let root_uri = "mtp://[usb:001,002]/";
    let child_uri = "mtp://[usb:001,002]/Internal%20Storage";
    source.mark_mounted(root_uri);
    source.set_listing(
        root_uri,
        vec![remote_directory_entry(child_uri, "Internal Storage")],
    );
    source.mark_mounted(child_uri);
    source.set_listing(child_uri, vec![]);

    hosted_with_source(
        MODULE,
        "follow_highlights_mounted_bracketed_device_across_trailing_slash",
        move || Rc::new(source),
        |mut host| {
            seed(
                &mut host,
                vec![vec![dev(
                    "phone",
                    "Phone",
                    Some(Location::uri(root_uri)),
                    None,
                    None,
                )]],
            );

            let child = Location::uri(child_uri);
            let parent = child.parent().expect("MTP child has bare root parent");
            assert_eq!(parent, Location::uri("mtp://[usb:001,002]"));

            host.app().open(child.clone());
            wait(&mut host, |h| {
                h.app().browser().active_location() == Some(child.clone())
            });
            assert_eq!(host.app().sidebar.current, None);

            host.app().open(parent.clone());
            wait(&mut host, |h| {
                h.app().browser().active_location() == Some(parent.clone())
            });
            assert_eq!(
                host.app().sidebar.current,
                Some(ItemId::Device("phone".into()))
            );
        },
    );
}

#[test]
fn a_claimed_mount_keeps_the_open_folder_highlighted_as_its_section_folds() {
    hosted(
        MODULE,
        "a_claimed_mount_keeps_the_open_folder_highlighted_as_its_section_folds",
        |mut host| {
            let root = fixture();
            let folder = root.path().to_path_buf();
            let uri = glib::filename_to_uri(&folder, None).unwrap();
            strata_fs::adapters::mount_watch::publish_for_isolated_test(Some(
                strata_fs::adapters::MountTable::parse(format!(
                    "10 1 8:1 / / rw - ext4 /dev/sda1 rw\n11 10 0:60 / {} rw - fuse.rclone remote: rw\n",
                    folder.display()
                )),
            ));
            let mounted = Some(Location::local(&folder));
            seed(
                &mut host,
                vec![vec![dev("drive", "Drive", mounted, None, EJV)]],
            );
            open_local(&mut host, &folder);
            let device = Some(ItemId::Device("drive".into()));
            let plugin = Some(ItemId::Custom {
                section: "you.shares:shares".into(),
                id: "share".into(),
            });
            assert_eq!(host.app().sidebar.current, device);

            for (collapsed, current) in [(false, &plugin), (true, &device), (false, &plugin)] {
                let sections = one_item_section(Shown { collapsed, ..SHOWN }, &uri, &[]);
                let marked = act(&mut host, move |app, tx| {
                    let sidebar = &mut app.sidebar;
                    sidebar.plugins.sync(sections, false, &mut sidebar.state);
                    super::redress(app, Some(tx));
                    app.sidebar.current.clone()
                });
                assert_eq!(&marked, current, "collapsed: {collapsed}");
            }
        },
    );
}

#[test]
fn dress_hides_claimed_shares_and_fuse_mounts_but_never_disks() {
    let ev: Events = Rc::new(RefCell::new(Vec::new()));
    let table = strata_fs::adapters::MountTable::parse(
        "\
10 1 8:1 / / rw - ext4 /dev/sda1 rw
11 10 8:17 / /mnt/usb rw - fuseblk /dev/sdb1 rw
12 10 0:60 / /home/alice/Drive rw - fuse.rclone remote: rw
",
    );
    let at = |id, path| dev(id, id, Some(Location::local(path)), None, EJV);
    let mut devices = super::Devices {
        seen: vec![
            vec![at("usb", "/mnt/usb")],
            vec![at("drive", "/home/alice/Drive")],
            vec![
                net_dev("ts-box", "sftp://alice@box.tail1.ts.net/", true, &ev),
                net_dev("nas", "smb://nas.local/share", true, &ev),
            ],
        ],
        ..Default::default()
    };
    let labels = HashMap::new();

    devices.dress(&labels, &table, |loc| {
        loc != &Location::uri("smb://nas.local/share")
    });
    let shown_ids: Vec<&str> = devices.shown().iter().map(|d| d.id.as_str()).collect();
    assert_eq!(shown_ids, vec!["usb", "nas"]);
    assert!(
        devices.shown()[1].divider_before,
        "remaining share in its group still gets its leading divider"
    );
    let row_ids: Vec<&str> = devices.rows().iter().map(|r| r.item.id()).collect();
    assert_eq!(row_ids, vec!["usb", "nas"]);
    let disconnectable: Vec<String> = devices
        .disconnectable_network_shares()
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    assert_eq!(disconnectable, vec!["ts-box", "nas"]);
    assert!(devices.menu_info("ts-box").is_some());

    devices.dress(&labels, &table, |_| false);
    let restored_ids: Vec<&str> = devices.shown().iter().map(|d| d.id.as_str()).collect();
    assert_eq!(restored_ids, vec!["usb", "drive", "ts-box", "nas"]);
}

#[test]
fn system_mounts_deduplicate_gio_drives_and_attach_usage_bars_across_all_mounted_drives() {
    let table = strata_fs::adapters::MountTable::parse(
        "\
10 1 0:28 /@ / rw - btrfs /dev/mapper/root rw,subvol=/@
11 10 0:29 /@home /home rw - btrfs /dev/mapper/root rw,subvol=/@home
12 10 259:1 / /boot rw - vfat /dev/nvme0n1p1 rw
13 10 254:1 / /mnt/data rw - ext4 /dev/mapper/vg-data rw
14 10 8:17 / /media/usb rw - vfat /dev/sdb1 rw
15 10 8:33 / /mnt/backup rw - ext4 /dev/sdc1 rw
16 10 254:2 / /mnt/lvm-gio rw - ext4 /dev/mapper/vg-lvm rw
17 10 254:2 / /mnt/lvm-bind rw - ext4 /dev/mapper/vg-lvm rw
",
    );
    let usb_seen = dev(
        "usb",
        "USB Drive",
        Some(Location::local("/media/usb")),
        None,
        EJV,
    );
    let mut backup_seen = dev(
        "backup",
        "Backup",
        Some(Location::local("/mnt/backup-gio")),
        None,
        EJV,
    );
    backup_seen.ids.unix_device = Some("/dev/sdc1".into());
    // GIO names this device `/dev/dm-99` where mountinfo says `/dev/mapper/vg-lvm`, so only
    // major:minor can match `/mnt/lvm-bind` to it.
    let mut lvm_seen = dev(
        "lvm",
        "LVM Volume",
        Some(Location::local("/mnt/lvm-gio")),
        None,
        EJV,
    );
    lvm_seen.ids.unix_device = Some("/dev/dm-99".into());
    let existing = vec![
        (
            DevicePlacement {
                home: DeviceHome::NoDrive,
                rank: 1,
                name: usb_seen.name.clone(),
                identity: Some(usb_seen.id.clone()),
            },
            usb_seen.clone(),
        ),
        (
            DevicePlacement {
                home: DeviceHome::NoDrive,
                rank: 1,
                name: backup_seen.name.clone(),
                identity: Some(backup_seen.id.clone()),
            },
            backup_seen,
        ),
        (
            DevicePlacement {
                home: DeviceHome::NoDrive,
                rank: 1,
                name: lvm_seen.name.clone(),
                identity: Some(lvm_seen.id.clone()),
            },
            lvm_seen,
        ),
    ];

    let (sys_rows, available) = system_mounts::rows(&table, &existing, &[]);
    assert_eq!(
        available.iter().map(|e| e.key.as_str()).collect::<Vec<_>>(),
        vec!["/", "/boot", "/mnt/data"]
    );
    let mut all_rows = existing.clone();
    all_rows.extend(sys_rows);
    let groups = finalize_rows(all_rows);
    assert_eq!(
        groups.len(),
        2,
        "system mounts group separately from GIO drives"
    );
    let sys_names: Vec<&str> = groups[0].iter().map(|s| s.name.as_str()).collect();
    assert_eq!(sys_names, vec!["Root", "boot", "data"]);

    // Stale probe completing for an inactive/unmounted path must not resurrect usage in cache.
    super::usage::clear_for_test();
    super::usage::simulate_stale_probe_for_test(
        std::path::Path::new("/mnt/unmounted"),
        false,
        50,
        100,
    );
    let ghost = dev(
        "ghost",
        "Ghost",
        Some(Location::local("/mnt/unmounted")),
        None,
        None,
    );
    assert_eq!(super::usage::usage_for_device(&ghost), None);

    hosted(
        MODULE,
        "system_mounts_deduplicate_gio_drives_and_attach_usage_bars_across_all_mounted_drives",
        |mut host| {
            let usb_for_list = usb_seen.clone();
            let table_for_list = table.clone();
            let _guard =
                install_test_listing_with_system(move |_local_only, show_system, hidden_system| {
                    let existing = vec![(
                        DevicePlacement {
                            home: DeviceHome::NoDrive,
                            rank: 1,
                            name: usb_for_list.name.clone(),
                            identity: Some(usb_for_list.id.clone()),
                        },
                        usb_for_list.clone(),
                    )];
                    let mut rows = existing.clone();
                    let available = if show_system {
                        let (sys, entries) =
                            system_mounts::rows(&table_for_list, &existing, hidden_system);
                        rows.extend(sys);
                        entries
                    } else {
                        Vec::new()
                    };
                    (finalize_rows(rows), available)
                });

            act(&mut host, |a, tx| super::refresh(a, Some(tx)));
            let names = |h: &Offscreen| -> Vec<String> {
                h.app()
                    .sidebar
                    .devices
                    .shown()
                    .iter()
                    .map(|d| d.label.clone())
                    .collect()
            };
            assert_eq!(names(&host), vec!["USB Drive"]);

            super::usage::record_for_test(std::path::Path::new("/"), 85_000, 100_000);
            super::usage::record_for_test(std::path::Path::new("/media/usb"), 40_000, 100_000);
            act(&mut host, |a, tx| {
                shell::saved(a).change(|s| s.sidebar_show_system_mounts = true);
                crate::sidebar::sync_preferences(a, tx);
            });
            assert_eq!(
                names(&host),
                vec!["Root", "backup", "boot", "data", "lvm-gio", "USB Drive"]
            );

            let shown = host.app().sidebar.devices.shown();
            assert_eq!(
                shown[0].usage,
                Some(strata_components::sidebar::DeviceUsage {
                    used: 85_000,
                    total: 100_000,
                })
            );
            assert!(shown[0].description.contains("free of"));
            let usb_row = shown.iter().find(|d| d.label == "USB Drive").unwrap();
            assert_eq!(
                usb_row.usage,
                Some(strata_components::sidebar::DeviceUsage {
                    used: 40_000,
                    total: 100_000,
                })
            );
            assert!(usb_row.description.contains("free of"));
            assert!(usb_row.divider_before);
            assert!(shown[0].release.is_none() && usb_row.release.is_some());
            let menu = |id: &str| {
                let info = host.app().sidebar.devices.menu_info(id).expect("menu");
                device_rows(&info, false)
            };
            assert_eq!(
                menu(&shown[0].id),
                vec![vec![OPEN_IN_TAB], vec![SET_LABEL, HIDE_DRIVE, PROPERTIES]]
            );
            assert!(
                !menu(&usb_row.id)
                    .iter()
                    .flatten()
                    .any(|row| *row == HIDE_DRIVE)
            );

            let boot_id = shown
                .iter()
                .find(|d| d.label == "boot")
                .expect("boot row")
                .id
                .clone();
            act(&mut host, move |a, tx| {
                super::hide_system_mount(a, &boot_id, tx);
            });
            assert!(!names(&host).iter().any(|n| n == "boot"));
            assert_eq!(
                shell::preferences(host.app()).sidebar_hidden_system_mounts,
                vec!["/boot".to_owned()]
            );
            assert!(
                crate::sidebar::available_system_mounts(host.app())
                    .iter()
                    .any(|e| e.key == "/boot")
            );

            act(&mut host, |a, tx| {
                shell::saved(a).change(|s| s.sidebar_hidden_system_mounts.clear());
                crate::sidebar::sync_preferences(a, tx);
            });
            assert!(names(&host).iter().any(|n| n == "boot"));

            act(&mut host, |a, tx| {
                shell::saved(a).change(|s| s.sidebar_show_system_mounts = false);
                crate::sidebar::sync_preferences(a, tx);
            });
            assert_eq!(names(&host), vec!["USB Drive"]);
            assert!(host.app().sidebar.devices.shown()[0].usage.is_some());
            super::usage::clear_for_test();
        },
    );
}
