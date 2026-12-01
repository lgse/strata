// SPDX-License-Identifier: MIT

use std::{cell::Cell, ffi::OsString, path::Path, rc::Rc};

use rune::{Key, Mods, Tx};
use serde_json::Value;
use strata_core::model::{EntryKind, FileEntry, Location, MetadataValue};
use strata_fs::services::{
    DirectoryEvent, DirectoryRequest, FileSource, LoadHandle, LocationValidationError,
};

use crate::{
    App,
    commands::{self, On},
    host::offscreen::Offscreen,
    test_support::{
        PATIENCE, fixture, hosted_with_source,
        view::{self, hosted_in, hosted_with, idle, press},
    },
};

const MODULE: &str = "pane_header::tests";
const PARTIAL_MESSAGE: &str =
    "This directory has more entries than could be loaded; showing a partial listing.";

pub(super) fn keyed<'a>(tree: &'a Value, key: &str) -> Option<&'a Value> {
    view::all(tree, &|n| n["key"] == key).into_iter().next()
}
pub(super) fn wait_key(host: &mut Offscreen, key: &str) -> Value {
    assert!(
        host.run_until(PATIENCE, |h| keyed(&h.tree(), key).is_some()),
        "missing `{key}`"
    );
    keyed(&host.tree(), key).unwrap().clone()
}
pub(super) fn click_key(host: &mut Offscreen, key: &str, secondary: bool) {
    let (x, y) = centre(host, key);
    let rt = host.runtime();
    rt.pointer_move(x, y);
    if secondary {
        rt.secondary_down(x, y);
        rt.secondary_up(x, y);
    } else {
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
    }
    idle(host);
}
pub(super) fn open_local(host: &mut Offscreen, path: &Path) {
    host.app().open(Location::local(path));
    assert!(host.run_until(PATIENCE, |h| {
        h.app().browser().active_location() == Some(Location::local(path))
            && h.app().browser().column_entry_counts(0).is_some()
    }));
    idle(host);
}
fn act<T>(host: &mut Offscreen, f: impl FnOnce(&mut App, &mut Tx) -> T) -> T {
    let mut out = None;
    host.runtime().update(|a, tx| out = Some(f(a, tx)));
    idle(host);
    out.unwrap()
}
fn greyed(host: &Offscreen, key: &str) -> bool {
    keyed(&host.tree(), key)
        .and_then(|n| n["states"].as_array())
        .is_some_and(|s| s.iter().any(|st| st == "disabled"))
}
fn live_el(host: &mut Offscreen, key: &str) -> rune::runtime::ElementInfo {
    host.runtime()
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("missing {key}"))
}
fn centre(host: &mut Offscreen, key: &str) -> (f32, f32) {
    let [x, y, w, h] = live_el(host, key).visible;
    (x + w / 2.0, y + h / 2.0)
}
fn focused_state(host: &mut Offscreen) -> (Option<String>, bool) {
    act(host, |_, tx| {
        (tx.focused().map(str::to_owned), tx.focus_visible())
    })
}
fn shows(host: &mut Offscreen, folder: &Location) {
    assert!(
        host.run_until(PATIENCE, |h| h.app().browser().active_location().as_ref()
            == Some(folder))
    );
    idle(host);
}
fn run_cmd(host: &mut Offscreen, name: &'static str) {
    act(host, move |a, tx| {
        assert_eq!(
            commands::run(a, name, On::Focus, tx),
            commands::Outcome::Ran
        )
    });
}
fn wheel_down_at(host: &mut Offscreen, (x, y): (f32, f32)) {
    let rt = host.runtime();
    rt.wheel_event(
        rune::WheelEvent::new(0.0, -120.0)
            .at(x, y)
            .phase(rune::GesturePhase::Began),
    );
    rt.wheel_event(
        rune::WheelEvent::new(0.0, 0.0)
            .at(x, y)
            .phase(rune::GesturePhase::Ended),
    );
    idle(host);
}

#[test]
fn nav_buttons_and_back_long_press_drag_and_jitter() {
    hosted_in(
        MODULE,
        "icons",
        "nav_buttons_and_back_long_press_drag_and_jitter",
        |mut host| {
            let folder = fixture();
            let (root, parent, docs) = (
                Location::local(folder.path()),
                Location::local(folder.path().parent().unwrap()),
                Location::local(folder.path().join("documents")),
            );
            host.app().open(docs.clone());
            shows(&mut host, &docs);
            assert!(greyed(&host, "icons-back") && greyed(&host, "icons-forward"));

            click_key(&mut host, "icons-up", false);
            shows(&mut host, &root);
            click_key(&mut host, "icons-back", false);
            shows(&mut host, &docs);
            assert!(greyed(&host, "icons-back"));
            click_key(&mut host, "icons-forward", false);
            shows(&mut host, &root);
            assert!(greyed(&host, "icons-forward"));

            // Held Back opens history; releasing off Back + Escape leaves Space activation intact.
            let (x, y) = centre(&mut host, "icons-back");
            host.runtime().pointer_move(x, y);
            host.runtime().pointer_down(x, y);
            assert!(host.run_until(PATIENCE, |h| h.app().pane_header.menu.is_open()));
            host.runtime().pointer_move(x, y + 200.0);
            host.runtime().pointer_up(x, y + 200.0);
            press(&mut host, Key::Escape, Mods::default());
            assert!(!host.app().pane_header.menu.is_open());

            click_key(&mut host, "icons-up", false);
            shows(&mut host, &parent);
            act(&mut host, |_, tx| tx.focus("icons-back", true));
            press(&mut host, Key::Text(" ".into()), Mods::default());
            shows(&mut host, &root);

            // Long-press cancels when dragging past threshold and survives micro-jitter.
            let (hold, diag, jitter) = (
                super::history::HOLD,
                rune::drag_out::DRAG_THRESHOLD * 0.75,
                rune::drag_out::DRAG_THRESHOLD * 0.5,
            );
            host.runtime().pointer_move(x, y);
            host.runtime().pointer_down(x, y);
            host.step_virtual(0.0);
            host.step_virtual(hold * 0.5);
            host.runtime().pointer_move(x + diag, y + diag);
            host.step_virtual(0.0);
            host.step_virtual(hold + 0.1);
            assert!(!host.app().pane_header.menu.is_open());
            host.runtime().pointer_up(x + diag, y + diag);
            idle(&mut host);

            host.runtime().pointer_move(x, y);
            host.runtime().pointer_down(x, y);
            host.step_virtual(0.0);
            host.runtime().pointer_move(x + jitter, y + jitter);
            host.step_virtual(0.0);
            host.step_virtual(hold * 0.5);
            assert!(!host.app().pane_header.menu.is_open());
            host.runtime().pointer_move(x - jitter, y);
            host.step_virtual(0.0);
            host.step_virtual(hold * 0.6);
            assert!(host.app().pane_header.menu.is_open());
            host.runtime().pointer_up(x - jitter, y);
            idle(&mut host);
            assert!(host.app().pane_header.menu.is_open());
        },
    );
}

#[test]
fn back_history_menu_vim_keys_backspace_overflow_and_wheel_routing() {
    hosted_in(
        MODULE,
        "list",
        "back_history_menu_vim_keys_backspace_overflow_and_wheel_routing",
        |mut host| {
            let folder = fixture();
            let home = Location::local(glib::home_dir());
            let (root, archive, docs, pics) = (
                Location::local(folder.path()),
                Location::local(folder.path().join("archive")),
                Location::local(folder.path().join("documents")),
                Location::local(folder.path().join("pictures")),
            );
            let (shift, ctrl) = (
                Mods {
                    shift: true,
                    ..Mods::default()
                },
                Mods {
                    ctrl: true,
                    ..Mods::default()
                },
            );
            for loc in [&root, &archive, &docs, &pics] {
                host.app().open(loc.clone());
                shows(&mut host, loc);
            }

            // Shift+F10 opens; Ctrl+Backspace ignored; plain Backspace dismisses restoring focus.
            act(&mut host, |_, tx| tx.focus("list-back", true));
            press(&mut host, Key::Function(10), shift);
            assert!(host.run_until(PATIENCE, |h| h.app().pane_header.menu.is_open()));
            press(&mut host, Key::Backspace, ctrl);
            assert!(host.app().pane_header.menu.is_open());
            press(&mut host, Key::Backspace, Mods::default());
            assert!(
                !host.app().pane_header.menu.is_open()
                    && focused_state(&mut host).0.as_deref() == Some("list-back")
            );

            // Pointer-opened menu: first j reveals ring on item 0, second j advances, Shift+Backspace returns to listing.
            act(&mut host, |_, tx| tx.focus("list", true));
            click_key(&mut host, "list-back", true);
            assert!(host.run_until(PATIENCE, |h| h.app().pane_header.menu.is_open()));
            assert_eq!(
                focused_state(&mut host),
                (Some("pane-history-item-back-0".into()), false)
            );
            press(&mut host, Key::Text("j".into()), Mods::default());
            assert_eq!(
                focused_state(&mut host),
                (Some("pane-history-item-back-0".into()), true)
            );
            press(&mut host, Key::Text("j".into()), Mods::default());
            assert_eq!(
                focused_state(&mut host).0.as_deref(),
                Some("pane-history-item-back-1")
            );
            press(&mut host, Key::Backspace, shift);
            assert!(
                !host.app().pane_header.menu.is_open()
                    && focused_state(&mut host).0.as_deref() == Some("list")
            );

            // Keyboard-opened j/h/l + Enter navigates to archive.
            act(&mut host, |_, tx| tx.focus("list-back", true));
            press(&mut host, Key::Function(10), shift);
            assert!(host.run_until(PATIENCE, |h| h.app().pane_header.menu.is_open()));
            for ch in ["j", "h", "l"] {
                press(&mut host, Key::Text(ch.into()), Mods::default());
            }
            press(&mut host, Key::Enter, Mods::default());
            shows(&mut host, &archive);

            // Overflowing 20-entry history caps height, abbreviates ~, and routes wheel events cleanly.
            host.app().open(home.clone());
            shows(&mut host, &home);
            for i in 1..=19 {
                let sub = folder.path().join(format!("d{i:02}"));
                std::fs::create_dir(&sub).unwrap();
                let loc = Location::local(sub);
                host.app().open(loc.clone());
                shows(&mut host, &loc);
            }
            let tall = folder.path().join("tall");
            std::fs::create_dir(&tall).unwrap();
            for i in 1..=120 {
                std::fs::write(tall.join(format!("f{i:03}.txt")), "x").unwrap();
            }
            let tall_loc = Location::local(&tall);
            host.app().open(tall_loc.clone());
            shows(&mut host, &tall_loc);
            assert!(host.run_until(PATIENCE, |h| h.app().list.single.pane.source().len() == 120));
            idle(&mut host);

            let list_scroll = |h: &Offscreen| h.app().list.single.pane.collection().scroll_offset();
            click_key(&mut host, "list-back", true);
            assert!(host.run_until(PATIENCE, |h| h.app().pane_header.menu.is_open()));
            let menu = live_el(&mut host, "pane-history-menu");
            assert!(menu.rect[3] <= super::history::MAX_HEIGHT + 0.5);
            let y0 = live_el(&mut host, "pane-history-item-back-0").rect[1];
            wheel_down_at(
                &mut host,
                (
                    menu.visible[0] + menu.visible[2] / 2.0,
                    menu.visible[1] + menu.visible[3] / 2.0,
                ),
            );
            assert!(
                host.app().pane_header.menu.is_open()
                    && live_el(&mut host, "pane-history-item-back-0").rect[1] < y0
                    && list_scroll(&host) == 0.0
            );

            press(&mut host, Key::End, Mods::default());
            let tree = host.tree();
            assert_eq!(
                keyed(&tree, "pane-history-item-back-19").unwrap()["name"],
                "~"
            );

            let (lr, mb) = (
                live_el(&mut host, "list").visible,
                live_el(&mut host, "pane-history-menu").visible,
            );
            wheel_down_at(
                &mut host,
                (
                    (mb[0] + mb[2] + 40.0).min(lr[0] + lr[2] - 20.0),
                    lr[1] + lr[3] - 40.0,
                ),
            );
            assert!(
                host.run_until(PATIENCE, |h| !h.app().pane_header.menu.is_open()
                    && list_scroll(h) > 0.0)
            );
        },
    );
}

#[test]
fn localized_selection_announcement_and_menu_names_propagate_in_french() {
    hosted_with(
        MODULE,
        "icons",
        "language = \"fr\"\n".into(),
        "localized_selection_announcement_and_menu_names_propagate_in_french",
        |mut host| {
            let folder = fixture();
            for loc in [
                Location::local(folder.path().join("documents")),
                Location::local(folder.path()),
            ] {
                host.app().open(loc.clone());
                shows(&mut host, &loc);
            }
            host.app().browser().select_all(0);
            idle(&mut host);
            let count = host.app().browser().selected_entries().len();
            let exp = rust_i18n::t!(
                "%{items} selected",
                locale = "fr",
                items = strata_core::i18n::count("items", count)
            );
            assert!(
                !exp.contains("items selected")
                    && live_el(&mut host, "status").text.as_deref() == Some(exp.as_ref())
            );
            click_key(&mut host, "icons-back", true);
            assert!(host.run_until(PATIENCE, |h| h.app().pane_header.menu.is_open()));
            assert_eq!(
                live_el(&mut host, "pane-history-menu").label.as_deref(),
                Some(rust_i18n::t!("Back history", locale = "fr").as_ref())
            );
        },
    );
}

struct TruncatingSource {
    partial_path: std::path::PathBuf,
    partial_truncated: Rc<Cell<bool>>,
}
impl FileSource for TruncatingSource {
    fn validate_location(&self, _: &Location) -> Result<(), LocationValidationError> {
        Ok(())
    }
    fn enumerate(&self, req: DirectoryRequest, emit: Rc<dyn Fn(DirectoryEvent)>) -> LoadHandle {
        let entry = |name: &str, kind| FileEntry {
            location: req.location.child(std::ffi::OsStr::new(name)).unwrap(),
            thumbnail_path: None,
            native_name: OsString::from(name),
            display_name: name.into(),
            kind,
            size: MetadataValue::Known(42),
            modified_unix_seconds: MetadataValue::Unavailable,
            created_unix_seconds: MetadataValue::Unavailable,
            recent_unix_seconds: MetadataValue::Unavailable,
            recent_uri: None,
            mode: MetadataValue::Unavailable,
            image_dimensions: MetadataValue::Unavailable,
            child_count: MetadataValue::Unavailable,
            duration_seconds: MetadataValue::Unavailable,
            listable: MetadataValue::Unavailable,
            is_hidden: false,
        };
        let is_partial = req.location.native_path() == Some(self.partial_path.as_path());
        let entries = if is_partial {
            vec![
                entry("sub", EntryKind::Directory),
                entry("item.txt", EntryKind::File),
            ]
        } else {
            vec![entry("leaf.txt", EntryKind::File)]
        };
        emit(DirectoryEvent::Batch {
            request_id: req.id,
            entries,
        });
        emit(DirectoryEvent::Finished {
            request_id: req.id,
            truncated: is_partial && self.partial_truncated.get(),
            can_trash: Some(true),
            can_delete: Some(true),
        });
        LoadHandle::new(|| {})
    }
}

#[test]
fn truncated_listing_warning_shows_in_all_views_survives_switches_and_clears_on_reload() {
    let flag = Rc::new(Cell::new(true));
    let partial_path = std::path::PathBuf::from("/virtual/very-long-partial-directory-name");
    let (f2, p2) = (flag.clone(), partial_path.clone());
    hosted_with_source(
        MODULE,
        "truncated_listing_warning_shows_in_all_views_survives_switches_and_clears_on_reload",
        move || {
            Rc::new(TruncatingSource {
                partial_path: p2,
                partial_truncated: f2,
            })
        },
        |mut host| {
            let (partial, sub, complete) = (
                Location::local(&partial_path),
                Location::local(partial_path.join("sub")),
                Location::local("/virtual/complete"),
            );
            let tkeys = |h: &Offscreen| {
                view::all(&h.tree(), &|n| {
                    n["key"].as_str().is_some_and(|k| k.ends_with("-truncated"))
                })
                .into_iter()
                .filter_map(|n| n["key"].as_str().map(str::to_owned))
                .collect::<Vec<_>>()
            };

            run_cmd(&mut host, "view-columns");
            host.app().open(partial.clone());
            shows(&mut host, &partial);
            let col0 = tkeys(&host)[0].clone();
            let tree = host.tree();
            assert_eq!(keyed(&tree, &col0).unwrap()["name"], PARTIAL_MESSAGE);
            let (x, y) = centre(&mut host, &col0);
            let rt = host.runtime();
            rt.pointer_move(x, y);
            rt.frame(1.0 / 60.0);
            let d = rt.help_delay;
            rt.frame(d + 0.1);
            assert_eq!(rt.help_tooltip().map(|(t, _)| t), Some(PARTIAL_MESSAGE));

            host.app().browser().activate(0, 0);
            shows(&mut host, &sub);
            assert_eq!(tkeys(&host).len(), 1);

            host.app().open(partial.clone());
            shows(&mut host, &partial);
            for (cmd, key) in [
                ("view-icons", "icons-truncated"),
                ("view-list", "list-truncated"),
            ] {
                run_cmd(&mut host, cmd);
                assert!(keyed(&host.tree(), key).is_some());
            }

            run_cmd(&mut host, "tab-new");
            host.app().open(complete.clone());
            shows(&mut host, &complete);
            assert!(tkeys(&host).is_empty());
            run_cmd(&mut host, "tab-next");
            shows(&mut host, &partial);
            assert!(keyed(&host.tree(), "list-truncated").is_some());

            flag.set(false);
            run_cmd(&mut host, "refresh");
            assert!(host.run_until(PATIENCE, |h| tkeys(h).is_empty()));
        },
    );
}
