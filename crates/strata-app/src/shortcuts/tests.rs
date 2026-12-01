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

fn listed(host: &mut Offscreen) -> tempfile::TempDir {
    let folder = fixture();
    host.app().open(Location::local(folder.path()));
    let counted = |host: &Offscreen| host.app().browser().column_entry_counts(0).is_some();
    assert!(host.run_until(PATIENCE, counted), "the folder's listing");
    while host.turn() {}
    host.runtime().update(|app: &mut App, tx: &mut Tx| {
        let view = shell::view_focus(app).expect("a view").to_owned();
        tx.focus(view, true);
    });
    while host.turn() {}
    folder
}

fn press(host: &mut Offscreen, key: Key) {
    send_key(
        host,
        KeyEvent {
            key,
            mods: Mods::default(),
        },
    );
    while host.turn() {}
}

fn open(host: &Offscreen) -> bool {
    host.app().shortcuts.reference.is_open()
}

fn focused(host: &mut Offscreen) -> Option<String> {
    let mut focused = None;
    host.runtime().update(|_: &mut App, tx: &mut Tx| {
        focused = tx.focused().map(str::to_owned);
    });
    focused
}

/// Waits for the element keyed `key` to have the keyboard.
fn focused_on(host: &mut Offscreen, key: &str) -> bool {
    let deadline = std::time::Instant::now() + PATIENCE;
    while std::time::Instant::now() < deadline {
        if focused(host).as_deref() == Some(key) {
            return true;
        }
        host.turn();
    }
    false
}

#[test]
fn f1_opens_the_reference_and_escape_gives_the_keyboard_back() {
    hosted(
        MODULE,
        "f1_opens_the_reference_and_escape_gives_the_keyboard_back",
        |mut host| {
            let _folder = listed(&mut host);
            let view = shell::view_focus(host.app()).expect("a view").to_owned();
            assert_eq!(focused(&mut host).as_deref(), Some(view.as_str()));

            press(&mut host, Key::Function(1));
            assert!(open(&host), "F1 opens the reference");
            assert!(
                focused_on(&mut host, "shortcuts-search"),
                "the search has the keyboard"
            );
            let rename = host
                .app()
                .shortcuts
                .data
                .sections
                .iter()
                .flat_map(|section| &section.rows)
                .any(|row| row.action == "Rename" && row.key_text() == "F2 / Ctrl+R");
            assert!(rename, "the rows hold Rename with the keymap's keys");

            press(&mut host, Key::Escape);
            assert!(!open(&host), "Escape closes it");
            assert!(
                focused_on(&mut host, &view),
                "the listing has the keyboard back"
            );
        },
    );
}

#[test]
fn f1_in_a_rename_opens_nothing() {
    hosted(MODULE, "f1_in_a_rename_opens_nothing", |mut host| {
        let _folder = listed(&mut host);
        press(&mut host, Key::Home);
        press(&mut host, Key::Function(2));
        let editing = |host: &Offscreen| host.app().rename.state.is_open();
        assert!(host.run_until(PATIENCE, editing), "F2 opens the editor");

        press(&mut host, Key::Function(1));
        assert!(!open(&host), "F1 is the rename's");
        assert!(editing(&host), "the rename stays open");
    });
}

#[test]
fn tilde_toggles_the_tenxer_reference_with_its_own_sections() {
    hosted(
        MODULE,
        "tilde_toggles_the_tenxer_reference_with_its_own_sections",
        |mut host| {
            let _folder = listed(&mut host);
            let titles = |host: &Offscreen| -> Vec<String> {
                let data = &host.app().shortcuts.data;
                data.sections.iter().map(|s| s.title.clone()).collect()
            };
            assert!(!titles(&host).iter().any(|title| title == "Places"));
            host.runtime().update(|app: &mut App, _: &mut Tx| {
                shell::saved(app).change(|settings| settings.tenxer_mode = true);
                shell::live_keys(app).follow(shell::preferences(app));
            });
            while host.turn() {}
            let tilde = KeyEvent {
                key: Key::Text("~".to_owned()),
                mods: Mods {
                    shift: true,
                    ..Mods::default()
                },
            };
            send_key(&mut host, tilde.clone());
            while host.turn() {}
            assert!(open(&host), "~ opens it");
            let shown = titles(&host);
            assert!(shown.iter().any(|title| title == "10xer mode"), "{shown:?}");
            assert!(shown.iter().any(|title| title == "Places"), "{shown:?}");
            send_key(&mut host, tilde);
            while host.turn() {}
            assert!(!open(&host), "~ closes it");
        },
    );
}

#[test]
fn held_arrow_and_vim_keys_scroll_the_shortcuts_dialog_smoothly() {
    hosted(
        MODULE,
        "held_arrow_and_vim_keys_scroll_the_shortcuts_dialog_smoothly",
        |mut host| {
            let _folder = listed(&mut host);
            press(&mut host, Key::Function(1));
            assert!(open(&host), "F1 opens the reference");
            assert!(
                focused_on(&mut host, "shortcuts-search"),
                "search field starts focused"
            );
            assert_eq!(host.app().shortcuts.reference.scroll_offset(), 0.0);

            // Rapidly queue held Down repeats from the search field before advancing frames.
            for _ in 0..6 {
                send_key(
                    &mut host,
                    KeyEvent {
                        key: Key::Down,
                        mods: Mods::default(),
                    },
                );
            }
            while host.turn() {}
            let after_down = host.app().shortcuts.reference.scroll_offset();
            assert!(
                after_down >= 200.0,
                "held Down repeats from search should accumulate smoothly, got {after_down}"
            );

            // Focus results via Ctrl+L, scroll further with j, then jump with End and Home.
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Command('l'),
                    mods: Mods {
                        ctrl: true,
                        cmd: true,
                        ..Mods::default()
                    },
                },
            );
            while host.turn() {}
            assert!(
                focused_on(&mut host, "shortcuts-results"),
                "Ctrl+L focuses the results list"
            );

            for _ in 0..4 {
                send_key(
                    &mut host,
                    KeyEvent {
                        key: Key::Text("j".into()),
                        mods: Mods::default(),
                    },
                );
            }
            while host.turn() {}
            let after_j = host.app().shortcuts.reference.scroll_offset();
            assert!(
                after_j > after_down + 100.0,
                "held j in results should continue scrolling: before={after_down}, after={after_j}"
            );

            press(&mut host, Key::Home);
            assert_eq!(
                host.app().shortcuts.reference.scroll_offset(),
                0.0,
                "Home returns to the top"
            );
        },
    );
}

#[test]
fn ctrl_v_pastes_clipboard_and_ctrl_space_leaves_search_query_untouched() {
    hosted(
        MODULE,
        "ctrl_v_pastes_clipboard_and_ctrl_space_leaves_search_query_untouched",
        |mut host| {
            let _folder = listed(&mut host);
            let board = rune::clipboard::memory();
            board.set_text("pasted_text");
            host.runtime().use_clipboard(&board);

            press(&mut host, Key::Function(1));
            assert!(open(&host), "F1 opens the reference");
            assert!(
                focused_on(&mut host, "shortcuts-search"),
                "search field starts focused"
            );

            let ctrl = Mods {
                ctrl: true,
                cmd: true,
                ..Mods::default()
            };
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Command('v'),
                    mods: ctrl,
                },
            );
            // Frame 1 queues Rune's clipboard read; frame 2 delivers the pasted text.
            host.turn();
            while host.turn() {}
            assert_eq!(
                host.app().shortcuts.reference.query(),
                "pasted_text",
                "Ctrl+V must paste clipboard text into the F1 search field"
            );

            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Text(" ".into()),
                    mods: ctrl,
                },
            );
            while host.turn() {}
            assert!(open(&host), "Ctrl+Space keeps the reference open");
            assert!(
                focused_on(&mut host, "shortcuts-search"),
                "Ctrl+Space keeps focus on the search field"
            );
            assert_eq!(
                host.app().shortcuts.reference.query(),
                "pasted_text",
                "Ctrl+Space must pass through without inserting a space"
            );
        },
    );
}

#[test]
fn unbinding_tilde_in_tenxer_stops_it_from_closing_the_reference() {
    hosted(
        MODULE,
        "unbinding_tilde_in_tenxer_stops_it_from_closing_the_reference",
        |mut host| {
            let _folder = listed(&mut host);
            host.runtime().update(|app: &mut App, _: &mut Tx| {
                shell::saved(app).change(|settings| {
                    settings.tenxer_mode = true;
                    settings.keymap.tenxer.insert(
                        "shortcut_reference".to_owned(),
                        vec!["F1".to_owned()].into(),
                    );
                });
                shell::live_keys(app).follow(shell::preferences(app));
            });
            while host.turn() {}

            press(&mut host, Key::Function(1));
            assert!(open(&host), "F1 opens the reference");
            assert!(
                focused_on(&mut host, "shortcuts-search"),
                "search field starts focused"
            );

            let tilde = KeyEvent {
                key: Key::Text("~".to_owned()),
                mods: Mods {
                    shift: true,
                    ..Mods::default()
                },
            };
            send_key(&mut host, tilde.clone());
            while host.turn() {}
            assert!(
                open(&host),
                "unbound ~ must not close the reference from search"
            );
            assert_eq!(
                host.app().shortcuts.reference.query(),
                "~",
                "unbound ~ types into the search field"
            );

            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Command('l'),
                    mods: Mods {
                        ctrl: true,
                        cmd: true,
                        ..Mods::default()
                    },
                },
            );
            while host.turn() {}
            assert!(
                focused_on(&mut host, "shortcuts-results"),
                "Ctrl+L focuses the results list"
            );

            send_key(&mut host, tilde);
            while host.turn() {}
            assert!(
                open(&host),
                "unbound ~ must not close the reference from results"
            );

            press(&mut host, Key::Function(1));
            assert!(!open(&host), "F1 still closes the reference");
        },
    );
}

#[test]
fn ctrl_l_then_f1_escape_closes_location_edit_and_restores_listing_focus() {
    hosted(
        MODULE,
        "ctrl_l_then_f1_escape_closes_location_edit_and_restores_listing_focus",
        |mut host| {
            let _folder = listed(&mut host);
            let view = shell::view_focus(host.app()).expect("a view").to_owned();

            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Text("l".to_owned()),
                    mods: Mods {
                        ctrl: true,
                        ..Mods::default()
                    },
                },
            );
            while host.turn() {}
            assert!(
                host.app().location.is_editing(),
                "Ctrl+L should open and focus the location entry"
            );

            press(&mut host, Key::Function(1));
            assert!(open(&host), "F1 opens the reference from the location bar");
            assert!(
                !host.app().location.state().editing(),
                "F1 should close location editing cleanly"
            );
            assert!(
                focused_on(&mut host, "shortcuts-search"),
                "the reference search field has focus"
            );

            press(&mut host, Key::Escape);
            assert!(!open(&host), "Escape closes the reference");
            assert!(
                focused_on(&mut host, &view),
                "Escape after Ctrl+L -> F1 must restore focus to the active listing, got {:?}",
                focused(&mut host)
            );

            let before = crate::test_support::view::browser_holds(&host).0;
            press(&mut host, Key::Down);
            let after = crate::test_support::view::browser_holds(&host).0;
            assert_ne!(
                after, before,
                "Down should move listing selection immediately after Ctrl+L -> F1 -> Escape"
            );
        },
    );
}

#[test]
fn f1_from_sidebar_returns_focus_to_sidebar_on_escape() {
    hosted(
        MODULE,
        "f1_from_sidebar_returns_focus_to_sidebar_on_escape",
        |mut host| {
            let _folder = listed(&mut host);
            let sidebar_key = "sidebar-place-home";
            let has_sidebar = host.run_until(PATIENCE, |host| {
                host.elements()
                    .iter()
                    .any(|el| !el.exiting && el.key.as_deref() == Some(sidebar_key))
            });
            assert!(has_sidebar, "sidebar home item should be mounted");

            host.runtime()
                .update(|_: &mut App, tx: &mut Tx| tx.focus(sidebar_key, true));
            while host.turn() {}
            assert_eq!(focused(&mut host).as_deref(), Some(sidebar_key));

            press(&mut host, Key::Function(1));
            assert!(open(&host), "F1 opens the reference from sidebar");
            assert!(focused_on(&mut host, "shortcuts-search"));

            press(&mut host, Key::Escape);
            assert!(!open(&host), "Escape closes the reference");
            assert!(
                focused_on(&mut host, sidebar_key),
                "Escape must return focus to the persistent sidebar opener, got {:?}",
                focused(&mut host)
            );
        },
    );
}

#[test]
fn f1_escape_after_unmounted_opener_restores_listing_focus() {
    hosted(
        MODULE,
        "f1_escape_after_unmounted_opener_restores_listing_focus",
        |mut host| {
            let _folder = listed(&mut host);
            let view = shell::view_focus(host.app()).expect("a view").to_owned();

            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Text("l".to_owned()),
                    mods: Mods {
                        ctrl: true,
                        ..Mods::default()
                    },
                },
            );
            while host.turn() {}
            assert!(host.app().location.is_editing(), "Ctrl+L focused entry");

            // Open the reference directly without ending location editing first so the saved
            // modal opener (`location-entry`) unmounts on blur while the reference is open.
            host.runtime().update(|app: &mut App, _: &mut Tx| {
                app.shortcuts.reference.open();
            });
            while host.turn() {}
            assert!(open(&host));
            assert!(
                !host.app().location.state().editing(),
                "blur should unmount location-entry while the reference is open"
            );
            assert!(focused_on(&mut host, "shortcuts-search"));

            press(&mut host, Key::Escape);
            assert!(!open(&host), "Escape closes the reference");
            assert!(
                focused_on(&mut host, &view),
                "closing reference after an unmounted opener must fall back to the active view, got {:?}",
                focused(&mut host)
            );
        },
    );
}

fn a11y_by_key<'a>(tree: &'a serde_json::Value, key: &str) -> &'a serde_json::Value {
    let matches = view::all(tree, &|node| node["key"] == key);
    assert_eq!(matches.len(), 1, "expected one a11y node for key {key:?}");
    matches[0]
}

fn has_state(node: &serde_json::Value, state: &str) -> bool {
    node["states"]
        .as_array()
        .is_some_and(|states| states.iter().any(|held| held == state))
}

#[test]
fn f1_reference_names_categories_tablist_and_results_table() {
    hosted(
        MODULE,
        "f1_reference_names_categories_tablist_and_results_table",
        |mut host| {
            let _folder = listed(&mut host);

            press(&mut host, Key::Function(1));
            assert!(open(&host), "F1 opens the reference");
            assert!(focused_on(&mut host, "shortcuts-search"));

            let tree = host.tree();
            let categories = a11y_by_key(&tree, "shortcuts-categories");
            assert_eq!(view::text(categories, "role"), "tab-list");
            assert_eq!(view::text(categories, "name"), "Categories");

            let results = a11y_by_key(&tree, "shortcuts-results");
            assert_eq!(view::text(results, "role"), "table");
            assert_eq!(view::text(results, "name"), "Shortcuts");

            // Tabbing from search -> categories -> results preserves the landmarks' names.
            press(&mut host, Key::Tab);
            assert!(
                focused_on(&mut host, "shortcuts-category-0"),
                "first Tab moves focus into the categories tablist, got {:?}",
                focused(&mut host)
            );
            let tree = host.tree();
            let categories = a11y_by_key(&tree, "shortcuts-categories");
            assert_eq!(view::text(categories, "role"), "tab-list");
            assert_eq!(view::text(categories, "name"), "Categories");

            press(&mut host, Key::Tab);
            assert!(
                focused_on(&mut host, "shortcuts-results"),
                "second Tab focuses the shortcuts results table, got {:?}",
                focused(&mut host)
            );
            let tree = host.tree();
            let results = a11y_by_key(&tree, "shortcuts-results");
            assert_eq!(view::text(results, "role"), "table");
            assert_eq!(view::text(results, "name"), "Shortcuts");
            assert!(
                has_state(results, "focused"),
                "focused results table must report focused state in the a11y tree"
            );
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
        |mut host| {
            let _folder = listed(&mut host);

            press(&mut host, Key::Function(1));
            assert!(open(&host), "F1 opens the reference");
            assert!(focused_on(&mut host, "shortcuts-search"));

            let tree = host.tree();
            let categories = a11y_by_key(&tree, "shortcuts-categories");
            assert_eq!(view::text(categories, "role"), "tab-list");
            assert_eq!(
                view::text(categories, "name"),
                rust_i18n::t!("Categories", locale = "fr").as_ref()
            );

            let results = a11y_by_key(&tree, "shortcuts-results");
            assert_eq!(view::text(results, "role"), "table");
            assert_eq!(
                view::text(results, "name"),
                rust_i18n::t!("Shortcuts", locale = "fr").as_ref()
            );

            host.runtime().update(|app: &mut App, _| {
                app.shortcuts.reference.set_query("del");
            });
            while host.turn() {}
            let tree = host.tree();
            let status = a11y_by_key(&tree, "shortcuts-status");
            assert_eq!(view::text(status, "role"), "status");
            let status_name = view::text(status, "name");
            assert!(
                status_name.contains("raccourci"),
                "French F1 live region should use localized phrasing, got {status_name:?}"
            );
        },
    );
}

#[test]
fn f1_reference_note_omits_unbound_navigation_command() {
    hosted(
        MODULE,
        "f1_reference_note_omits_unbound_navigation_command",
        |mut host| {
            let _folder = listed(&mut host);
            host.runtime().update(|app: &mut App, _: &mut Tx| {
                shell::saved(app).change(|settings| {
                    settings.keymap.default.insert(
                        "reference_categories".to_owned(),
                        Vec::<String>::new().into(),
                    );
                });
                shell::live_keys(app).follow(shell::preferences(app));
            });
            while host.turn() {}

            press(&mut host, Key::Function(1));
            assert!(open(&host), "F1 opens the reference");
            assert!(focused_on(&mut host, "shortcuts-search"));

            let tree = host.tree();
            let note = a11y_by_key(&tree, "shortcuts-note");
            assert_eq!(view::text(note, "role"), "note");
            assert_eq!(
                view::text(note, "name"),
                "Ctrl+F search · Ctrl+L list · j / k / ↑ / ↓ move · Tab cycle · Escape close"
            );
        },
    );
}

#[test]
fn f1_search_status_announces_localized_matching_shortcut_counts() {
    hosted(
        MODULE,
        "f1_search_status_announces_localized_matching_shortcut_counts",
        |mut host| {
            let _folder = listed(&mut host);
            press(&mut host, Key::Function(1));
            assert!(open(&host), "F1 opens the reference");
            assert!(focused_on(&mut host, "shortcuts-search"));

            let status_name = |host: &Offscreen| {
                let tree = host.tree();
                let node = a11y_by_key(&tree, "shortcuts-status");
                assert_eq!(view::text(node, "role"), "status");
                view::text(node, "name")
            };

            assert_eq!(
                status_name(&host),
                "",
                "unfiltered F1 reference keeps shortcuts-status quiet"
            );

            // Narrow to a unique action -> singular matching phrase.
            host.runtime().update(|app: &mut App, _| {
                app.shortcuts
                    .reference
                    .set_query("Show or hide hidden files");
            });
            while host.turn() {}
            assert_eq!(status_name(&host), "1 matching shortcut");

            // Narrow to a query matching multiple shortcuts -> plural matching phrase (not bare int).
            host.runtime().update(|app: &mut App, _| {
                app.shortcuts.reference.set_query("del");
            });
            while host.turn() {}
            let multi = status_name(&host);
            assert!(
                multi.ends_with(" matching shortcuts"),
                "multi-match query must announce descriptive phrase, got {multi:?}"
            );

            // Non-matching query -> localized no-match phrase.
            host.runtime().update(|app: &mut App, _| {
                app.shortcuts.reference.set_query("zzzz-no-match");
            });
            while host.turn() {}
            assert_eq!(status_name(&host), "No matching shortcuts");
        },
    );
}
