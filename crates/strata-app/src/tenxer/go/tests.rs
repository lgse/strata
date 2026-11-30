// SPDX-License-Identifier: MIT

use std::{fs, path::Path};

use rune::{Key, KeyEvent, Mods, Tx};
use strata_core::model::Location;
use strata_desktop::keys::{
    self as key_catalog, Binding, Key as XkbKey, Map,
    bindings::{GO, PIN_NUMBERS},
};
use strata_fs::adapters::bookmarks;

use crate::{
    App,
    host::offscreen::Offscreen,
    shell,
    sidebar::PinState,
    tenxer::tests::{char_key, node_name, tap},
    test_support::{
        PATIENCE, hosted, send_key,
        view::{all, text},
    },
};

const MODULE: &str = "tenxer::go::tests";

fn open_subfolders_in_tenxer(host: &mut Offscreen, names: &[&str]) -> tempfile::TempDir {
    host.runtime().update(|app: &mut App, _: &mut Tx| {
        shell::saved(app).change(|settings| {
            settings.tenxer_mode = true;
            settings.single_click_previews = false;
        });
        shell::live_keys(app).follow(shell::preferences(app));
    });
    while host.turn() {}

    let root = tempfile::tempdir().expect("temp folder");
    for name in names {
        fs::create_dir(root.path().join(name)).expect("subfolder");
    }
    host.app().open(Location::local(root.path()));
    assert!(host.run_until(PATIENCE, |h| {
        h.app()
            .browser()
            .column_entry_counts(0)
            .is_some_and(|counts| counts.total == names.len())
    }));
    while host.turn() {}
    focus_entry(host, names[0]);
    root
}

fn focus_entry(host: &mut Offscreen, name: &str) {
    assert!(
        host.app()
            .browser()
            .select_entries_by_name_at(0, &[name.to_owned()]),
        "selected {name}"
    );
    host.runtime().update(|app: &mut App, tx: &mut Tx| {
        let view = shell::view_focus(app).expect("shown view").to_owned();
        tx.focus(view, true);
    });
    while host.turn() {}
}

fn has_error_dialog(host: &Offscreen, title: &str) -> bool {
    let tree = host.tree();
    !all(&tree, &|node| text(node, "name") == title).is_empty()
}

fn pin_with_chord(host: &mut Offscreen, folder: &Path, expected_flash: &str) {
    let loc = Location::local(folder);
    tap(host, char_key("g"), Mods::default());
    tap(host, char_key("+"), Mods::default());
    assert!(
        host.run_until(PATIENCE, |h| {
            h.app().sidebar.pin_state(&loc) == PinState::Pinned
                && node_name(h, "footer-flash").as_deref() == Some(expected_flash)
        }),
        "expected pin flash {expected_flash:?}, got {:?}",
        node_name(host, "footer-flash")
    );
    while host.turn() {}
}

#[test]
fn go_unpin_flashes_only_after_async_save_succeeds_and_never_on_error() {
    hosted(
        MODULE,
        "go_unpin_flashes_only_after_async_save_succeeds_and_never_on_error",
        |mut host| {
            let root = open_subfolders_in_tenxer(&mut host, &["project"]);
            let project = root.path().join("project");
            let project_loc = Location::local(&project);

            pin_with_chord(&mut host, &project, "Pinned “project” as g 1");

            // Replace bookmarks file with a directory so bookmarks::update fails with EISDIR.
            let bookmarks_path = bookmarks::pinned_places_path();
            let saved_bookmarks = fs::read(&bookmarks_path).expect("saved bookmarks");
            fs::remove_file(&bookmarks_path).expect("remove bookmarks file");
            fs::create_dir(&bookmarks_path).expect("blocking bookmarks directory");

            host.runtime().update(|app: &mut App, _| {
                app.tenxer.flash.clear();
            });
            while host.turn() {}

            tap(&mut host, char_key("g"), Mods::default());
            send_key(
                &mut host,
                KeyEvent {
                    key: char_key("-"),
                    mods: Mods::default(),
                },
            );
            assert_eq!(
                host.app().tenxer.flash.text(),
                None,
                "g - must not flash Unpinned optimistically before bookmarks::update completes"
            );

            assert!(
                host.run_until(PATIENCE, |h| {
                    has_error_dialog(h, "Unable to update pinned folders")
                }),
                "failed unpin must show Unable to update pinned folders dialog"
            );
            while host.turn() {}
            assert_eq!(
                host.app().tenxer.flash.text(),
                None,
                "failed g - must never flash Unpinned"
            );
            assert_eq!(node_name(&host, "footer-flash"), None);
            assert_eq!(
                host.app().sidebar.pin_state(&project_loc),
                PinState::Pinned,
                "failed unpin must keep the folder pinned"
            );

            // Dismiss error dialog, restore the bookmarks file, and verify g - flashes only after Ok.
            tap(&mut host, Key::Escape, Mods::default());
            fs::remove_dir(&bookmarks_path).expect("remove blocking directory");
            fs::write(&bookmarks_path, saved_bookmarks).expect("restore bookmarks file");
            focus_entry(&mut host, "project");

            tap(&mut host, char_key("g"), Mods::default());
            send_key(
                &mut host,
                KeyEvent {
                    key: char_key("-"),
                    mods: Mods::default(),
                },
            );
            assert_eq!(
                host.app().tenxer.flash.text(),
                None,
                "g - must defer Unpinned flash until async bookmarks::update returns Ok"
            );
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().sidebar.pin_state(&project_loc) == PinState::Available
                        && node_name(h, "footer-flash").as_deref() == Some("Unpinned “project”")
                }),
                "successful g - must remove the pin and flash Unpinned; flash={:?}",
                node_name(&host, "footer-flash")
            );
        },
    );
}

#[test]
fn pinned_feedback_omits_key_hint_when_go_is_unbound_and_includes_bound_label() {
    hosted(
        MODULE,
        "pinned_feedback_omits_key_hint_when_go_is_unbound_and_includes_bound_label",
        |mut host| {
            let root = open_subfolders_in_tenxer(&mut host, &["alpha", "beta"]);
            let alpha = root.path().join("alpha");
            let beta = root.path().join("beta");
            let alpha_loc = Location::local(&alpha);
            let beta_loc = Location::local(&beta);

            // Default bound GO produces "Pinned “alpha” as g 1".
            pin_with_chord(&mut host, &alpha, "Pinned “alpha” as g 1");
            assert_eq!(
                super::pinned_feedback(host.app(), &alpha_loc, "alpha"),
                "Pinned “alpha” as g 1"
            );

            // Rebinding GO updates the bound label shown by pinned_feedback.
            host.runtime().update(|app: &mut App, _| {
                shell::saved(app).change(|settings| {
                    settings
                        .keymap
                        .set_bindings(Map::Tenxer, GO, vec![Binding::alt(XkbKey::g)]);
                });
                shell::live_keys(app).follow(shell::preferences(app));
            });
            while host.turn() {}
            let rebound_keys = key_catalog::digit_label(PIN_NUMBERS, 1);
            assert!(!rebound_keys.is_empty());
            assert_eq!(
                super::pinned_feedback(host.app(), &alpha_loc, "alpha"),
                format!("Pinned “alpha” as {rebound_keys}")
            );

            // Unbinding GO clears PIN_NUMBERS's digit label; pinned_feedback and save_pin
            // must fall back to plain "Pinned “Name”" without trailing " as ".
            host.runtime().update(|app: &mut App, _| {
                shell::saved(app).change(|settings| {
                    settings.keymap.set_bindings(Map::Tenxer, GO, Vec::new());
                });
                shell::live_keys(app).follow(shell::preferences(app));
                app.tenxer.flash.clear();
            });
            while host.turn() {}
            assert_eq!(key_catalog::digit_label(PIN_NUMBERS, 1), "");
            assert_eq!(
                super::pinned_feedback(host.app(), &alpha_loc, "alpha"),
                "Pinned “alpha”"
            );

            focus_entry(&mut host, "beta");
            host.runtime().update(|app: &mut App, tx: &mut Tx| {
                super::change_pin(app, true, tx);
            });
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().sidebar.pin_state(&beta_loc) == PinState::Pinned
                        && node_name(h, "footer-flash").as_deref() == Some("Pinned “beta”")
                }),
                "pinning with unbound GO must flash plain Pinned without trailing 'as '; got {:?}",
                node_name(&host, "footer-flash")
            );
        },
    );
}
