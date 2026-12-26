// SPDX-License-Identifier: MIT

use std::{path::Path, time::Duration};

use rune::{Key, KeyEvent, Mods, PointerButton};
use strata_components::collection::element::row_key;
use strata_core::model::Location;

use crate::{
    App,
    application::{self, Opening},
    host::offscreen::Offscreen,
    shell::{
        self,
        tabs::{shown_tab, tab_browser, tabs},
    },
    slots::{Entry, TabKey},
    startup::{UiThread, load_settings},
    test_support::{
        PATIENCE, fixture, in_own_process,
        view::{all, browser_holds, idle, press as press_key, text},
    },
};

const MODULE: &str = "commands::tests::places";

fn take_windows() -> Vec<Location> {
    application::take()
        .into_iter()
        .filter_map(|o| match o {
            Opening::Argument(loc) => Some(loc),
            _ => None,
        })
        .collect()
}

fn middle(h: &mut Offscreen, key: &str) -> (f32, f32) {
    assert!(
        h.run_until(PATIENCE, |h| !all(&h.tree(), &|n| n["key"] == key)
            .is_empty()),
        "{key}"
    );
    let [x, y, w, ht] = h
        .runtime()
        .elements()
        .iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .unwrap()
        .visible;
    (x + w / 2.0, y + ht / 2.0)
}

fn click(h: &mut Offscreen, key: &str, btn: PointerButton, mods: Mods) {
    let (x, y) = middle(h, key);
    h.modifiers(mods);
    h.turn();
    h.runtime().pointer_move(x, y);
    match btn {
        PointerButton::Primary => {
            h.runtime().pointer_down(x, y);
            h.turn();
            h.runtime().pointer_up(x, y);
        }
        PointerButton::Secondary => {
            h.runtime().secondary_down(x, y);
            h.turn();
            h.runtime().secondary_up(x, y);
        }
        _ => {
            h.runtime().button_down(x, y, btn);
            h.turn();
            h.runtime().button_up(x, y, btn);
        }
    }
    h.turn();
    h.modifiers(Mods::default());
    idle(h);
}

fn mclick(h: &mut Offscreen, key: &str) {
    click(h, key, PointerButton::Middle, Mods::default());
}

fn opened(h: &mut Offscreen, folder: &Path) {
    let want = Location::local(folder);
    h.app().open(want.clone());
    assert!(
        h.run_until(PATIENCE, |h| h.app().browser().active_location()
            == Some(want.clone()))
    );
    idle(h);
}

fn assert_new_tab(h: &mut Offscreen, count: usize, at: &Location, first: TabKey, stays: &Location) {
    let order = tabs(h.app());
    assert_eq!(
        (order.len(), order.last()),
        (count, Some(&shown_tab(h.app())))
    );
    assert!(
        h.run_until(PATIENCE, |h| h.app().browser().active_location().as_ref()
            == Some(at))
    );
    assert_eq!(
        tab_browser(h.app(), first)
            .unwrap()
            .active_location()
            .as_ref(),
        Some(stays)
    );
}

fn menu_row(h: &mut Offscreen, name: &str) -> String {
    let find = |h: &Offscreen| {
        let t = h.tree();
        all(&t, &|n| {
            text(n, "role").starts_with("menu-item") && text(n, "name") == name
        })
        .first()
        .map(|r| text(r, "key"))
    };
    assert!(h.run_until(PATIENCE, |h| find(h).is_some()), "{name}");
    find(h).unwrap()
}

fn filter_in_columns(h: &mut Offscreen, query: &str) {
    let view = shell::view_focus(h.app()).unwrap();
    h.runtime().update(|_, tx| tx.focus(view, true));
    idle(h);
    let ctrl = Mods {
        ctrl: true,
        ..Default::default()
    };
    press_key(h, Key::Text("f".into()), ctrl);
    for ch in query.chars() {
        h.runtime().key(KeyEvent {
            key: Key::Text(ch.to_string()),
            mods: Mods::default(),
        });
    }
    idle(h);
}

#[test]
fn middle_clicks_and_place_menus_open_tabs_windows_or_reveal_across_views() {
    in_own_process(
        &format!(
            "{MODULE}::middle_clicks_and_place_menus_open_tabs_windows_or_reveal_across_views"
        ),
        &[],
        || {
            let ui = UiThread::claim().expect("UI thread");
            let parts: &'static [Entry<App>] = crate::parts_and(Vec::new()).leak();
            let config = strata_core::storage::config_directory().join("settings.toml");
            std::fs::create_dir_all(config.parent().unwrap()).unwrap();
            let folder = fixture();
            let drafts_path = folder.path().join("documents/drafts");
            std::fs::create_dir(&drafts_path).unwrap();
            let (root, documents, drafts, todo, notes, home) = (
                Location::local(folder.path()),
                Location::local(folder.path().join("documents")),
                Location::local(&drafts_path),
                Location::local(folder.path().join("todo.txt")),
                Location::local(folder.path().join("documents/notes.txt")),
                Location::local(std::env::var_os("HOME").unwrap()),
            );
            let (mut ctrl, mut shift) = (Mods::default(), Mods::default());
            (ctrl.ctrl, shift.shift) = (true, true);

            // 1. Sidebar & breadcrumb middle-click / Ctrl+Shift new window / context menus.
            {
                std::fs::write(&config, "browser_mode = \"columns\"\n").unwrap();
                let mut h = Offscreen::with_parts(parts, ui, load_settings());
                opened(&mut h, &folder.path().join("documents"));
                let first = shown_tab(h.app());
                let name = folder.path().file_name().unwrap().to_string_lossy();
                let crumb = text(
                    all(&h.tree(), &|n| {
                        text(n, "key").starts_with("location-crumb-") && text(n, "name") == *name
                    })[0],
                    "key",
                );
                let _ = application::take();
                click(&mut h, &crumb, PointerButton::Middle, ctrl);
                assert_eq!(take_windows(), std::slice::from_ref(&root));
                assert_eq!(tabs(h.app()).len(), 1);
                for label in ["Open in New Window", "Open in New Tab"] {
                    click(&mut h, &crumb, PointerButton::Secondary, Mods::default());
                    let row = menu_row(&mut h, label);
                    click(&mut h, &row, PointerButton::Primary, Mods::default());
                }
                assert_eq!(take_windows(), std::slice::from_ref(&root));
                assert_new_tab(&mut h, 2, &root, first, &documents);

                mclick(&mut h, "sidebar-place-home");
                assert_new_tab(&mut h, 3, &home, first, &documents);
                click(
                    &mut h,
                    "sidebar-place-home",
                    PointerButton::Secondary,
                    Mods::default(),
                );
                let row = menu_row(&mut h, "Customize…");
                click(&mut h, &row, PointerButton::Primary, Mods::default());
                assert_eq!(crate::customize::customizing(h.app()), home.native_path());
            }

            // 2. Folder/file row middle-click & double-middle debounce across Columns, List, Icons.
            for mode in ["columns", "list", "icons"] {
                let _ = application::take();
                std::fs::write(&config, format!("browser_mode = \"{mode}\"\n")).unwrap();
                let mut h = Offscreen::with_parts(parts, ui, load_settings());
                opened(&mut h, folder.path());
                let first = shown_tab(h.app());
                let folder_row = row_key(shell::id_of(h.app(), &documents));
                let file_row = row_key(shell::id_of(h.app(), &todo));

                if mode == "columns" {
                    let (x, y) = middle(&mut h, &folder_row);
                    h.modifiers(ctrl);
                    h.turn();
                    h.runtime().pointer_move(x, y);
                    for _ in 0..2 {
                        h.runtime().button_down(x, y, PointerButton::Middle);
                        h.turn();
                        h.runtime().button_up(x, y, PointerButton::Middle);
                        h.turn();
                    }
                    h.modifiers(Mods::default());
                    idle(&mut h);
                    assert_eq!(take_windows(), std::slice::from_ref(&documents));
                    h.run_until(Duration::from_millis(600), |_| false);
                }
                click(&mut h, &folder_row, PointerButton::Middle, shift);
                assert_eq!(take_windows(), std::slice::from_ref(&documents));
                assert_eq!(tabs(h.app()).len(), 1);
                mclick(&mut h, &file_row);
                assert_eq!(
                    (browser_holds(&h).0, tabs(h.app()).len()),
                    (vec!["todo.txt".into()], 1)
                );
                mclick(&mut h, &folder_row);
                assert_new_tab(&mut h, 2, &documents, first, &root);
            }

            // 3. Columns: file middle-click closes deeper column; filtered file reveals; filtered folder opens tab.
            std::fs::write(&config, "browser_mode = \"columns\"\n").unwrap();
            let mut h = Offscreen::with_parts(parts, ui, load_settings());
            opened(&mut h, folder.path());
            let first = shown_tab(h.app());
            h.runtime().update(|a, tx| {
                assert!(
                    a.browser
                        .select_entries_by_name_at(0, &["documents".into()])
                );
                a.browser.enter_focused_directory();
                shell::settle(a, tx);
            });
            assert!(
                h.run_until(PATIENCE, |h| h.app().browser.location_at(1).as_ref()
                    == Some(&documents)
                    && h.app().columns.listed(1))
            );
            idle(&mut h);
            let todo_row = row_key(shell::id_of(h.app(), &todo));
            mclick(&mut h, &todo_row);
            assert_eq!(
                (
                    h.app().browser.active_depth(),
                    h.app().browser.location_at(1)
                ),
                (Some(0), None)
            );
            assert_eq!(browser_holds(&h).0, ["todo.txt"]);

            filter_in_columns(&mut h, "todo");
            mclick(&mut h, &todo_row);
            assert!(!h.app().columns.shows_hits(0) && browser_holds(&h).0 == ["todo.txt"]);
            h.runtime()
                .update(|_, tx| assert_eq!(tx.focused(), Some("columns")));

            filter_in_columns(&mut h, "notes");
            let notes_row = row_key(shell::id_of(h.app(), &notes));
            mclick(&mut h, &notes_row);
            assert!(
                h.run_until(PATIENCE, |h| h.app().browser.active_location().as_ref()
                    == Some(&documents)
                    && h.app().columns.listed(0))
            );
            idle(&mut h);
            assert_eq!(browser_holds(&h).0, ["notes.txt"]);

            opened(&mut h, folder.path());
            filter_in_columns(&mut h, "drafts");
            let hit_row = row_key(shell::id_of(h.app(), &drafts));
            mclick(&mut h, &hit_row);
            assert_new_tab(&mut h, 2, &drafts, first, &root);
        },
    );
}
