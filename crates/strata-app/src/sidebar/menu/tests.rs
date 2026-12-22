// SPDX-License-Identifier: MIT

use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

use rune::{Key, Mods};
use strata_core::model::Location;
use strata_fs::adapters::bookmarks;

use super::super::{
    devices::{DeviceMenuInfo, MediaRelease, seed_menu_devices_for_test},
    tests::{bm_file, click_key, home, menu_names, new_chooser, pin_line, seed_pins, wait_key},
};
use crate::{
    App,
    host::offscreen::Offscreen,
    startup::{self, UiThread},
    test_support::{
        PATIENCE, fixture, hosted_after, in_own_process,
        view::{all, idle, press, text},
    },
};

const MODULE: &str = "sidebar::menu::tests";

fn check_menu(host: &mut Offscreen, key: &str, expected: &[&str], sections: usize) {
    click_key(host, key, true);
    assert!(
        host.run_until(PATIENCE, |h| menu_names(h) == expected),
        "{key}: {:?}",
        menu_names(host)
    );
    let m = host.app().sidebar.menu.model().unwrap();
    assert!(m.sections.len() == sections && m.sections.iter().all(|s| !s.items.is_empty()));
    press(host, Key::Escape, Mods::default());
    assert!(!host.app().sidebar.menu.is_open());
}

fn seed_devices(host: &mut Offscreen) {
    let (usb, bare) = (home().join("media-usb"), home().join("media-bare"));
    std::fs::create_dir_all(&usb).unwrap();
    std::fs::create_dir_all(&bare).unwrap();
    let info = |id: &str, r: &Path, release, has_properties| DeviceMenuInfo {
        id: id.into(),
        root: Some(Location::local(r)),
        lock: None,
        release,
        can_mount: false,
        can_format: false,
        can_label: false,
        can_hide: false,
        has_properties,
        network: false,
        can_disconnect: false,
        pending: false,
    };
    host.runtime().update(move |a: &mut App, _| {
        seed_menu_devices_for_test(
            a,
            vec![
                (
                    "USB",
                    info("usb", &usb, Some(MediaRelease::UnmountMount), true),
                ),
                ("Bare", info("bare", &bare, None, false)),
            ],
        );
    });
    idle(host);
}

#[test]
fn browser_menus_live_trash_unpin_error_and_relist_focus_recovery() {
    struct Restore(PathBuf);
    impl Drop for Restore {
        fn drop(&mut self) {
            let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o755));
        }
    }

    hosted_after(
        MODULE,
        "browser_menus_live_trash_unpin_error_and_relist_focus_recovery",
        || {
            for n in ["work", "notes"] {
                std::fs::create_dir_all(home().join(n)).unwrap();
            }
            seed_pins(&format!(
                "{}{}",
                pin_line(&home().join("work"), "Work"),
                pin_line(&home().join("notes"), "Notes")
            ));
            let trash = home().join("seeded-trash");
            std::fs::create_dir_all(&trash).unwrap();
            crate::trash::empty::use_test_root(&trash);
        },
        |mut host| {
            seed_devices(&mut host);
            let wk = crate::sidebar::pin_key(&Location::local(home().join("work")));
            let nk = crate::sidebar::pin_key(&Location::local(home().join("notes")));

            check_menu(
                &mut host,
                "sidebar-place-home",
                &["Open in New Tab", "Unpin", "Customize…", "Properties"],
                2,
            );
            check_menu(
                &mut host,
                "sidebar-device-usb",
                &["Open in New Tab", "Unmount", "Properties"],
                2,
            );
            check_menu(&mut host, "sidebar-device-bare", &["Open in New Tab"], 1);

            // Empty Trash gains Empty Trash… live once trash becomes non-empty.
            click_key(&mut host, "sidebar-place-trash", true);
            assert!(host.run_until(PATIENCE, |h| menu_names(h)
                == ["Open in New Tab", "Unpin", "Properties"]));
            std::fs::write(home().join("seeded-trash/item.txt"), "x").unwrap();
            assert!(host.run_until(PATIENCE, |h| menu_names(h)
                == ["Open in New Tab", "Unpin", "Properties", "Empty Trash…"]));
            press(&mut host, Key::Escape, Mods::default());

            // Read-only bookmarks dir shows error dialog on Unpin and preserves pins.
            let dir = bm_file().parent().unwrap().to_path_buf();
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
            let restore = Restore(dir);
            click_key(&mut host, &wk, true);
            click_key(&mut host, "sidebar-menu-item-unpin", false);
            assert!(host.run_until(PATIENCE, |h| {
                !all(&h.tree(), &|n| {
                    text(n, "role") == "dialog"
                        && text(n, "name") == "Unable to update pinned folders"
                })
                .is_empty()
            }));
            press(&mut host, Key::Escape, Mods::default());
            assert_eq!(host.app().sidebar.pins.len(), 2);
            drop(restore);

            // External pin removal renumbering Notes keeps menu open & restores focus; removing Notes closes menu with live focus.
            click_key(&mut host, &nk, true);
            let only = pin_line(&home().join("notes"), "Notes");
            glib::MainContext::default().spawn_local(async move {
                bookmarks::update(move |_| Some(only.clone().into_bytes()))
                    .await
                    .unwrap();
            });
            assert!(
                host.run_until(PATIENCE, |h| h.app().sidebar.pins.len() == 1)
                    && host.app().sidebar.menu.is_open()
            );
            press(&mut host, Key::Escape, Mods::default());
            let mut focused = None;
            host.runtime()
                .update(|_, tx| focused = tx.focused().map(str::to_owned));
            assert_eq!(focused.as_deref(), Some(nk.as_str()));

            click_key(&mut host, &nk, true);
            glib::MainContext::default().spawn_local(async move {
                bookmarks::update(|_| Some(Vec::new())).await.unwrap();
            });
            assert!(host.run_until(PATIENCE, |h| h.app().sidebar.pins.is_empty()
                && !h.app().sidebar.menu.is_open()));
            host.runtime()
                .update(|_, tx| focused = tx.focused().map(str::to_owned));
            assert!(focused.is_some());
        },
    );
}

#[test]
fn chooser_sidebar_menus_omit_open_in_new_tab_and_suppress_empty_menus() {
    in_own_process(
        &format!("{MODULE}::chooser_sidebar_menus_omit_open_in_new_tab_and_suppress_empty_menus"),
        &[],
        || {
            std::fs::create_dir_all(home().join("work")).unwrap();
            seed_pins(&pin_line(&home().join("work"), "Work"));
            let folder = fixture();
            let mut host = new_chooser(
                UiThread::claim().unwrap(),
                startup::load_settings(),
                folder.path(),
                (1200.0, 800.0),
                Box::new(|_| {}),
            );
            seed_devices(&mut host);
            let wk = crate::sidebar::pin_key(&Location::local(home().join("work")));
            wait_key(&mut host, &wk);
            check_menu(
                &mut host,
                &wk,
                &[
                    "Rename…",
                    "Unpin",
                    "Customize…",
                    "Properties",
                    "Move to Section",
                ],
                2,
            );
            check_menu(
                &mut host,
                "sidebar-device-usb",
                &["Unmount", "Properties"],
                1,
            );
            click_key(&mut host, "sidebar-device-bare", true);
            assert!(!host.app().sidebar.menu.is_open() && menu_names(&host).is_empty());
        },
    );
}
