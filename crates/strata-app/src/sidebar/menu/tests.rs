// SPDX-License-Identifier: MIT

use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

use rune::{Key, Mods};
use serde_json::Value;
use strata_core::model::Location;
use strata_fs::adapters::bookmarks;

use super::super::devices::{DeviceMenuInfo, MediaRelease, seed_menu_devices_for_test};
use crate::{
    App,
    chooser::source::ChooserFileSource,
    host::offscreen::Offscreen,
    portal::{ChooserKind, ChooserRequest},
    startup::{self, UiThread},
    test_support::{
        PATIENCE, fixture, hosted_after, in_own_process,
        view::{all, idle, press, text},
    },
};

const MODULE: &str = "sidebar::menu::tests";

fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").expect("the test's home"))
}

fn seed_pin(path: &Path, name: &str) {
    std::fs::create_dir_all(path).expect("a pinned folder");
    let file = bookmarks::pinned_places_path();
    std::fs::create_dir_all(file.parent().expect("gtk-3.0")).expect("bookmarks dir");
    let contents = format!("file://{} {name}\n", path.display());
    std::fs::write(file, contents).expect("bookmarks file");
}

fn keyed<'a>(tree: &'a Value, key: &str) -> Option<&'a Value> {
    all(tree, &|node| node["key"] == key).into_iter().next()
}

fn wait_for_key(host: &mut Offscreen, key: &str) {
    let reached = host.run_until(PATIENCE, |host| keyed(&host.tree(), key).is_some());
    assert!(reached, "waited for sidebar element {key}");
}

fn right_click(host: &mut Offscreen, key: &str) {
    wait_for_key(host, key);
    let elements = host.runtime().elements();
    let row = elements
        .iter()
        .find(|element| !element.exiting && element.key.as_deref() == Some(key))
        .expect("mounted sidebar row");
    let [x, y, w, h] = row.visible;
    let (x, y) = (x + w / 2.0, y + h / 2.0);
    host.runtime().pointer_move(x, y);
    host.runtime().secondary_down(x, y);
    host.turn();
    host.runtime().secondary_up(x, y);
    idle(host);
}

fn menu_names(host: &Offscreen) -> Vec<String> {
    let tree = host.tree();
    all(&tree, &|node| {
        text(node, "role").starts_with("menu-item") && text(node, "key").starts_with("sidebar-menu")
    })
    .iter()
    .map(|row| text(row, "name"))
    .collect()
}

fn assert_menu(host: &mut Offscreen, expected: &[&str], sections: usize, context: &str) {
    let reached = host.run_until(PATIENCE, |host| menu_names(host) == expected);
    assert!(
        reached,
        "{context}: expected {expected:?}, got {:?}",
        menu_names(host)
    );
    let model = host
        .app()
        .sidebar
        .menu
        .model()
        .expect("sidebar menu is open");
    assert_eq!(
        model.sections.len(),
        sections,
        "{context}: unexpected section count (separators)"
    );
    assert!(
        model.sections.iter().all(|s| !s.items.is_empty()),
        "{context}: menu must not contain empty sections"
    );
}

fn dismiss_menu(host: &mut Offscreen) {
    press(host, Key::Escape, Mods::default());
    idle(host);
    assert!(
        !host.app().sidebar.menu.is_open(),
        "Escape closes the open sidebar menu"
    );
}

fn seed_test_devices(host: &mut Offscreen) {
    let usb_root = home().join("media-usb");
    let bare_root = home().join("media-bare");
    std::fs::create_dir_all(&usb_root).expect("usb mount");
    std::fs::create_dir_all(&bare_root).expect("bare mount");
    host.runtime().update(move |app: &mut App, _| {
        seed_menu_devices_for_test(
            app,
            vec![
                (
                    "USB Drive",
                    DeviceMenuInfo {
                        id: "usb".into(),
                        root: Some(Location::local(&usb_root)),
                        lock: None,
                        release: Some(MediaRelease::UnmountMount),
                        can_mount: false,
                        can_format: false,
                        can_label: false,
                        has_properties: true,
                        network: false,
                        can_disconnect: false,
                        pending: false,
                    },
                ),
                (
                    "Read-only Mount",
                    DeviceMenuInfo {
                        id: "bare".into(),
                        root: Some(Location::local(&bare_root)),
                        lock: None,
                        release: None,
                        can_mount: false,
                        can_format: false,
                        can_label: false,
                        has_properties: false,
                        network: false,
                        can_disconnect: false,
                        pending: false,
                    },
                ),
            ],
        );
    });
    idle(host);
}

fn run_chooser(name: &str, prepare: impl FnOnce(), body: impl FnOnce(Offscreen)) {
    in_own_process(&format!("{MODULE}::{name}"), &[], || {
        let config_file = strata_core::storage::config_directory().join("settings.toml");
        std::fs::create_dir_all(config_file.parent().expect("config dir")).expect("dir");
        std::fs::write(
            config_file,
            "mode = \"theme\"\ntheme = \"azure-glow\"\nbrowser_mode = \"list\"\n",
        )
        .expect("settings");
        prepare();
        let settings = startup::load_settings();
        let ui = UiThread::claim().expect("UI thread");
        let folder = fixture();
        let initial = folder.path().to_path_buf();
        let request = ChooserRequest {
            token: "sidebar-menu-chooser-test".into(),
            title: "Choose".into(),
            accept_label: "Accept".into(),
            modal: true,
            parent: None,
            parent_size_hint: None,
            initial_directory: initial.clone(),
            kind: ChooserKind::Open {
                multiple: false,
                directory: false,
            },
            filters: Vec::new(),
            current_filter: None,
            choices: Vec::new(),
        };
        let app = App::new_chooser(
            &ui,
            settings,
            (
                request,
                ChooserFileSource::new(None),
                None,
                Box::new(|_| {}),
            ),
        );
        let mut host = Offscreen::from_app(ui, app, (1200.0, 800.0));
        host.app().open(Location::local(&initial));
        let listed = host.run_until(PATIENCE, |host| {
            host.app().browser().column_entry_counts(0).is_some()
        });
        assert!(listed, "initial chooser listing");
        idle(&mut host);
        body(host);
    });
}

#[test]
fn browser_sidebar_menus_offer_open_in_new_tab_across_places_trash_pins_and_devices() {
    hosted_after(
        MODULE,
        "browser_sidebar_menus_offer_open_in_new_tab_across_places_trash_pins_and_devices",
        || {
            seed_pin(&home().join("work"), "Work");
            let trash = home().join("seeded-trash");
            std::fs::create_dir_all(&trash).expect("trash dir");
            crate::trash::empty::use_test_root(&trash);
        },
        |mut host| {
            seed_test_devices(&mut host);

            right_click(&mut host, "sidebar-place-home");
            assert_menu(
                &mut host,
                &["Open in New Tab", "Unpin", "Customize…", "Properties"],
                2,
                "browser Home menu",
            );
            dismiss_menu(&mut host);

            right_click(&mut host, "sidebar-place-trash");
            assert_menu(
                &mut host,
                &["Open in New Tab", "Unpin", "Properties"],
                2,
                "browser empty Trash menu",
            );
            std::fs::write(home().join("seeded-trash/item.txt"), "x").expect("trash item");
            assert_menu(
                &mut host,
                &["Open in New Tab", "Unpin", "Properties", "Empty Trash…"],
                3,
                "browser non-empty Trash menu",
            );
            dismiss_menu(&mut host);

            right_click(
                &mut host,
                &crate::sidebar::pin_key(&Location::local(home().join("work"))),
            );
            assert_menu(
                &mut host,
                &["Open in New Tab", "Unpin", "Customize…", "Properties"],
                2,
                "browser pin menu",
            );
            dismiss_menu(&mut host);

            right_click(&mut host, "sidebar-device-usb");
            assert_menu(
                &mut host,
                &["Open in New Tab", "Unmount", "Properties"],
                2,
                "browser mounted device menu",
            );
            dismiss_menu(&mut host);

            right_click(&mut host, "sidebar-device-bare");
            assert_menu(
                &mut host,
                &["Open in New Tab"],
                1,
                "browser mounted device with only Open in New Tab",
            );
            dismiss_menu(&mut host);
        },
    );
}

#[test]
fn chooser_sidebar_menus_omit_open_in_new_tab_without_stray_separators_or_empty_menus() {
    run_chooser(
        "chooser_sidebar_menus_omit_open_in_new_tab_without_stray_separators_or_empty_menus",
        || {
            seed_pin(&home().join("work"), "Work");
        },
        |mut host| {
            assert!(host.app().browser().is_chooser_mode());
            seed_test_devices(&mut host);

            right_click(&mut host, "sidebar-place-home");
            assert_menu(
                &mut host,
                &["Unpin", "Customize…", "Properties"],
                1,
                "chooser Home menu",
            );
            dismiss_menu(&mut host);

            right_click(
                &mut host,
                &crate::sidebar::pin_key(&Location::local(home().join("work"))),
            );
            assert_menu(
                &mut host,
                &["Unpin", "Customize…", "Properties"],
                1,
                "chooser pin menu",
            );
            dismiss_menu(&mut host);

            right_click(&mut host, "sidebar-device-usb");
            assert_menu(
                &mut host,
                &["Unmount", "Properties"],
                1,
                "chooser mounted device menu",
            );
            dismiss_menu(&mut host);

            // A mounted device with no other actions must not open an empty menu in chooser mode.
            right_click(&mut host, "sidebar-device-bare");
            assert!(
                !host.app().sidebar.menu.is_open(),
                "chooser must not open an empty menu on a device with no actions"
            );
            assert!(
                menu_names(&host).is_empty(),
                "no menu items rendered when menu is suppressed"
            );
        },
    );
}

struct RestorePermissions(PathBuf);

impl Drop for RestorePermissions {
    fn drop(&mut self) {
        let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o755));
    }
}

fn click_key(host: &mut Offscreen, key: &str) {
    wait_for_key(host, key);
    let elements = host.runtime().elements();
    let row = elements
        .iter()
        .find(|element| !element.exiting && element.key.as_deref() == Some(key))
        .expect("mounted element");
    let [x, y, w, h] = row.visible;
    let (x, y) = (x + w / 2.0, y + h / 2.0);
    host.runtime().pointer_move(x, y);
    host.runtime().pointer_down(x, y);
    host.turn();
    host.runtime().pointer_up(x, y);
    idle(host);
}

#[test]
fn unpin_shows_error_dialog_and_preserves_pins_when_bookmarks_cannot_be_saved() {
    hosted_after(
        MODULE,
        "unpin_shows_error_dialog_and_preserves_pins_when_bookmarks_cannot_be_saved",
        || {
            let work = home().join("work");
            let notes = home().join("notes");
            std::fs::create_dir_all(&work).expect("work folder");
            std::fs::create_dir_all(&notes).expect("notes folder");
            let file = bookmarks::pinned_places_path();
            std::fs::create_dir_all(file.parent().expect("gtk-3.0")).expect("bookmarks dir");
            let contents = format!(
                "file://{} Work\nfile://{} Notes\n",
                work.display(),
                notes.display()
            );
            std::fs::write(file, contents).expect("bookmarks file");
        },
        |mut host| {
            let work_key = crate::sidebar::pin_key(&Location::local(home().join("work")));
            let notes_key = crate::sidebar::pin_key(&Location::local(home().join("notes")));
            wait_for_key(&mut host, &work_key);
            wait_for_key(&mut host, &notes_key);

            let file = bookmarks::pinned_places_path();
            let original = std::fs::read_to_string(&file).expect("seeded bookmarks");
            let dir = file.parent().expect("gtk-3.0").to_path_buf();
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555))
                .expect("read-only gtk-3.0");
            let _restore = RestorePermissions(dir);

            right_click(&mut host, &work_key);
            assert_menu(
                &mut host,
                &["Open in New Tab", "Unpin", "Customize…", "Properties"],
                2,
                "browser pin menu",
            );
            let unpin_key = all(&host.tree(), &|node| {
                text(node, "role").starts_with("menu-item") && text(node, "name") == "Unpin"
            })
            .into_iter()
            .next()
            .map(|node| text(node, "key"))
            .expect("Unpin menu item");
            click_key(&mut host, &unpin_key);

            let dialog_shown = host.run_until(PATIENCE, |host| {
                let tree = host.tree();
                !all(&tree, &|node| {
                    text(node, "role") == "dialog"
                        && text(node, "name") == "Unable to update pinned folders"
                })
                .is_empty()
            });
            assert!(
                dialog_shown,
                "Unpin must show Unable to update pinned folders error dialog on save failure"
            );
            let shown_pins: Vec<&str> = host
                .app()
                .sidebar
                .pins
                .iter()
                .map(|(_, name)| name.as_str())
                .collect();
            assert_eq!(
                shown_pins,
                ["Work", "Notes"],
                "displayed pins must stay unchanged when Unpin fails to save"
            );
            assert_eq!(
                std::fs::read_to_string(&file).expect("bookmarks still readable"),
                original
            );
        },
    );
}

#[test]
fn removing_or_renumbering_pinned_row_with_open_menu_preserves_live_focus() {
    hosted_after(
        MODULE,
        "removing_or_renumbering_pinned_row_with_open_menu_preserves_live_focus",
        || {
            let work = home().join("work");
            let notes = home().join("notes");
            std::fs::create_dir_all(&work).expect("work folder");
            std::fs::create_dir_all(&notes).expect("notes folder");
            let file = bookmarks::pinned_places_path();
            std::fs::create_dir_all(file.parent().expect("gtk-3.0")).expect("bookmarks dir");
            let contents = format!(
                "file://{} Work\nfile://{} Notes\n",
                work.display(),
                notes.display()
            );
            std::fs::write(file, contents).expect("bookmarks file");
        },
        |mut host| {
            let notes_key = crate::sidebar::pin_key(&Location::local(home().join("notes")));
            wait_for_key(&mut host, &notes_key);

            // Open menu on Notes, then externally remove Work so Notes moves to index 0.
            // The menu stays open, and pressing Escape returns focus to Notes's stable key.
            right_click(&mut host, &notes_key);
            assert!(host.app().sidebar.menu.is_open());
            let notes_only = format!("file://{} Notes\n", home().join("notes").display());
            glib::MainContext::default().spawn_local(async move {
                bookmarks::update(move |_| Some(notes_only.clone().into_bytes()))
                    .await
                    .expect("bookmarks updated");
            });
            assert!(host.run_until(PATIENCE, |h| h.app().sidebar.pins.len() == 1));
            assert!(host.app().sidebar.menu.is_open());
            dismiss_menu(&mut host);
            let mut focused = None;
            host.runtime()
                .update(|_, tx| focused = tx.focused().map(str::to_owned));
            assert_eq!(focused.as_deref(), Some(notes_key.as_str()));

            // Open menu on Notes, then externally remove Notes: stale menu closes with live focus.
            right_click(&mut host, &notes_key);
            assert!(host.app().sidebar.menu.is_open());
            glib::MainContext::default().spawn_local(async move {
                bookmarks::update(|_| Some(Vec::new()))
                    .await
                    .expect("bookmarks cleared");
            });
            assert!(host.run_until(PATIENCE, |h| h.app().sidebar.pins.is_empty()));
            assert!(!host.app().sidebar.menu.is_open());
            let mut after_remove = None;
            host.runtime()
                .update(|_, tx| after_remove = tx.focused().map(str::to_owned));
            assert!(
                after_remove.is_some(),
                "closing a stale pin menu must keep focus on a live element"
            );
        },
    );
}
