// SPDX-License-Identifier: MIT

use std::{fs, path::Path};

use rune::{Key, KeyEvent, Mods};
use strata_components::{collection::element::row_key, shelf_drawer::LIST_KEY};
use strata_core::model::{Location, MetadataValue};
use strata_fs::adapters::{FsOp, FsQuirks, Quirks};

use crate::{
    App, dnd, error_dialog,
    filter::Where,
    host::offscreen::Offscreen,
    shelf::{self, refresh::tests::drag_row},
    shell,
    slots::{Inbox, Update},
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

fn queued_check(host: &mut Offscreen, start: impl FnOnce(&mut Offscreen)) -> Update<App> {
    let delayed = Inbox::new();
    let normal = std::mem::replace(&mut host.app_mut().shelf.later, delayed.later());
    start(host);
    host.app_mut().shelf.later = normal;
    assert!(host.run_until(PATIENCE, |_| !delayed.is_empty()));
    delayed.pop().expect("source check reply").update
}

fn queued_reveal(host: &mut Offscreen) -> Update<App> {
    queued_check(host, start_reveal)
}

fn failed_recheck(mut host: Offscreen, quirks: Quirks) {
    let root = fixture();
    let docs = root.path().join("documents");
    let file = docs.join("report.md");
    let archive = stage_in(&mut host, &root.path().join("archive"), &file);
    let id = host.app().shelf.items[0].id;
    assert!(host.app().shelf.items[0].verified);
    host.app_mut().shelf.refresh = Default::default();
    let mount = FsQuirks::install(&docs, quirks);
    start_reveal(&mut host);
    assert!(host.run_until(PATIENCE, |h| !h.app().shelf.checking(id)));
    idle(&mut host);
    assert_eq!(host.app().browser().active_location(), Some(archive));
    assert!(error_dialog::shown_details(host.app()).is_some());
    press(&mut host, Key::Escape, Mods::default());
    assert!(error_dialog::shown_details(host.app()).is_none());
    drag_row(&mut host, id);
    assert!(dnd::drag_sources(host.app()).is_none());
    assert!(error_dialog::shown_details(host.app()).is_some());
    assert_eq!(host.app().shelf.size_label(), "unknown size");
    assert_eq!(
        host.app().shelf.items[0].entry.size,
        MetadataValue::Unavailable
    );
    assert_eq!(
        host.app().shelf.items[0].detail(),
        "The item's location could not be verified."
    );

    host.runtime().pointer_up(0.0, 0.0);
    press(&mut host, Key::Escape, Mods::default());
    drop(mount);
    fs::write(&file, [0; 47]).unwrap();
    shelf::refresh(host.app_mut());
    assert!(host.run_until(PATIENCE, |h| !h.app().shelf.checking(id)));
    idle(&mut host);
    let size = strata_core::i18n::file_size(47);
    assert_eq!(host.app().shelf.items[0].detail(), size);
    assert_eq!(host.app().shelf.size_label(), size);
    drag_row(&mut host, id);
    assert_eq!(
        dnd::drag_sources(host.app()),
        Some([Location::local(file)].as_slice())
    );
}

#[test]
fn failed_enter_blocks_drag_until_refresh() {
    hosted_in(
        MODULE,
        "list",
        "failed_enter_blocks_drag_until_refresh",
        |host| {
            failed_recheck(
                host,
                Quirks {
                    fail: vec![(FsOp::Stat, "report.md", 0, rustix::io::Errno::IO)],
                    ..Quirks::default()
                },
            );
        },
    );
}

#[test]
fn unproven_enter_blocks_drag_until_refresh() {
    hosted_in(
        MODULE,
        "list",
        "unproven_enter_blocks_drag_until_refresh",
        |host| {
            failed_recheck(host, Quirks::exfat());
        },
    );
}

#[test]
fn newer_successful_refresh_preserves_the_reveal_request() {
    hosted_in(
        MODULE,
        "list",
        "newer_successful_refresh_preserves_the_reveal_request",
        |mut host| {
            let root = fixture();
            let docs = root.path().join("documents");
            let file = docs.join("report.md");
            stage_in(&mut host, &root.path().join("archive"), &file);
            host.app_mut().shelf.refresh = Default::default();
            let enter = queued_reveal(&mut host);
            fs::write(&file, [0; 61]).expect("edit the staged file");
            let newer = queued_check(&mut host, |h| {
                h.app_mut().shelf.refresh_parent(&Location::local(&docs));
            });
            host.runtime().update_if(newer);
            host.runtime().update_if(enter);
            assert_eq!(
                host.app().shelf.size_label(),
                strata_core::i18n::file_size(61)
            );
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().active_location() == Some(Location::local(&docs))
            }));
        },
    );
}

#[test]
fn delayed_checks_cannot_undo_a_newer_verification_or_navigate() {
    hosted_in(
        MODULE,
        "list",
        "delayed_checks_cannot_undo_a_newer_verification_or_navigate",
        |mut host| {
            let root = fixture();
            let docs = root.path().join("documents");
            let file = docs.join("report.md");
            let archive = stage_in(&mut host, &root.path().join("archive"), &file);
            let refresh =
                |h: &mut Offscreen| h.app_mut().shelf.refresh_parent(&Location::local(&docs));
            host.app_mut().shelf.refresh = Default::default();
            let old_reveal = queued_reveal(&mut host);
            let mount = FsQuirks::install(&docs, Quirks::exfat());
            let failed = queued_check(&mut host, refresh);
            host.runtime().update_if(failed);
            host.runtime().update_if(old_reveal);
            idle(&mut host);
            assert!(!host.app().shelf.items[0].verified);
            assert_eq!(host.app().browser().active_location(), Some(archive));

            assert!(error_dialog::shown_details(host.app()).is_some());
            press(&mut host, Key::Escape, Mods::default());
            let old_refresh = queued_check(&mut host, refresh);
            drop(mount);
            fs::write(&file, [0; 73]).unwrap();
            let recovered = queued_reveal(&mut host);
            host.runtime().update_if(recovered);
            host.runtime().update_if(old_refresh);
            // Inspect Enter's result before the destination listing can trigger a refresh.
            let shelf = &host.app().shelf;
            assert!(shelf.items[0].verified);
            assert_eq!(shelf.items[0].entry.size, MetadataValue::Known(73));
            assert_eq!(shelf.size_label(), strata_core::i18n::file_size(73));
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().active_location() == Some(Location::local(&docs))
            }));
        },
    );
}

#[test]
fn dragging_a_rechecking_row_blocks_launch_and_supersedes_reveal() {
    hosted_in(
        MODULE,
        "list",
        "dragging_a_rechecking_row_blocks_launch_and_supersedes_reveal",
        |mut host| {
            let root = fixture();
            let file = root.path().join("documents/report.md");
            let archive = stage_in(&mut host, &root.path().join("archive"), &file);
            let id = host.app().shelf.items[0].id;
            let reply = queued_reveal(&mut host);
            drag_row(&mut host, id);
            assert!(dnd::drag_sources(host.app()).is_none());
            assert!(error_dialog::shown_details(host.app()).is_some());

            // Restore the same focus and cursor before the old reply arrives.
            press(&mut host, Key::Escape, Mods::default());
            host.runtime().update(shelf::open);
            idle(&mut host);
            assert!(focused(&host, LIST_KEY));
            assert_eq!(host.app().shelf.drawer.cursor(), Some(id));
            assert!(!host.runtime().update_if(reply));
            idle(&mut host);
            assert_eq!(host.app().browser().active_location(), Some(archive));
        },
    );
}

#[test]
fn dragging_another_verified_row_supersedes_reveal() {
    hosted_in(
        MODULE,
        "list",
        "dragging_another_verified_row_supersedes_reveal",
        |mut host| {
            let root = fixture();
            let file = root.path().join("documents/report.md");
            let archive = stage_in(&mut host, &root.path().join("archive"), &file);
            let other = Location::local(root.path().join("todo.txt"));
            shelf::add_locations(host.app_mut(), vec![other.clone()]);
            assert!(host.run_until(PATIENCE, |h| !h.app().shelf.pending.any()));
            idle(&mut host);
            let shelf = &host.app().shelf;
            assert_eq!(shelf.drawer.cursor(), Some(shelf.items[0].id));
            let id = shelf.items[1].id;
            // A missed replacement must still retire the first row even when
            // the drag supersedes its navigation.
            host.app_mut().shelf.refresh = Default::default();
            fs::rename(&file, root.path().join("saved")).unwrap();
            fs::write(&file, "replacement").unwrap();
            let reply = queued_reveal(&mut host);
            drag_row(&mut host, id);
            assert_eq!(dnd::drag_sources(host.app()), Some([other].as_slice()));
            assert!(!host.runtime().update_if(reply));
            assert!(host.run_until(PATIENCE, |h| h.app().shelf.items.len() == 1));
            assert_eq!(host.app().shelf.items[0].id, id);
            assert_eq!(host.app().browser().active_location(), Some(archive));
        },
    );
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
