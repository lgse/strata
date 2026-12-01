// SPDX-License-Identifier: MIT

use std::rc::Rc;

use rune::{Key, KeyEvent, Mods, Tx};
use strata_core::model::Location;

use crate::{
    App, archive,
    host::offscreen::Offscreen,
    preview, shell,
    test_support::{
        PATIENCE, folder_of,
        held::HeldExtractions,
        hosted, hosted_after, send_key,
        view::{all, text},
    },
};

const MODULE: &str = "tenxer::tests";

pub(super) fn tap(host: &mut Offscreen, key: Key, mods: Mods) {
    send_key(host, KeyEvent { key, mods });
    while host.turn() {}
}

pub(super) fn char_key(ch: &str) -> Key {
    Key::Text(ch.to_owned())
}

pub(super) fn has_key(host: &Offscreen, key: &str) -> bool {
    let tree = host.tree();
    !all(&tree, &|node| node["key"] == key).is_empty()
}

pub(super) fn node_name(host: &Offscreen, key: &str) -> Option<String> {
    let tree = host.tree();
    all(&tree, &|node| node["key"] == key)
        .first()
        .map(|node| text(node, "name"))
}

pub(super) fn open_and_focus(host: &mut Offscreen) -> tempfile::TempDir {
    open_names_and_focus(host, &["alpha.txt", "beta.txt", "gamma.txt"])
}

pub(super) fn open_names_and_focus(host: &mut Offscreen, names: &[&str]) -> tempfile::TempDir {
    let folder = folder_of(names);
    host.app().open(Location::local(folder.path()));
    assert!(host.run_until(PATIENCE, |h| {
        h.app().browser().column_entry_counts(0).is_some()
    }));
    while host.turn() {}
    host.runtime().update(|app: &mut App, tx: &mut Tx| {
        let view = shell::view_focus(app).expect("a view").to_owned();
        tx.focus(view, true);
    });
    while host.turn() {}
    folder
}

fn ctrl() -> Mods {
    Mods {
        ctrl: true,
        cmd: true,
        ..Mods::default()
    }
}

#[test]
fn ctrl_shift_m_toggles_chrome_footer_and_clears_session_on_exit() {
    hosted(
        MODULE,
        "ctrl_shift_m_toggles_chrome_footer_and_clears_session_on_exit",
        |mut host| {
            let _folder = open_and_focus(&mut host);
            assert!(has_key(&host, "header-search"));
            assert!(!has_key(&host, "footer-tenxer"));

            let toggle_mods = Mods {
                ctrl: true,
                cmd: true,
                shift: true,
                ..Mods::default()
            };
            tap(&mut host, Key::Command('m'), toggle_mods);
            assert!(shell::preferences(host.app()).tenxer_mode);
            assert!(!has_key(&host, "header-search"));
            assert!(has_key(&host, "footer-tenxer"));

            // Select the first row, start a VISUAL range, and arm `g-`.
            host.app().browser().select(0, 0);
            while host.turn() {}
            tap(&mut host, char_key("v"), Mods::default());
            assert_eq!(
                node_name(&host, "footer-range").as_deref(),
                Some("Visual select")
            );
            tap(&mut host, char_key("g"), Mods::default());
            assert_eq!(node_name(&host, "footer-chord-pill").as_deref(), Some("g-"));

            // Leaving 10xer mode restores chrome and clears both the chord and the range.
            tap(&mut host, Key::Command('m'), toggle_mods);
            assert!(!shell::preferences(host.app()).tenxer_mode);
            assert!(has_key(&host, "header-search"));
            assert!(!has_key(&host, "footer-tenxer"));
            assert!(!has_key(&host, "footer-chord-pill"));
            assert!(!has_key(&host, "footer-range"));
        },
    );
}

#[test]
fn gg_jumps_to_first_preserving_selection_and_unknown_chord_flashes() {
    hosted(
        MODULE,
        "gg_jumps_to_first_preserving_selection_and_unknown_chord_flashes",
        |mut host| {
            host.runtime().update(|app, _| {
                shell::saved(app).change(|s| s.tenxer_mode = true);
            });
            let _folder = open_and_focus(&mut host);
            host.app().browser().select(0, 2);
            while host.turn() {}

            // `g` then `z` is unknown: cancels chord and flashes "Unknown chord".
            tap(&mut host, char_key("g"), Mods::default());
            assert_eq!(node_name(&host, "footer-chord-pill").as_deref(), Some("g-"));
            tap(&mut host, char_key("z"), Mods::default());
            assert!(!has_key(&host, "footer-chord-pill"));
            assert_eq!(
                node_name(&host, "footer-flash").as_deref(),
                Some("Unknown chord")
            );

            // `g g` moves the cursor to 0 while keeping index 2 selected.
            tap(&mut host, char_key("g"), Mods::default());
            tap(&mut host, char_key("g"), Mods::default());
            let cursor = host.app().browser().focused_item().map(|(_, pos, _)| pos);
            assert_eq!(cursor, Some(0));
            assert_eq!(host.app().browser().selected_positions(0), vec![2]);
        },
    );
}

#[test]
fn russian_layout_origin_moves_cursor_without_replacing_selection() {
    hosted(
        MODULE,
        "russian_layout_origin_moves_cursor_without_replacing_selection",
        |mut host| {
            host.runtime().update(|app, _| {
                shell::saved(app).change(|s| s.tenxer_mode = true);
            });
            let _folder = open_and_focus(&mut host);
            host.app().browser().select(0, 0);
            while host.turn() {}

            // Physical J types Cyrillic 'о' unshifted on `ru`.
            host.runtime().key_with(
                KeyEvent {
                    key: char_key("о"),
                    mods: Mods::default(),
                },
                rune::PhysicalKeyCode::KeyJ,
                Some('о'),
            );
            while host.turn() {}

            let cursor = host.app().browser().focused_item().map(|(_, pos, _)| pos);
            assert_eq!(cursor, Some(1));
            assert_eq!(host.app().browser().selected_positions(0), vec![0]);
        },
    );
}

#[test]
fn ctrl_d_ctrl_f_ctrl_b_and_ctrl_r_run_tenxer_collection_commands() {
    hosted(
        MODULE,
        "ctrl_d_ctrl_f_ctrl_b_and_ctrl_r_run_tenxer_collection_commands",
        |mut host| {
            host.runtime().update(|app, _| {
                shell::saved(app).change(|s| s.tenxer_mode = true);
            });
            let names: Vec<String> = (0..40).map(|i| format!("item-{i:02}.txt")).collect();
            let refs: Vec<&str> = names.iter().map(String::as_str).collect();
            let _folder = open_names_and_focus(&mut host, &refs);
            host.app().browser().select(0, 0);
            while host.turn() {}

            tap(&mut host, Key::Command('d'), ctrl());
            let half = host
                .app()
                .browser()
                .focused_item()
                .map(|(_, pos, _)| pos)
                .expect("cursor");
            assert!(half > 0 && half < 39, "Ctrl+D moves half a page: {half}");
            assert_eq!(host.app().browser().selected_positions(0), vec![0]);

            tap(&mut host, Key::Command('f'), ctrl());
            let full = host
                .app()
                .browser()
                .focused_item()
                .map(|(_, pos, _)| pos)
                .expect("cursor");
            assert!(full > half, "Ctrl+F pages down: {half} -> {full}");
            assert!(crate::filter::tenxer_mark(host.app()).is_none());

            let prefs_before = shell::preferences(host.app()).clone();
            tap(&mut host, Key::Command('b'), ctrl());
            let back = host
                .app()
                .browser()
                .focused_item()
                .map(|(_, pos, _)| pos)
                .expect("cursor");
            assert!(back < full, "Ctrl+B pages up: {full} -> {back}");
            assert_eq!(shell::preferences(host.app()), &prefs_before);

            tap(&mut host, Key::Command('r'), ctrl());
            let expected: Vec<usize> = (1..40).collect();
            assert_eq!(host.app().browser().selected_positions(0), expected);
            assert!(!host.app().rename.state.is_open());
        },
    );
}

#[test]
fn l_and_right_on_file_keep_open_preview_instead_of_closing_it() {
    hosted(
        MODULE,
        "l_and_right_on_file_keep_open_preview_instead_of_closing_it",
        |mut host| {
            host.runtime().update(|app, _| {
                shell::saved(app).change(|s| {
                    s.tenxer_mode = true;
                    s.single_click_previews = false;
                });
            });
            let _folder = open_and_focus(&mut host);
            host.app().browser().select(0, 0);
            while host.turn() {}

            tap(&mut host, char_key("l"), Mods::default());
            assert!(preview::panel_pressed(host.app()));
            assert!(has_key(&host, "preview-close"));

            // Pressing `l` or `Right` again on a file keeps the preview drawer open.
            tap(&mut host, char_key("l"), Mods::default());
            assert!(has_key(&host, "preview-close"));
            tap(&mut host, Key::Right, Mods::default());
            assert!(has_key(&host, "preview-close"));
        },
    );
}

#[test]
fn copy_action_and_tab_chords_update_clipboard_dialogs_and_tabs() {
    hosted(
        MODULE,
        "copy_action_and_tab_chords_update_clipboard_dialogs_and_tabs",
        |mut host| {
            host.runtime().update(|app, _| {
                shell::saved(app).change(|s| s.tenxer_mode = true);
            });
            let _folder = open_and_focus(&mut host);
            host.app().browser().select(0, 1);
            while host.turn() {}

            // `c n` copies the selected display name; `c c` copies its path.
            tap(&mut host, char_key("c"), Mods::default());
            assert_eq!(node_name(&host, "footer-chord-pill").as_deref(), Some("c-"));
            tap(&mut host, char_key("n"), Mods::default());
            assert_eq!(
                crate::clipboard::fallback_text(host.app()),
                Some("beta.txt")
            );

            // `; e` and `; E` on a plain file both flash "Not an archive"; `; c` opens Compress.
            tap(&mut host, char_key(";"), Mods::default());
            assert_eq!(node_name(&host, "footer-chord-pill").as_deref(), Some(";-"));
            tap(&mut host, char_key("e"), Mods::default());
            assert_eq!(
                node_name(&host, "footer-flash").as_deref(),
                Some("Not an archive")
            );
            tap(&mut host, char_key(";"), Mods::default());
            tap(
                &mut host,
                char_key("E"),
                Mods {
                    shift: true,
                    ..Mods::default()
                },
            );
            assert_eq!(
                node_name(&host, "footer-flash").as_deref(),
                Some("Not an archive")
            );

            // `Shift+Escape` on an armed chord flashes "Unknown chord", whereas plain `Escape` cancels quietly.
            tap(&mut host, char_key("g"), Mods::default());
            tap(
                &mut host,
                Key::Escape,
                Mods {
                    shift: true,
                    ..Mods::default()
                },
            );
            assert_eq!(
                node_name(&host, "footer-flash").as_deref(),
                Some("Unknown chord")
            );

            tap(&mut host, char_key(";"), Mods::default());
            tap(&mut host, char_key("c"), Mods::default());
            assert!(has_key(&host, "compress-1-name"));
            tap(&mut host, Key::Escape, Mods::default());

            // `t n` opens a second tab; arming `g-` and switching tabs via `Ctrl+PageUp` cancels it.
            tap(&mut host, char_key("t"), Mods::default());
            tap(&mut host, char_key("n"), Mods::default());
            assert_eq!(shell::tabs::tabs(host.app()).len(), 2);
            tap(&mut host, char_key("g"), Mods::default());
            assert_eq!(node_name(&host, "footer-chord-pill").as_deref(), Some("g-"));
            tap(&mut host, Key::PageUp, ctrl());
            assert!(!has_key(&host, "footer-chord-pill"));
        },
    );
}

#[test]
fn go_chord_toggles_sidebar_keycaps_and_letter_bookmarks_save_and_jump() {
    hosted(
        MODULE,
        "go_chord_toggles_sidebar_keycaps_and_letter_bookmarks_save_and_jump",
        |mut host| {
            host.runtime().update(|app, _| {
                shell::saved(app).change(|s| s.tenxer_mode = true);
            });
            let first = open_and_focus(&mut host);
            let second = folder_of(&["other.txt"]);

            // Arming `g` turns sidebar keycaps on; Escape turns them back off.
            tap(&mut host, char_key("g"), Mods::default());
            assert!(host.app().sidebar.is_started());
            tap(&mut host, Key::Escape, Mods::default());
            assert!(!has_key(&host, "footer-chord-pill"));

            // `m a` saves the listed folder; navigating away and pressing `' a` returns there.
            tap(&mut host, char_key("m"), Mods::default());
            assert_eq!(node_name(&host, "footer-chord-pill").as_deref(), Some("m-"));
            tap(&mut host, char_key("a"), Mods::default());
            assert!(host.run_until(PATIENCE, |h| {
                node_name(h, "footer-flash").as_deref() == Some("Saved bookmark a")
            }));

            host.app().open(Location::local(second.path()));
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().active_location() == Some(Location::local(second.path()))
            }));
            while host.turn() {}

            tap(&mut host, char_key("'"), Mods::default());
            assert_eq!(node_name(&host, "footer-chord-pill").as_deref(), Some("'-"));
            tap(&mut host, char_key("a"), Mods::default());
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().active_location() == Some(Location::local(first.path()))
            }));
        },
    );
}

#[test]
fn tenxer_sidebar_keyboard_activation_selects_nothing_and_returns_focus_to_view() {
    hosted(
        MODULE,
        "tenxer_sidebar_keyboard_activation_selects_nothing_and_returns_focus_to_view",
        |mut host| {
            let home = std::path::PathBuf::from(std::env::var_os("HOME").expect("test home"));
            for name in ["a.txt", "b.txt"] {
                std::fs::write(home.join(name), name).expect("a file at home");
            }
            host.runtime().update(|app, _| {
                shell::saved(app).change(|s| s.tenxer_mode = true);
            });
            let _folder = open_and_focus(&mut host);
            assert!(host.run_until(PATIENCE, |h| has_key(h, "sidebar-place-home")));

            host.runtime().update(|_, tx| {
                tx.focus("sidebar-place-home", true);
            });
            while host.turn() {}

            tap(&mut host, char_key("l"), Mods::default());
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().active_location() == Some(Location::local(&home))
                    && h.app().browser().column_entry_counts(0).is_some()
            }));
            while host.turn() {}
            assert!(host.app().browser().selected_positions(0).is_empty());
            let tree = host.tree();
            let focused_view = !all(&tree, &|node| {
                text(node, "key").starts_with(crate::columns::VIEW)
                    && node["states"]
                        .as_array()
                        .is_some_and(|states| states.iter().any(|state| state == "focused"))
            })
            .is_empty();
            assert!(focused_view, "focus returned to the Columns view");
        },
    );
}

#[test]
fn sidebar_routes_russian_l_and_unclaimed_keys_to_escape_and_listing() {
    hosted(
        MODULE,
        "sidebar_routes_russian_l_and_unclaimed_keys_to_escape_and_listing",
        |mut host| {
            let home = std::path::PathBuf::from(std::env::var_os("HOME").expect("test home"));
            std::fs::write(home.join("a.txt"), "a").expect("a file at home");
            host.runtime().update(|app, _| {
                shell::saved(app).change(|s| {
                    s.tenxer_mode = true;
                    s.single_click_previews = false;
                });
            });
            let _folder = open_and_focus(&mut host);
            assert!(host.run_until(PATIENCE, |h| has_key(h, "sidebar-place-home")));

            // Select an item, focus the sidebar, and verify Escape clears the selection while keeping sidebar focus.
            host.app().browser().select(0, 1);
            while host.turn() {}
            host.runtime().update(|_, tx| {
                tx.focus("sidebar-place-home", true);
            });
            while host.turn() {}

            tap(&mut host, Key::Escape, Mods::default());
            assert!(host.app().browser().selected_positions(0).is_empty());

            // Ctrl+B is swallowed by `claims_unbound_command` instead of collapsing the sidebar.
            tap(&mut host, Key::Command('b'), ctrl());
            assert!(shell::preferences(host.app()).sidebar_expanded);

            // Pressing `g` from the sidebar focuses the listing and arms `g-`.
            tap(&mut host, char_key("g"), Mods::default());
            assert_eq!(node_name(&host, "footer-chord-pill").as_deref(), Some("g-"));
            let focused = host
                .runtime()
                .elements()
                .into_iter()
                .find(|e| e.focused)
                .and_then(|e| e.key);
            assert!(
                focused
                    .as_deref()
                    .is_some_and(|key| key.starts_with(crate::columns::VIEW))
            );
            tap(&mut host, Key::Escape, Mods::default());

            // Physical `L` (Cyrillic 'д' on `ru`) activates the focused sidebar row.
            host.runtime().update(|_, tx| {
                tx.focus("sidebar-place-home", true);
            });
            while host.turn() {}
            host.runtime().key_with(
                KeyEvent {
                    key: char_key("д"),
                    mods: Mods::default(),
                },
                rune::PhysicalKeyCode::KeyL,
                Some('д'),
            );
            while host.turn() {}
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().active_location() == Some(Location::local(&home))
            }));
        },
    );
}

#[test]
fn compress_chord_targets_keyboard_focused_column_over_hovered_column() {
    hosted(
        MODULE,
        "compress_chord_targets_keyboard_focused_column_over_hovered_column",
        |mut host| {
            host.runtime().update(|app, _| {
                shell::saved(app).change(|s| s.tenxer_mode = true);
            });
            let root = folder_of(&["root.txt"]);
            let child = root.path().join("sub");
            std::fs::create_dir(&child).expect("child dir");
            std::fs::write(child.join("nested.txt"), "nested").expect("nested file");

            host.app().open(Location::local(root.path()));
            assert!(host.run_until(PATIENCE, |h| {
                h.app()
                    .browser()
                    .column_entry_counts(0)
                    .is_some_and(|counts| counts.total == 2)
            }));
            while host.turn() {}

            host.runtime().update(|app, tx| {
                let view = shell::view_focus(app).expect("a view").to_owned();
                tx.focus(view, true);
            });
            while host.turn() {}
            tap(&mut host, char_key("l"), Mods::default());
            // The view takes the child column a turn after the browser lists it.
            assert!(host.run_until(PATIENCE, |h| {
                let listed = h.app().browser().column_entry_counts(1);
                listed.is_some_and(|counts| counts.total == 1)
                    && h.app().columns.active_depth() == 1
            }));
            while host.turn() {}
            host.runtime().update(|app, _| {
                app.columns.hold_header(Some(0));
            });
            while host.turn() {}
            assert_eq!(host.app().columns.targeted(), 0);
            assert_eq!(host.app().columns.active_depth(), 1);

            tap(&mut host, char_key(";"), Mods::default());
            tap(&mut host, char_key("c"), Mods::default());
            let tree = host.tree();
            let field = all(&tree, &|node| node["key"] == "compress-1-name");
            assert_eq!(field.len(), 1);
            assert_eq!(text(field[0], "value"), "nested.txt");
        },
    );
}

#[test]
fn toggling_tenxer_mode_keeps_the_keyboard_in_the_listing() {
    crate::test_support::hosted_after(
        MODULE,
        "toggling_tenxer_mode_keeps_the_keyboard_in_the_listing",
        || {
            let file = strata_core::storage::config_directory().join("settings.toml");
            std::fs::create_dir_all(file.parent().expect("a folder")).expect("settings folder");
            std::fs::write(file, "browser_mode = \"icons\"\n").expect("settings");
        },
        |mut host| {
            let _folder = open_and_focus(&mut host);
            let focus = |host: &mut Offscreen| {
                let mut focused = None;
                host.runtime().update(|_: &mut App, tx: &mut Tx| {
                    focused = tx.focused().map(str::to_owned);
                });
                focused
            };
            let toggle = Mods {
                ctrl: true,
                cmd: true,
                shift: true,
                ..Mods::default()
            };
            for enabled in [true, false] {
                tap(&mut host, Key::Command('m'), toggle);
                assert_eq!(shell::preferences(host.app()).tenxer_mode, enabled);
                assert_eq!(focus(&mut host).as_deref(), Some("icons"));
            }
        },
    );
}

#[test]
fn numbered_action_chords_run_the_listed_action_on_the_armed_targets() {
    let ran = || strata_core::storage::config_directory().join("ran.txt");
    hosted_after(
        MODULE,
        "numbered_action_chords_run_the_listed_action_on_the_armed_targets",
        move || {
            let dir = strata_core::storage::config_directory()
                .join("actions")
                .join("record");
            std::fs::create_dir_all(&dir).expect("action folder");
            let body = format!(
                "schema_version = 1\nid = \"record\"\nname = \"Record\"\nmenu = \"top\"\n\n\
                 [when]\nextensions = [\"txt\"]\n\n[run]\nruntime = \"command\"\n\
                 program = \"/bin/sh\"\n\
                 args = [\"-c\", \"printf '%s\\\\n' \\\"$@\\\" >> '{}'\", \"sh\", \"{{paths}}\"]\n",
                ran().display()
            );
            std::fs::write(dir.join("action.toml"), body).expect("action.toml");
        },
        move |mut host| {
            host.runtime().update(|app, _| {
                shell::saved(app).change(|s| s.tenxer_mode = true);
            });
            let folder = open_and_focus(&mut host);
            let flash = |host: &Offscreen| node_name(host, "footer-flash");
            host.app().browser().select(0, 0);
            while host.turn() {}

            tap(&mut host, char_key(";"), Mods::default());
            host.app().browser().select(0, 1);
            while host.turn() {}
            tap(&mut host, char_key("1"), Mods::default());
            assert_eq!(flash(&host).as_deref(), Some("Selection changed"));

            tap(&mut host, char_key(";"), Mods::default());
            tap(&mut host, char_key("2"), Mods::default());
            assert_eq!(flash(&host).as_deref(), Some("No action 2"));
            assert!(!ran().exists(), "no action ran yet");

            tap(&mut host, char_key(";"), Mods::default());
            tap(&mut host, char_key("1"), Mods::default());
            assert!(host.run_until(PATIENCE, |_| ran().exists()), "slot 1 ran");
            let beta = folder.path().join("beta.txt");
            let recorded = std::fs::read_to_string(ran()).expect("recorded");
            assert_eq!(recorded, format!("{}\n", beta.display()));
        },
    );
}

fn open_pictures(host: &mut Offscreen) -> tempfile::TempDir {
    let root = tempfile::tempdir().expect("folder");
    let pictures = root.path().join("pictures");
    for name in ["aaa", "bbb"] {
        std::fs::create_dir_all(pictures.join(name)).expect("folder");
        std::fs::write(pictures.join(name).join("inside.txt"), name).expect("file");
    }
    std::fs::write(root.path().join("readme.md"), "readme").expect("file");
    host.app().open(Location::local(root.path()));
    assert!(host.run_until(PATIENCE, |h| {
        h.app().browser().column_entry_counts(0).is_some()
    }));
    while host.turn() {}
    host.runtime().update(|app: &mut App, tx: &mut Tx| {
        let view = shell::view_focus(app).expect("a view").to_owned();
        tx.focus(view, true);
    });
    while host.turn() {}
    root
}

#[test]
fn a_revisit_keeps_the_view_and_the_browser_on_one_cursor() {
    hosted_after(
        MODULE,
        "a_revisit_keeps_the_view_and_the_browser_on_one_cursor",
        || {
            let file = strata_core::storage::config_directory().join("settings.toml");
            std::fs::create_dir_all(file.parent().expect("a folder")).expect("settings folder");
            let saved = "browser_mode = \"list\"\ntenxer_mode = true\ntype_to_search = false\n";
            std::fs::write(file, saved).expect("settings");
        },
        |mut host| {
            let _root = open_pictures(&mut host);
            let named = |host: &Offscreen| {
                host.app()
                    .browser()
                    .focused_item()
                    .map(|(_, _, entry)| entry.display_name)
            };
            let entered = |name: &'static str| {
                move |h: &Offscreen| {
                    h.app()
                        .browser()
                        .active_location()
                        .and_then(|l| l.file_name())
                        == Some(std::ffi::OsString::from(name))
                }
            };
            assert_eq!(named(&host).as_deref(), Some("pictures"));
            tap(&mut host, char_key("l"), Mods::default());
            assert!(host.run_until(PATIENCE, entered("pictures")));
            while host.turn() {}
            tap(&mut host, char_key(" "), Mods::default());
            assert_eq!(named(&host).as_deref(), Some("bbb"), "Space moved on");

            tap(&mut host, char_key("h"), Mods::default());
            assert!(host.run_until(PATIENCE, |h| named(h).as_deref() == Some("pictures")));
            tap(&mut host, char_key("l"), Mods::default());
            assert!(host.run_until(PATIENCE, entered("pictures")));
            while host.turn() {}

            use crate::single::SinglePane;
            let app = host.app();
            let view = crate::list::List::single(app)
                .pane
                .collection()
                .selection
                .cursor();
            let browser = app
                .browser()
                .focused_item()
                .map(|(_, _, entry)| shell::id_of(app, &entry.location));
            assert_eq!(view, browser, "the view's cursor is the browser's");
            assert_eq!(named(&host).as_deref(), Some("aaa"), "the load's pick");
            assert!(app.browser().selection_is_load_cursor(), "still the load's");

            let ctrl = Mods {
                ctrl: true,
                cmd: true,
                ..Mods::default()
            };
            tap(&mut host, Key::Command('1'), ctrl);
            while host.turn() {}
            assert_eq!(shell::preferences(host.app()).browser_mode, "columns");
            assert!(
                host.app().browser().column_entry_counts(1).is_none(),
                "Columns opens no child column for the load's cursor"
            );
        },
    );
}

#[test]
fn extract_chords_take_several_archives_here_but_one_archive_to_a_folder() {
    hosted(
        MODULE,
        "extract_chords_take_several_archives_here_but_one_archive_to_a_folder",
        |mut host| {
            host.runtime().update(|app, _| {
                shell::saved(app).change(|s| s.tenxer_mode = true);
            });
            let _folder = open_names_and_focus(&mut host, &["a.zip", "b.zip", "notes.txt"]);
            let held = Rc::new(HeldExtractions::default());
            host.app().browser().set_operation_provider(held.clone());
            let select = |host: &mut Offscreen, names: [&str; 2]| {
                let names = names.map(str::to_owned);
                assert!(host.app().browser().select_entries_by_name_at(0, &names));
                while host.turn() {}
            };
            let shift = Mods {
                shift: true,
                ..Mods::default()
            };

            // `; e` on an archive and a plain file extracts neither.
            select(&mut host, ["a.zip", "notes.txt"]);
            tap(&mut host, char_key(";"), Mods::default());
            tap(&mut host, char_key("e"), Mods::default());
            assert_eq!(
                node_name(&host, "footer-flash").as_deref(),
                Some("Can’t extract these items")
            );

            // `; E` still takes one archive; `; e` starts the first of the two.
            select(&mut host, ["a.zip", "b.zip"]);
            tap(&mut host, char_key(";"), Mods::default());
            tap(&mut host, char_key("E"), shift);
            assert_eq!(
                node_name(&host, "footer-flash").as_deref(),
                Some("Extract one archive at a time")
            );
            assert_eq!(held.asked(), 0);
            tap(&mut host, char_key(";"), Mods::default());
            tap(&mut host, char_key("e"), Mods::default());
            assert_eq!(held.asked(), 1);
            assert_eq!(
                archive::batch_position(host.app(), crate::shell::tabs::shown_tab(host.app())),
                Some((1, 2))
            );
        },
    );
}

#[test]
fn go_chord_panel_tracks_window_width_and_stays_contained_at_large_text() {
    hosted(
        MODULE,
        "go_chord_panel_tracks_window_width_and_stays_contained_at_large_text",
        |mut host| {
            host.runtime().update(|app, _| {
                shell::saved(app).change(|s| s.tenxer_mode = true);
            });
            let _folder = open_and_focus(&mut host);

            let rect = |host: &mut Offscreen, key: &str| -> [f32; 4] {
                host.runtime()
                    .elements()
                    .into_iter()
                    .find(|e| e.key.as_deref() == Some(key))
                    .unwrap_or_else(|| panic!("expected element {key}"))
                    .target
            };

            // Standard desktop size @ default text size keeps two non-overlapping columns.
            host.runtime().set_viewport((1200.0, 760.0), 1.0);
            while host.turn() {}
            tap(&mut host, char_key("g"), Mods::default());
            let wide_panel = rect(&mut host, "footer-chord-panel");
            let wide_0 = rect(&mut host, "footer-chord-option-0");
            let wide_8 = rect(&mut host, "footer-chord-option-8");
            assert!(
                wide_0[0] + wide_0[2] <= wide_8[0] + 0.5
                    && wide_8[0] + wide_8[2] <= wide_panel[0] + wide_panel[2] + 0.5,
                "1200x760 default text should show two contained columns: panel={wide_panel:?} opt0={wide_0:?} opt8={wide_8:?}"
            );

            // Narrow 640x480 @ text_size=33 falls back to a single scrollable column inside bounds.
            host.runtime().update(|app, tx| {
                shell::saved(app).change(|s| {
                    s.text_size = strata_desktop::settings::TextSize::new(33);
                });
                shell::follow_look_tx(app, tx);
            });
            host.runtime().set_viewport((640.0, 480.0), 1.0);
            while host.turn() {}
            let narrow_panel = rect(&mut host, "footer-chord-panel");
            assert!(
                narrow_panel[0] >= -0.5
                    && narrow_panel[0] + narrow_panel[2] <= 640.0 + 0.5
                    && narrow_panel[1] >= -0.5
                    && narrow_panel[1] + narrow_panel[3] <= 480.0 + 0.5,
                "640x480 @ 33px panel overflows viewport: {narrow_panel:?}"
            );
            let first_x = rect(&mut host, "footer-chord-option-0")[0];
            for i in 0..15 {
                let opt = rect(&mut host, &format!("footer-chord-option-{i}"));
                assert!(
                    opt[0] >= narrow_panel[0] - 0.5
                        && opt[0] + opt[2] <= narrow_panel[0] + narrow_panel[2] + 0.5
                        && opt[0] + opt[2] <= 640.0 + 0.5,
                    "option {i} {opt:?} overflows narrow panel {narrow_panel:?}"
                );
                assert!(
                    (opt[0] - first_x).abs() < 0.5,
                    "option {i} {opt:?} should align in one column at x={first_x}"
                );
            }
        },
    );
}

#[test]
fn void_and_unmapped_modifier_keys_preserve_armed_chords_while_real_text_still_cancels() {
    use rune::Modifier;
    use strata_core::model::SortKey;
    use strata_desktop::keys::{Key as XkbKey, KeyPress, KeyPressParts, Modifiers, Typed};

    hosted(
        MODULE,
        "void_and_unmapped_modifier_keys_preserve_armed_chords_while_real_text_still_cancels",
        |mut host| {
            host.runtime().update(|app, _| {
                shell::saved(app).change(|s| s.tenxer_mode = true);
            });
            let _folder = open_and_focus(&mut host);
            host.app().browser().select(0, 2);
            while host.turn() {}

            // Arm `g-`, send unmapped modifier (`Modifier::Fn` press/release), `ScrollLock`,
            // and void keys (`Function(25)` and empty `Text("")`): the chord stays armed
            // without flashing "Unknown chord", and the trailing `g` completes `gg`.
            tap(&mut host, char_key("g"), Mods::default());
            assert_eq!(node_name(&host, "footer-chord-pill").as_deref(), Some("g-"));

            for ignored in [
                Key::Modifier {
                    modifier: Modifier::Fn,
                    pressed: true,
                },
                Key::Modifier {
                    modifier: Modifier::Fn,
                    pressed: false,
                },
                Key::ScrollLock,
                Key::Function(25),
                Key::Text(String::new()),
            ] {
                tap(&mut host, ignored.clone(), Mods::default());
                assert_eq!(
                    node_name(&host, "footer-chord-pill").as_deref(),
                    Some("g-"),
                    "{ignored:?} must leave armed g- chord intact"
                );
                assert_eq!(
                    node_name(&host, "footer-flash"),
                    None,
                    "{ignored:?} must not flash Unknown chord"
                );
            }

            tap(&mut host, char_key("g"), Mods::default());
            assert!(!has_key(&host, "footer-chord-pill"));
            assert_eq!(node_name(&host, "footer-flash"), None);
            assert_eq!(
                host.app().browser().focused_item().map(|(_, pos, _)| pos),
                Some(0)
            );
            assert_eq!(host.app().browser().selected_positions(0), vec![2]);

            // Same guard holds for the `,` (sort) chord before completing `, s` (sort by size).
            tap(&mut host, char_key(","), Mods::default());
            assert_eq!(node_name(&host, "footer-chord-pill").as_deref(), Some(",-"));
            tap(
                &mut host,
                Key::Modifier {
                    modifier: Modifier::Fn,
                    pressed: true,
                },
                Mods::default(),
            );
            tap(&mut host, Key::Function(25), Mods::default());
            assert_eq!(node_name(&host, "footer-chord-pill").as_deref(), Some(",-"));
            assert_eq!(node_name(&host, "footer-flash"), None);
            tap(&mut host, char_key("s"), Mods::default());
            assert!(!has_key(&host, "footer-chord-pill"));
            assert_eq!(node_name(&host, "footer-flash"), None);
            assert_eq!(
                host.app()
                    .browser()
                    .requested_column_preferences(0)
                    .map(|prefs| prefs.sort_key),
                Some(SortKey::Size)
            );

            // Real unknown keys (ASCII, composed single Unicode, and multi-char dead-key output)
            // still cancel the chord and flash "Unknown chord".
            for unknown in [char_key("z"), char_key("é"), char_key("~~")] {
                host.runtime().update(|app, _| {
                    app.tenxer.flash.clear();
                });
                while host.turn() {}
                tap(&mut host, char_key("g"), Mods::default());
                assert_eq!(node_name(&host, "footer-chord-pill").as_deref(), Some("g-"));
                tap(&mut host, unknown.clone(), Mods::default());
                assert!(
                    !has_key(&host, "footer-chord-pill"),
                    "{unknown:?} must cancel armed chord"
                );
                assert_eq!(
                    node_name(&host, "footer-flash").as_deref(),
                    Some("Unknown chord"),
                    "{unknown:?} must flash Unknown chord"
                );
            }

            // Direct chord handler check: VoidSymbol+Nothing and AltGr/lock/group modifiers
            // leave the armed chord intact, while VoidSymbol carrying typed Unicode still cancels.
            host.runtime().update(|app, _| {
                app.tenxer.flash.clear();
            });
            while host.turn() {}
            tap(&mut host, char_key("g"), Mods::default());
            assert_eq!(node_name(&host, "footer-chord-pill").as_deref(), Some("g-"));

            let parts = |key, typed| {
                KeyPress::from_parts(KeyPressParts {
                    key,
                    modifiers: Modifiers::empty(),
                    held: Modifiers::empty(),
                    typed,
                    digit: None,
                    fallback: false,
                })
            };
            host.runtime().update(|app, tx| {
                for ignored in [
                    parts(XkbKey::VoidSymbol, Typed::Nothing),
                    parts(
                        XkbKey::ISO_Level3_Shift,
                        Typed::Key(XkbKey::ISO_Level3_Shift),
                    ),
                    parts(XkbKey::Caps_Lock, Typed::Key(XkbKey::Caps_Lock)),
                    parts(XkbKey::Num_Lock, Typed::Key(XkbKey::Num_Lock)),
                    parts(XkbKey::ISO_Next_Group, Typed::Key(XkbKey::ISO_Next_Group)),
                ] {
                    assert_eq!(
                        super::chords::handle_armed_chord(app, &ignored, tx),
                        crate::commands::Outcome::Declined,
                        "{ignored:?} must be declined without cancelling chord"
                    );
                    assert_eq!(app.tenxer.armed, Some(super::ChordKind::Go));
                }
            });
            while host.turn() {}
            assert_eq!(node_name(&host, "footer-chord-pill").as_deref(), Some("g-"));
            assert_eq!(node_name(&host, "footer-flash"), None);

            host.runtime().update(|app, tx| {
                let void_with_text = parts(XkbKey::VoidSymbol, Typed::Character('é'));
                assert_eq!(
                    super::chords::handle_armed_chord(app, &void_with_text, tx),
                    crate::commands::Outcome::Ran,
                    "VoidSymbol with typed Unicode text must not be dropped as a modifier"
                );
                assert_eq!(app.tenxer.armed, None);
            });
            while host.turn() {}
            assert!(!has_key(&host, "footer-chord-pill"));
            assert_eq!(
                node_name(&host, "footer-flash").as_deref(),
                Some("Unknown chord")
            );
        },
    );
}

#[test]
fn narrow_large_text_footer_keeps_10xer_modal_indicators_inside_bounds() {
    hosted(
        MODULE,
        "narrow_large_text_footer_keeps_10xer_modal_indicators_inside_bounds",
        |mut host| {
            host.runtime().update(|app, _| {
                shell::saved(app).change(|s| s.tenxer_mode = true);
            });
            let _folder = open_and_focus(&mut host);

            // Yank an item so "Files on clipboard" appears, start visual selection across two
            // entries, and arm the `g-` chord so all modal badges are active together.
            tap(&mut host, char_key("y"), Mods::default());
            tap(&mut host, char_key("v"), Mods::default());
            tap(&mut host, char_key("j"), Mods::default());
            tap(&mut host, char_key("g"), Mods::default());
            assert!(has_key(&host, "footer-clipboard"));
            assert_eq!(
                node_name(&host, "footer-range").as_deref(),
                Some("Visual select")
            );
            assert_eq!(node_name(&host, "footer-chord-pill").as_deref(), Some("g-"));
            assert!(has_key(&host, "footer-tenxer"));

            let rect = |host: &mut Offscreen, key: &str| -> [f32; 4] {
                host.runtime()
                    .elements()
                    .into_iter()
                    .find(|e| e.key.as_deref() == Some(key))
                    .unwrap_or_else(|| panic!("expected element {key}"))
                    .target
            };

            let keys = [
                "footer-shortcuts",
                "footer-clipboard",
                "footer-range",
                "footer-count",
                "footer-chord-pill",
                "footer-tenxer",
            ];
            for text_size in [24_u32, 33] {
                host.runtime().update(|app, tx| {
                    shell::saved(app).change(|s| {
                        s.text_size = strata_desktop::settings::TextSize::new(text_size);
                    });
                    shell::follow_look_tx(app, tx);
                });
                host.runtime().set_viewport((640.0, 480.0), 1.0);
                while host.turn() {}

                let footer = rect(&mut host, "footer");
                assert!(
                    footer[0] >= -0.5 && footer[0] + footer[2] <= 640.0 + 0.5,
                    "text_size={text_size}: footer {footer:?} overflows 640px viewport"
                );
                let mut prev_right = footer[0] - 0.5;
                for key in keys {
                    let r = rect(&mut host, key);
                    assert!(
                        r[0] >= footer[0] - 0.5 && r[0] + r[2] <= footer[0] + footer[2] + 0.5,
                        "text_size={text_size}: {key} {r:?} overflows footer {footer:?}"
                    );
                    assert!(
                        r[0] + 0.5 >= prev_right,
                        "text_size={text_size}: {key} {r:?} overlaps previous item ending at {prev_right}"
                    );
                    prev_right = r[0] + r[2];
                }
                for key in ["footer-range", "footer-chord-pill", "footer-tenxer"] {
                    assert!(
                        rect(&mut host, key)[2] > 0.0,
                        "text_size={text_size}: {key} must stay visible with positive width"
                    );
                }
            }
        },
    );
}

fn click_key(host: &mut Offscreen, key: &str) {
    let target = host
        .runtime()
        .elements()
        .into_iter()
        .find(|el| el.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("expected element {key}"))
        .target;
    let (cx, cy) = (target[0] + target[2] * 0.5, target[1] + target[3] * 0.5);
    host.runtime().pointer_down(cx, cy);
    while host.turn() {}
    host.runtime().pointer_up(cx, cy);
    while host.turn() {}
}

pub(super) fn save_bookmark(letter: char, path: &std::path::Path) {
    glib::MainContext::default()
        .block_on(strata_fs::services::letter_bookmarks::set(
            letter,
            path.to_path_buf(),
        ))
        .expect("save bookmark");
}

pub(super) fn focus_listing(host: &mut Offscreen) {
    host.runtime().update(|app: &mut App, tx: &mut Tx| {
        let view = shell::view_focus(app).expect("a view").to_owned();
        tx.focus(view, true);
    });
    while host.turn() {}
}

pub(super) fn wait_for_probe_completion(
    host: &mut Offscreen,
    target: &std::path::Path,
    gate: &strata_test_support::Gate,
) {
    let done = Rc::new(std::cell::Cell::new(false));
    let done_flag = Rc::clone(&done);
    let later = host.app().later();
    let probe_path = target.to_path_buf();
    glib::MainContext::default().spawn_local(async move {
        let _ = strata_fs::adapters::probes::folder(&probe_path).await;
        later.then(move |_, _| {
            done_flag.set(true);
            false
        });
    });
    gate.release();
    assert!(
        host.run_until(PATIENCE, |_| done.get()),
        "bookmark probe did not resolve after releasing gate"
    );
    while host.turn() {}
}

#[test]
fn pending_bookmark_jump_cancels_immediately_on_focus_loss_before_probe_resolves() {
    use strata_fs::adapters::{FsOp, FsQuirks, Quirks};

    #[derive(Clone, Copy, Debug)]
    enum FocusLoss {
        Sidebar,
        LocationBar,
        HeaderButton,
        WindowBlur,
    }

    hosted(
        MODULE,
        "pending_bookmark_jump_cancels_immediately_on_focus_loss_before_probe_resolves",
        |mut host| {
            host.runtime().update(|app, _| {
                shell::saved(app).change(|s| s.tenxer_mode = true);
            });
            let origin = open_and_focus(&mut host);
            assert!(host.run_until(PATIENCE, |h| has_key(h, "sidebar-place-home")));

            let tree = tempfile::tempdir().expect("target tree");
            let target = tree.path().join("target");
            std::fs::create_dir(&target).expect("target folder");
            save_bookmark('a', &target);

            for loss in [
                FocusLoss::Sidebar,
                FocusLoss::LocationBar,
                FocusLoss::HeaderButton,
                FocusLoss::WindowBlur,
            ] {
                focus_listing(&mut host);
                let gate = strata_test_support::Gate::default();
                let _quirks = FsQuirks::install(
                    tree.path(),
                    Quirks {
                        before: vec![(FsOp::FolderStamp, "target", 0, gate.racer())],
                        ..Quirks::default()
                    },
                );
                let generation = host.app().browser().navigation_generation();

                tap(&mut host, char_key("'"), Mods::default());
                tap(&mut host, char_key("a"), Mods::default());
                assert!(
                    host.run_until(PATIENCE, |_| gate.reached()),
                    "{loss:?}: probe should reach folder check"
                );
                assert!(host.app().tenxer.bookmark_pending);
                assert_eq!(node_name(&host, "footer-chord-pill").as_deref(), Some("'-"));

                // Move focus out of the listing with no keypress while the probe is in flight.
                match loss {
                    FocusLoss::Sidebar => {
                        host.runtime().update(|_, tx| {
                            tx.focus("sidebar-place-home", true);
                        });
                        while host.turn() {}
                    }
                    FocusLoss::LocationBar => click_key(&mut host, "location-crumbs-space"),
                    FocusLoss::HeaderButton => {
                        host.runtime().update(|_, tx| {
                            tx.focus("header-settings", true);
                        });
                        while host.turn() {}
                    }
                    FocusLoss::WindowBlur => {
                        host.runtime().update(|_, tx| tx.blur());
                        while host.turn() {}
                    }
                }

                let mut focused_away = None;
                host.runtime().update(|_, tx| {
                    focused_away = tx.focused().map(str::to_owned);
                });
                assert_ne!(
                    focused_away.as_deref(),
                    shell::view_focus(host.app()),
                    "{loss:?}: focus should have left the listing"
                );

                assert!(
                    !host.app().tenxer.bookmark_pending,
                    "{loss:?}: pending jump must cancel immediately on focus loss"
                );
                assert!(
                    !has_key(&host, "footer-chord-pill"),
                    "{loss:?}: footer chord indicator must clear on focus loss"
                );

                // Refocus the listing before the probe completes and verify no stale jump runs.
                focus_listing(&mut host);
                let mut focused = None;
                host.runtime().update(|_, tx| {
                    focused = tx.focused().map(str::to_owned);
                });
                assert_eq!(
                    focused.as_deref(),
                    shell::view_focus(host.app()),
                    "{loss:?}: listing should regain focus before probe resolves"
                );

                wait_for_probe_completion(&mut host, &target, &gate);
                assert_eq!(
                    host.app().browser().active_location(),
                    Some(Location::local(origin.path())),
                    "{loss:?}: refocusing before probe completion must not execute stale jump"
                );
                assert_eq!(
                    host.app().browser().navigation_generation(),
                    generation,
                    "{loss:?}: navigation generation must not advance"
                );
            }
        },
    );
}

#[test]
fn pending_bookmark_jump_navigates_when_focus_stays_in_listing() {
    use strata_fs::adapters::{FsOp, FsQuirks, Quirks};

    hosted(
        MODULE,
        "pending_bookmark_jump_navigates_when_focus_stays_in_listing",
        |mut host| {
            host.runtime().update(|app, _| {
                shell::saved(app).change(|s| s.tenxer_mode = true);
            });
            let _origin = open_and_focus(&mut host);

            let tree = tempfile::tempdir().expect("target tree");
            let target = tree.path().join("target");
            std::fs::create_dir(&target).expect("target folder");
            save_bookmark('a', &target);

            let gate = strata_test_support::Gate::default();
            let _quirks = FsQuirks::install(
                tree.path(),
                Quirks {
                    before: vec![(FsOp::FolderStamp, "target", 0, gate.racer())],
                    ..Quirks::default()
                },
            );

            tap(&mut host, char_key("'"), Mods::default());
            tap(&mut host, char_key("a"), Mods::default());
            assert!(host.run_until(PATIENCE, |_| gate.reached()));
            while host.turn() {}
            assert!(host.app().tenxer.bookmark_pending);
            assert_eq!(node_name(&host, "footer-chord-pill").as_deref(), Some("'-"));

            gate.release();
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().browser().active_location() == Some(Location::local(&target))
                }),
                "pending bookmark jump should navigate when focus remains in the listing"
            );
            while host.turn() {}
            assert!(!host.app().tenxer.bookmark_pending);
            assert!(!has_key(&host, "footer-chord-pill"));
        },
    );
}

#[test]
fn browser_go_chord_panel_lists_trash_network_and_pin_steps() {
    hosted(
        MODULE,
        "browser_go_chord_panel_lists_trash_network_and_pin_steps",
        |mut host| {
            host.runtime().update(|app, _| {
                shell::saved(app).change(|s| s.tenxer_mode = true);
            });
            let _folder = open_and_focus(&mut host);

            tap(&mut host, char_key("g"), Mods::default());
            assert_eq!(host.app().tenxer.armed, Some(super::ChordKind::Go));
            assert!(has_key(&host, "footer-chord-panel"));
            let labels: Vec<&str> = host
                .app()
                .tenxer
                .chord
                .armed()
                .expect("g chord armed")
                .options
                .iter()
                .map(|option| option.label.as_str())
                .collect();
            for expected in ["First item", "Trash", "Network", "Pin / unpin folder"] {
                assert!(
                    labels.contains(&expected),
                    "browser g chord must list {expected:?}, got {labels:?}"
                );
            }
        },
    );
}
