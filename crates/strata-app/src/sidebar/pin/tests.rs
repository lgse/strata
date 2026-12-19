// SPDX-License-Identifier: MIT

use std::{os::unix::fs::PermissionsExt, path::Path, time::Duration};

use rune::{Key, Mods, Tx};
use strata_components::{collection::element::row_key, contract::Rect};
use strata_core::model::Location;
use strata_fs::adapters::bookmarks;

use super::super::tests::{bm_file, click_key, home, new_chooser, open_local, seed_pins, wait_key};
use crate::{
    App,
    commands::{self, On, Outcome},
    host::offscreen::Offscreen,
    menus::{self, Request},
    shell,
    startup::{self, UiThread},
    test_support::{
        PATIENCE, fixture, hosted_after, in_own_process,
        view::{all, idle, press, text},
    },
};

const MODULE: &str = "sidebar::pin::tests";
const SETTLE: Duration = Duration::from_millis(200);

fn pin_names(host: &Offscreen) -> Vec<String> {
    all(&host.tree(), &|n| {
        n["role"] == "button" && text(n, "key").starts_with("sidebar-pin-")
    })
    .iter()
    .map(|r| text(r, "name"))
    .collect()
}
fn focus_entry(host: &mut Offscreen, name: &str) {
    assert!(
        host.app()
            .browser()
            .select_entries_by_name_at(0, &[name.to_owned()])
    );
    host.runtime().update(|a: &mut App, tx: &mut Tx| {
        tx.focus(shell::view_focus(a).unwrap().to_owned(), true)
    });
    idle(host);
}
fn pin_menu_enabled(host: &mut Offscreen, folder: &Path, name: &str) -> Option<bool> {
    let req = Request {
        depth: 0,
        entry: Some(shell::id_of(
            host.app(),
            &Location::local(folder.join(name)),
        )),
        anchor: Rect::new(20.0, 20.0, 0.0, 0.0),
    };
    host.runtime()
        .update(move |a: &mut App, tx: &mut Tx| menus::open(a, req, tx));
    idle(host);
    let enabled = host
        .app()
        .menu
        .state
        .model()?
        .sections
        .iter()
        .flat_map(|s| &s.items)
        .find(|i| i.label == "Pin to sidebar")
        .map(|i| i.enabled);
    press(host, Key::Escape, Mods::default());
    enabled
}
fn write_settings(contents: &str) {
    let f = strata_core::storage::config_directory().join("settings.toml");
    std::fs::create_dir_all(f.parent().unwrap()).unwrap();
    std::fs::write(f, contents).unwrap();
}

#[test]
fn unreadable_bookmarks_keep_pin_aliases() {
    hosted_after(
        MODULE,
        "unreadable_bookmarks_keep_pin_aliases",
        || {
            write_settings("[pin_aliases]\n\"file:///srv/work\" = \"Projects\"\n");
            std::fs::create_dir_all(bm_file()).unwrap();
        },
        |mut host| {
            wait_key(&mut host, "sidebar-place-home");
            assert_eq!(
                shell::preferences(host.app()).pin_aliases["file:///srv/work"],
                "Projects"
            );
        },
    );
}

#[test]
fn pin_context_menu_shortcuts_gating_and_tenxer_rebind() {
    hosted_after(
        MODULE,
        "pin_context_menu_shortcuts_gating_and_tenxer_rebind",
        || write_settings("type_to_search = false\n[keymap.tenxer]\npin = [\"<Alt>p\"]\n"),
        |mut host| {
            let folder = fixture();
            open_local(&mut host, folder.path());
            wait_key(&mut host, "sidebar-place-home");
            let read_bm = || std::fs::read_to_string(bm_file()).unwrap_or_default();

            let archive_id =
                shell::id_of(host.app(), &Location::local(folder.path().join("archive")));
            click_key(&mut host, &row_key(archive_id), true);
            click_key(&mut host, "menu-item-pin", false);
            assert!(host.run_until(PATIENCE, |h| pin_names(h) == ["archive"]
                && read_bm().contains("archive")));
            assert_eq!(
                pin_menu_enabled(&mut host, folder.path(), "archive"),
                Some(false)
            );

            let ak = crate::sidebar::pin_key(&Location::local(folder.path().join("archive")));
            click_key(&mut host, &ak, true);
            click_key(&mut host, "sidebar-menu-item-unpin", false);
            assert!(host.run_until(PATIENCE, |h| pin_names(h).is_empty()));
            assert_eq!(
                pin_menu_enabled(&mut host, folder.path(), "archive"),
                Some(true)
            );

            // Plain p ignores files, Shift+p, duplicates, standard/trash places, and sidebar focus.
            focus_entry(&mut host, "readme.md");
            press(&mut host, Key::Text("p".into()), Mods::default());
            focus_entry(&mut host, "archive");
            press(
                &mut host,
                Key::Text("P".into()),
                Mods {
                    shift: true,
                    ..Mods::default()
                },
            );
            host.run_until(SETTLE, |_| false);
            assert!(pin_names(&host).is_empty());

            press(&mut host, Key::Text("p".into()), Mods::default());
            assert!(host.run_until(PATIENCE, |h| pin_names(h) == ["archive"]));
            let (hloc, tloc) = (Location::local(home()), Location::uri("trash:///archive"));
            host.runtime().update(move |a, tx| {
                commands::run(a, "pin", On::Place(hloc), tx);
                commands::run(a, "pin", On::Place(tloc), tx);
            });
            focus_entry(&mut host, "documents");
            host.runtime()
                .update(|_, tx| tx.focus("sidebar-place-home", true));
            idle(&mut host);
            press(&mut host, Key::Text("p".into()), Mods::default());
            host.run_until(SETTLE, |_| false);
            assert!(
                pin_names(&host) == ["archive"]
                    && bookmarks::parse_pinned_places(read_bm().as_bytes()).len() == 1
            );

            // Type-to-search routes plain p to filter; 10xer keeps plain p unbound while Alt+p pins.
            host.runtime().update(|a, _| {
                shell::saved(a).change(|s| s.type_to_search = true);
                shell::live_keys(a).follow(shell::preferences(a));
            });
            idle(&mut host);
            focus_entry(&mut host, "pictures");
            press(&mut host, Key::Text("p".into()), Mods::default());
            assert!(crate::filter::is_open(host.app()));
            press(&mut host, Key::Escape, Mods::default());

            host.runtime().update(|a, _| {
                shell::saved(a).change(|s| s.tenxer_mode = true);
                shell::live_keys(a).follow(shell::preferences(a));
            });
            idle(&mut host);
            focus_entry(&mut host, "documents");
            press(&mut host, Key::Text("p".into()), Mods::default());
            host.run_until(SETTLE, |_| false);
            assert_eq!(pin_names(&host), ["archive"]);
            press(
                &mut host,
                Key::Text("p".into()),
                Mods {
                    alt: true,
                    ..Mods::default()
                },
            );
            assert!(host.run_until(PATIENCE, |h| pin_names(h) == ["archive", "documents"]));
        },
    );
}

#[test]
fn pin_propagates_across_windows_respects_chooser_and_reports_save_error() {
    in_own_process(
        &format!("{MODULE}::pin_propagates_across_windows_respects_chooser_and_reports_save_error"),
        &[],
        || {
            write_settings(
                "type_to_search = false\n[pin_aliases]\n\"file:///srv/removed\" = \"Stale\"\n\
                 \"mtp://[usb:001,002]/\" = \"Phone\"\n",
            );
            seed_pins("file:///srv/existing Existing\n");
            let folder = fixture();
            let ui = UiThread::claim().unwrap();
            let mut first = Offscreen::new(ui, startup::load_settings());
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
            let mut chooser = new_chooser(
                ui,
                shell::share_settings(first.app()),
                folder.path(),
                (1200.0, 800.0),
                Box::new(|_| {}),
            );
            for h in [&mut first, &mut second] {
                open_local(h, folder.path());
                wait_key(h, "sidebar-place-home");
            }
            wait_key(&mut chooser, "sidebar-place-home");

            assert_eq!(
                pin_menu_enabled(&mut chooser, folder.path(), "archive"),
                None
            );
            focus_entry(&mut chooser, "archive");
            let mut out = None;
            chooser
                .runtime()
                .update(|a, tx| out = Some(commands::run(a, "pin", On::Focus, tx)));
            assert_eq!(out, Some(Outcome::Declined));

            focus_entry(&mut first, "archive");
            press(&mut first, Key::Text("p".into()), Mods::default());
            assert!(first.run_until(PATIENCE, |h| pin_names(h) == ["Existing", "archive"]));
            assert!(second.run_until(PATIENCE, |h| pin_names(h) == ["Existing", "archive"]));

            let aliases = &shell::preferences(first.app()).pin_aliases;
            assert!(!aliases.contains_key("file:///srv/removed"));
            assert_eq!(aliases["mtp://[usb:001,002]/"], "Phone");
            let existing = Location::local("/srv/existing");
            for (alias, expected) in [("Backups", "Backups"), ("", "Existing")] {
                first
                    .runtime()
                    .update(|app, _| super::set_pin_alias(app, &existing, alias));
                for host in [&mut first, &mut second, &mut chooser] {
                    assert!(host.run_until(PATIENCE, |h| pin_names(h) == [expected, "archive"]));
                }
            }

            let dir = bm_file().parent().unwrap().to_path_buf();
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
            focus_entry(&mut first, "documents");
            press(&mut first, Key::Text("p".into()), Mods::default());
            let shown = first.run_until(PATIENCE, |h| {
                !all(&h.tree(), &|n| {
                    text(n, "name") == "Unable to update pinned folders"
                })
                .is_empty()
            });
            let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755));
            assert!(shown);
            press(&mut first, Key::Escape, Mods::default());
            assert_eq!(pin_names(&first), ["Existing", "archive"]);
        },
    );
}

#[test]
fn a_chooser_opened_on_a_stale_bookmark_list_keeps_new_aliases() {
    in_own_process(
        &format!("{MODULE}::a_chooser_opened_on_a_stale_bookmark_list_keeps_new_aliases"),
        &[],
        || {
            seed_pins("file:///srv/existing Existing\n");
            let folder = fixture();
            let ui = UiThread::claim().unwrap();
            let mut first = new_chooser(
                ui,
                startup::load_settings(),
                folder.path(),
                (1200.0, 800.0),
                Box::new(|_| {}),
            );
            assert!(first.run_until(PATIENCE, |h| pin_names(h) == ["Existing"]));

            // The portal daemon loads the settings again for each chooser, but lists the
            // bookmarks it read for an earlier one until they are read again.
            seed_pins("file:///srv/existing Existing\nfile:///srv/late Late\n");
            write_settings("[pin_aliases]\n\"file:///srv/late\" = \"Renamed\"\n");
            let mut second = new_chooser(
                ui,
                startup::load_settings(),
                folder.path(),
                (1200.0, 800.0),
                Box::new(|_| {}),
            );
            assert!(
                second.run_until(PATIENCE, |h| pin_names(h) == ["Existing", "Renamed"]),
                "{:?}",
                pin_names(&second)
            );
        },
    );
}
