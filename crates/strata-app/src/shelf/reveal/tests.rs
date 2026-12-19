// SPDX-License-Identifier: MIT

use std::{fs, path::Path};

use rune::{Key, KeyEvent, Mods};
use strata_components::shelf_drawer::LIST_KEY;
use strata_core::model::Location;
use strata_fs::adapters::{FsQuirks, Quirks};

use crate::{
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

fn stage(host: &mut Offscreen, root: &Path, file: &Path) -> Location {
    let archive = Location::local(root.join("archive"));
    host.app().open(archive.clone());
    assert!(host.run_until(PATIENCE, |h| {
        let browser = h.app().browser();
        browser.active_location().as_ref() == Some(&archive)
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
    archive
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
                stage(&mut host, root.path(), &file);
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
            let archive = stage(&mut host, root.path(), &file);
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
            let archive = stage(&mut host, root.path(), &file);
            let enter = |host: &mut Offscreen| {
                // Dispatch input without pumping GLib, so the check is still pending.
                send_key(host, KeyEvent::from(Key::Enter));
                host.runtime().frame(0.0);
                assert!(host.app().shelf.revealing.is_some());
            };
            enter(&mut host);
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
            enter(&mut host);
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
