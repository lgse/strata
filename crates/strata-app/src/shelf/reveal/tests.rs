// SPDX-License-Identifier: MIT

use std::{fs, path::Path};

use rune::{Key, KeyEvent, Mods};
use strata_components::{collection::element::row_key, shelf_drawer::LIST_KEY};
use strata_core::model::Location;
use strata_fs::adapters::{FsQuirks, Quirks};

use crate::{
    filter::Where,
    host::offscreen::Offscreen,
    shelf, shell,
    test_support::{
        PATIENCE, fixture, send_key,
        view::{hosted_in, idle, press},
    },
};

const MODULE: &str = "shelf::reveal::tests";

fn focused(host: &Offscreen, key: &str) -> bool {
    host.elements()
        .iter()
        .any(|el| el.focused && el.key.as_deref() == Some(key))
}

fn stage_in(host: &mut Offscreen, folder: &Path, file: &Path) -> Location {
    let location = Location::local(folder);
    host.app().open(location.clone());
    assert!(host.run_until(PATIENCE, |h| {
        let browser = h.app().browser();
        browser.active_location().as_ref() == Some(&location)
            && browser.column_snapshot(0).is_some_and(|c| !c.loading)
    }));
    shelf::add_locations(host.app_mut(), vec![Location::local(file)]);
    assert!(host.run_until(PATIENCE, |h| !h.app().shelf.pending.any()));
    host.runtime().update(shelf::open);
    assert!(host.run_until(PATIENCE, |h| {
        let shelf = &h.app().shelf;
        focused(h, LIST_KEY) && shelf.drawer.cursor().is_some_and(|id| !shelf.checking(id))
    }));
    idle(host);
    location
}

fn start_reveal(host: &mut Offscreen) {
    // Dispatch input without pumping GLib, so the check is still pending.
    send_key(host, KeyEvent::from(Key::Enter));
    host.runtime().frame(0.0);
    assert!(host.app().shelf.revealing.is_some());
}

fn filtered_reveal(mut host: Offscreen, missing: bool) {
    let root = fixture();
    let file = root.path().join("todo.txt");
    stage_in(&mut host, root.path(), &file);
    host.runtime().update(shelf::leave);
    idle(&mut host);
    let place = Where::shown(host.app()).unwrap();
    let ctrl = Mods {
        ctrl: true,
        ..Mods::default()
    };
    press(&mut host, Key::Text("f".into()), ctrl);
    for ch in "readme".chars() {
        press(&mut host, Key::Text(ch.to_string()), Mods::default());
    }
    let filtered = |h: &Offscreen| {
        place
            .shown_with_selection(h.app(), 0)
            .is_some_and(|(rows, _)| rows.len() == 1 && rows.entry(0).name == "readme.md")
    };
    assert!(host.run_until(PATIENCE, filtered));

    let key = row_key(host.app().shelf.items[0].id);
    let [x, y, w, h] = host
        .elements()
        .into_iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(&key))
        .unwrap()
        .visible;
    let (x, y) = (x + w / 2.0, y + h / 2.0);
    host.runtime().pointer_move(x, y);
    host.runtime().pointer_down(x, y);
    host.runtime().pointer_up(x, y);
    idle(&mut host);
    assert!(focused(&host, LIST_KEY) && filtered(&host));

    if missing {
        // Simulate a missed notification, so Enter must discover the missing source.
        host.app_mut().shelf.refresh = Default::default();
        fs::remove_file(file).unwrap();
    }
    start_reveal(&mut host);
    assert!(filtered(&host));
    assert!(host.run_until(PATIENCE, |h| h.app().shelf.revealing.is_none()));
    idle(&mut host);
    if missing {
        assert!(host.app().shelf.items.is_empty());
        assert!(filtered(&host));
        return;
    }
    let (rows, selection) = place.shown_with_selection(host.app(), 0).unwrap();
    assert!(
        (0..rows.len())
            .any(|i| rows.entry(i).name == "todo.txt" && selection.is_selected_at(rows, i))
    );
}

#[test]
fn enter_reveals_filtered_out_list_row() {
    hosted_in(
        MODULE,
        "list",
        "enter_reveals_filtered_out_list_row",
        |host| filtered_reveal(host, false),
    );
}

#[test]
fn enter_reveals_filtered_out_icon() {
    hosted_in(MODULE, "icons", "enter_reveals_filtered_out_icon", |host| {
        filtered_reveal(host, false)
    });
}

#[test]
fn enter_preserves_filter_for_missing_source() {
    hosted_in(
        MODULE,
        "list",
        "enter_preserves_filter_for_missing_source",
        |host| filtered_reveal(host, true),
    );
}

#[test]
fn enter_reveals_verified_and_inspection_only_rows() {
    hosted_in(
        MODULE,
        "list",
        "enter_reveals_verified_and_inspection_only_rows",
        |mut host| {
            for inspection_only in [false, true] {
                let root = fixture();
                let docs = root.path().join("documents");
                let _mount = inspection_only.then(|| FsQuirks::install(&docs, Quirks::exfat()));
                let file = docs.join("report.md");
                stage_in(&mut host, &root.path().join("archive"), &file);
                assert_eq!(host.app().shelf.items[0].verified, !inspection_only);
                press(&mut host, Key::Enter, Mods::default());
                assert!(host.run_until(PATIENCE, |h| {
                    let browser = h.app().browser();
                    browser.active_location() == Some(Location::local(&docs))
                        && browser
                            .selected_entries()
                            .iter()
                            .any(|e| e.location == Location::local(&file))
                }));
                idle(&mut host);
                assert!(focused(&host, shell::view_focus(host.app()).unwrap()));
                assert_eq!(host.app().shelf.items[0].verified, !inspection_only);
                host.runtime().update(shelf::close);
                shelf::empty(host.app_mut());
            }
        },
    );
}

#[test]
fn enter_retires_a_replacement_after_a_missed_notification() {
    hosted_in(
        MODULE,
        "list",
        "enter_retires_a_replacement_after_a_missed_notification",
        |mut host| {
            let root = fixture();
            let file = root.path().join("documents/report.md");
            let archive = stage_in(&mut host, &root.path().join("archive"), &file);
            // Disconnect the folder watch after the drawer's initial refresh.
            host.app_mut().shelf.refresh = Default::default();
            fs::rename(&file, root.path().join("saved")).unwrap();
            fs::write(&file, "replacement").unwrap();
            idle(&mut host);
            assert!(host.app().shelf.drawer.cursor().is_some());

            press(&mut host, Key::Enter, Mods::default());
            assert!(host.run_until(PATIENCE, |h| h.app().shelf.revealing.is_none()));
            idle(&mut host);
            assert_eq!(host.app().browser().active_location(), Some(archive));
            assert!(host.app().shelf.items.is_empty());
            assert!(focused(&host, "shelf-close"));
        },
    );
}

#[test]
fn a_pending_reveal_respects_later_focus_and_tab_changes() {
    hosted_in(
        MODULE,
        "list",
        "a_pending_reveal_respects_later_focus_and_tab_changes",
        |mut host| {
            let root = fixture();
            let file = root.path().join("documents/report.md");
            let archive = stage_in(&mut host, &root.path().join("archive"), &file);
            start_reveal(&mut host);
            send_key(&mut host, KeyEvent::from(Key::Tab));
            host.runtime().frame(0.0);
            assert!(host.run_until(PATIENCE, |h| h.app().shelf.revealing.is_none()));
            assert!(!focused(&host, LIST_KEY));
            assert_eq!(
                host.app().browser().active_location(),
                Some(archive.clone())
            );

            host.runtime().update(shelf::open);
            idle(&mut host);
            let first = shell::tabs::shown_tab(host.app());
            let pictures = Location::local(root.path().join("pictures"));
            start_reveal(&mut host);
            host.runtime().update(|app, tx| {
                shell::tabs::open(app, Some(pictures.clone()), 1, tx);
            });
            assert!(host.run_until(PATIENCE, |h| {
                h.app().shelf.revealing.is_none()
                    && h.app().browser().active_location().as_ref() == Some(&pictures)
            }));
            assert_eq!(
                shell::tabs::tab_browser(host.app(), first)
                    .unwrap()
                    .active_location(),
                Some(archive)
            );
        },
    );
}
