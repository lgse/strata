// SPDX-License-Identifier: MIT

use rune::{Key, KeyEvent, Mods, Tx};
use strata_core::model::Location;

use crate::{
    App,
    host::offscreen::Offscreen,
    shell,
    test_support::{PATIENCE, fixture, hosted, send_key, view},
};

const MODULE: &str = "shortcuts::tests";

fn ctrl() -> Mods {
    let mut m = Mods::default();
    (m.ctrl, m.cmd) = (true, true);
    m
}
fn listed(h: &mut Offscreen) -> tempfile::TempDir {
    let folder = fixture();
    h.app().open(Location::local(folder.path()));
    assert!(h.run_until(PATIENCE, |h| {
        h.app().browser().column_entry_counts(0).is_some()
    }));
    while h.turn() {}
    h.runtime().update(|a: &mut App, tx: &mut Tx| {
        tx.focus(shell::view_focus(a).expect("view").to_owned(), true);
    });
    while h.turn() {}
    folder
}
fn tap(h: &mut Offscreen, key: Key, mods: Mods) {
    send_key(h, KeyEvent { key, mods });
    while h.turn() {}
}
fn press(h: &mut Offscreen, key: Key) {
    tap(h, key, Mods::default());
}
fn focused_on(h: &mut Offscreen, key: &str) -> bool {
    let deadline = std::time::Instant::now() + PATIENCE;
    while std::time::Instant::now() < deadline {
        let mut cur = None;
        h.runtime()
            .update(|_: &mut App, tx: &mut Tx| cur = tx.focused().map(str::to_owned));
        if cur.as_deref() == Some(key) {
            return true;
        }
        h.turn();
    }
    false
}
fn a11y<'a>(tree: &'a serde_json::Value, key: &str) -> &'a serde_json::Value {
    let m = view::all(tree, &|n| n["key"] == key);
    assert_eq!(m.len(), 1, "{key:?}");
    m[0]
}

#[test]
fn f1_and_tilde_lifecycle_focus_scrolling_a11y_and_rebinds() {
    hosted(
        MODULE,
        "f1_and_tilde_lifecycle_focus_scrolling_a11y_and_rebinds",
        |mut h| {
            let _folder = listed(&mut h);
            let view_key = shell::view_focus(h.app()).expect("view").to_owned();
            let board = rune::clipboard::memory();
            board.set_text("pasted_text");
            h.runtime().use_clipboard(&board);

            // 1. F1 opens with Rename keys; Escape restores listing; F1 ignored during rename.
            press(&mut h, Key::Function(1));
            assert!(
                h.app().shortcuts.reference.is_open() && focused_on(&mut h, "shortcuts-search")
            );
            assert!(
                h.app()
                    .shortcuts
                    .data
                    .sections
                    .iter()
                    .flat_map(|s| &s.rows)
                    .any(|r| r.action == "Rename" && r.key_text() == "F2 / Ctrl+R")
            );
            press(&mut h, Key::Escape);
            assert!(!h.app().shortcuts.reference.is_open() && focused_on(&mut h, &view_key));

            press(&mut h, Key::Home);
            press(&mut h, Key::Function(2));
            assert!(h.run_until(PATIENCE, |h| h.app().rename.state.is_open()));
            press(&mut h, Key::Function(1));
            assert!(!h.app().shortcuts.reference.is_open() && h.app().rename.state.is_open());
            press(&mut h, Key::Escape);

            // 2. Focus restoration: Ctrl+L -> F1 restores listing; sidebar opener restores sidebar.
            tap(&mut h, Key::Text("l".into()), ctrl());
            press(&mut h, Key::Function(1));
            assert!(h.app().shortcuts.reference.is_open() && !h.app().location.state().editing());
            press(&mut h, Key::Escape);
            assert!(focused_on(&mut h, &view_key));
            let b0 = view::browser_holds(&h).0;
            press(&mut h, Key::Down);
            assert_ne!(view::browser_holds(&h).0, b0);

            let sb = "sidebar-place-home";
            assert!(h.run_until(PATIENCE, |h| {
                h.elements()
                    .iter()
                    .any(|e| !e.exiting && e.key.as_deref() == Some(sb))
            }));
            h.runtime()
                .update(|_: &mut App, tx: &mut Tx| tx.focus(sb, true));
            while h.turn() {}
            press(&mut h, Key::Function(1));
            assert!(focused_on(&mut h, "shortcuts-search"));
            press(&mut h, Key::Escape);
            assert!(focused_on(&mut h, sb));

            // 3. Scrolling (Down repeats, Ctrl+L + j, Home), landmarks, Tab cycle, Ctrl+V, status counts.
            press(&mut h, Key::Function(1));
            assert_eq!(h.app().shortcuts.reference.scroll_offset(), 0.0);
            for _ in 0..6 {
                send_key(
                    &mut h,
                    KeyEvent {
                        key: Key::Down,
                        mods: Mods::default(),
                    },
                );
            }
            while h.turn() {}
            let after_down = h.app().shortcuts.reference.scroll_offset();
            assert!(after_down >= 200.0);
            tap(&mut h, Key::Command('l'), ctrl());
            assert!(focused_on(&mut h, "shortcuts-results"));
            for _ in 0..4 {
                send_key(
                    &mut h,
                    KeyEvent {
                        key: Key::Text("j".into()),
                        mods: Mods::default(),
                    },
                );
            }
            while h.turn() {}
            assert!(h.app().shortcuts.reference.scroll_offset() > after_down + 100.0);
            press(&mut h, Key::Home);
            assert_eq!(h.app().shortcuts.reference.scroll_offset(), 0.0);

            tap(&mut h, Key::Command('f'), ctrl());
            let tree = h.tree();
            for (k, role, name) in [
                ("shortcuts-categories", "tab-list", "Categories"),
                ("shortcuts-results", "table", "Shortcuts"),
            ] {
                let n = a11y(&tree, k);
                assert_eq!(
                    (view::text(n, "role"), view::text(n, "name")),
                    (role.into(), name.into())
                );
            }
            press(&mut h, Key::Tab);
            assert!(focused_on(&mut h, "shortcuts-category-0"));
            press(&mut h, Key::Tab);
            assert!(focused_on(&mut h, "shortcuts-results"));
            assert!(
                a11y(&h.tree(), "shortcuts-results")["states"]
                    .as_array()
                    .is_some_and(|s| s.iter().any(|x| x == "focused"))
            );

            tap(&mut h, Key::Command('f'), ctrl());
            tap(&mut h, Key::Command('v'), ctrl());
            h.turn();
            while h.turn() {}
            assert_eq!(h.app().shortcuts.reference.query(), "pasted_text");

            for (q, expected, is_suffix) in [
                ("", "", false),
                ("Show or hide hidden files", "1 matching shortcut", false),
                ("del", " matching shortcuts", true),
                ("zzzz-no-match", "No matching shortcuts", false),
            ] {
                h.runtime()
                    .update(move |a: &mut App, _| a.shortcuts.reference.set_query(q));
                while h.turn() {}
                let tree = h.tree();
                let st = a11y(&tree, "shortcuts-status");
                assert_eq!(view::text(st, "role"), "status");
                if is_suffix {
                    assert!(view::text(st, "name").ends_with(expected));
                } else {
                    assert_eq!(view::text(st, "name"), expected);
                }
            }
            press(&mut h, Key::Escape);

            // 4. 10xer `~` toggle & rebind to F1 leaves `~` typing in search.
            h.runtime().update(|a: &mut App, _| {
                shell::saved(a).change(|s| s.tenxer_mode = true);
                shell::live_keys(a).follow(shell::preferences(a));
            });
            while h.turn() {}
            let shift = Mods {
                shift: true,
                ..Default::default()
            };
            tap(&mut h, Key::Text("~".into()), shift);
            assert!(h.app().shortcuts.reference.is_open());
            let titles: Vec<_> = h
                .app()
                .shortcuts
                .data
                .sections
                .iter()
                .map(|s| s.title.as_str())
                .collect();
            assert!(titles.contains(&"10xer mode") && titles.contains(&"Places"));
            tap(&mut h, Key::Text("~".into()), shift);
            assert!(!h.app().shortcuts.reference.is_open());

            h.runtime().update(|a: &mut App, _| {
                shell::saved(a).change(|s| {
                    s.keymap
                        .tenxer
                        .insert("shortcut_reference".into(), vec!["F1".to_owned()].into());
                });
                shell::live_keys(a).follow(shell::preferences(a));
            });
            while h.turn() {}
            press(&mut h, Key::Function(1));
            tap(&mut h, Key::Text("~".into()), shift);
            assert_eq!(h.app().shortcuts.reference.query(), "~");
            tap(&mut h, Key::Command('l'), ctrl());
            tap(&mut h, Key::Text("~".into()), shift);
            assert!(h.app().shortcuts.reference.is_open());
            press(&mut h, Key::Function(1));
            assert!(!h.app().shortcuts.reference.is_open());
        },
    );
}

#[test]
fn f1_reference_localizes_categories_and_results_accessible_names() {
    view::hosted_with(
        MODULE,
        "columns",
        "language = \"fr\"\n".to_owned(),
        "f1_reference_localizes_categories_and_results_accessible_names",
        |mut h| {
            let _folder = listed(&mut h);
            press(&mut h, Key::Function(1));
            assert!(h.app().shortcuts.reference.is_open());
            let tree = h.tree();
            assert_eq!(
                view::text(a11y(&tree, "shortcuts-categories"), "name"),
                rust_i18n::t!("Categories", locale = "fr").as_ref()
            );
            assert_eq!(
                view::text(a11y(&tree, "shortcuts-results"), "name"),
                rust_i18n::t!("Shortcuts", locale = "fr").as_ref()
            );
            h.runtime()
                .update(|a: &mut App, _| a.shortcuts.reference.set_query("del"));
            while h.turn() {}
            let tree = h.tree();
            let st = a11y(&tree, "shortcuts-status");
            assert_eq!(view::text(st, "role"), "status");
            assert!(view::text(st, "name").contains("raccourci"));
        },
    );
}
