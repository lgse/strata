// SPDX-License-Identifier: MIT

use std::{path::PathBuf, time::Duration};

use rune::{Key, KeyEvent, Mods, Tx};
use serde_json::Value;
use strata_fs::app::VisibleDepths;

use crate::{
    App, columns,
    host::offscreen::Offscreen,
    shell,
    test_support::{
        PATIENCE, fixture, send_key,
        view::{self, Shape, browser_holds, hosted_with, idle, open, press, seen, wait},
    },
};

const MODULE: &str = "appearance::tests";
const NONE_OPENS: Duration = columns::MIRROR_WAIT.saturating_mul(3);
const BUTTON: &str = "header-appearance";

const ICONS: Shape = Shape {
    described: "Icons view",
    list: "grid",
    entry: "grid-cell",
};

const LIST: Shape = Shape {
    described: "List view",
    list: "list",
    entry: "list-item",
};

fn ctrl() -> Mods {
    Mods {
        ctrl: true,
        cmd: true,
        ..Mods::default()
    }
}

fn alt() -> Mods {
    Mods {
        alt: true,
        ..Mods::default()
    }
}

fn assert_shown(host: &Offscreen, mode: &str) {
    assert!(
        shell::shown_view(host.app()).is_some_and(|view| (view.shows)(mode)),
        "expected {mode}"
    );
}

fn rechecks(host: &Offscreen) -> VisibleDepths {
    host.app().browser().freshness_input().scope
}

fn settings_file() -> PathBuf {
    strata_core::storage::config_directory().join("settings.toml")
}

fn wait_saved(host: &mut Offscreen, line: &str) {
    let reached = host.run_until(PATIENCE, |_| {
        std::fs::read_to_string(settings_file()).is_ok_and(|text| text.contains(line))
    });
    assert!(reached, "settings.toml to say {line}");
}

fn open_in_columns(host: &mut Offscreen, folder: &std::path::Path) {
    host.app().open(strata_core::model::Location::local(folder));
    let browser = host.app().browser().clone();
    let listed = host.run_until(PATIENCE, |_| {
        browser
            .column_snapshot(0)
            .is_some_and(|column| !column.loading)
    });
    assert!(listed, "folder to be listed");
    idle(host);
}

fn node(host: &Offscreen, key: &str) -> Option<Value> {
    let tree = host.tree();
    view::all(&tree, &|node| node["key"] == key)
        .into_iter()
        .next()
        .cloned()
}

fn has_state(node: &Value, state: &str) -> bool {
    node["states"]
        .as_array()
        .is_some_and(|states| states.iter().any(|seen| seen == state))
}

fn focused(host: &mut Offscreen) -> Option<String> {
    let mut said = None;
    host.runtime()
        .update(|_: &mut App, tx: &mut Tx| said = tx.focused().map(str::to_owned));
    idle(host);
    said
}

fn focus(host: &mut Offscreen, key: &'static str) {
    host.runtime()
        .update(move |_: &mut App, tx: &mut Tx| tx.focus(key, true));
    idle(host);
}

fn return_on(host: &mut Offscreen, key: &'static str) {
    focus(host, key);
    press(host, Key::Enter, Mods::default());
}

fn popover_open(host: &Offscreen) -> bool {
    node(host, "appearance-columns").is_some()
}

fn open_popover(host: &mut Offscreen) {
    return_on(host, BUTTON);
    assert!(
        host.run_until(PATIENCE, popover_open),
        "Return on Appearance opened its popover"
    );
    idle(host);
}

fn wait_popover_closed(host: &mut Offscreen, after: &str) {
    assert!(
        host.run_until(PATIENCE, |host| !popover_open(host)),
        "{after} closed the popover"
    );
}

#[test]
fn a_view_key_shows_that_view_of_the_open_folder_and_saves_it() {
    hosted_with(
        MODULE,
        "list",
        String::new(),
        "a_view_key_shows_that_view_of_the_open_folder_and_saves_it",
        |mut host| {
            let folder = fixture();
            open(&mut host, LIST, folder.path());
            press(&mut host, Key::End, Mods::default());
            let held = browser_holds(&host);
            assert_eq!(held.1.as_deref(), Some("todo.txt"));
            assert_eq!(rechecks(&host), VisibleDepths::Active);

            for (digit, name, mode, shape, scope) in [
                ('2', "Icons", "icons", Some(ICONS), VisibleDepths::Active),
                ('1', "Columns", "columns", None, VisibleDepths::All),
                ('3', "List", "list", Some(LIST), VisibleDepths::Active),
            ] {
                press(&mut host, Key::Command(digit), ctrl());
                assert_shown(&host, mode);
                assert_eq!(browser_holds(&host), held, "{name}");
                assert_eq!(rechecks(&host), scope, "{name}");
                wait_saved(&mut host, &format!("browser_mode = \"{mode}\""));
                let Some(shape) = shape else { continue };
                let view = wait(&mut host, shape, "switched view listing", |seen| {
                    seen.entries.len() == 5
                });
                assert_eq!(view.selected, ["todo.txt"], "{name}");
                assert_eq!(view.focused.as_deref(), Some("todo.txt"), "{name}");
                assert!(view.keyboard, "{name} has the keyboard");
            }
        },
    );
}

#[test]
fn unmirrored_columns_round_trip_through_list_and_icons_keeps_unchanged_child() {
    let saved = "columns_mirror_selection = false\n".to_owned();
    let name = "unmirrored_columns_round_trip_through_list_and_icons_keeps_unchanged_child";
    hosted_with(MODULE, "columns", saved, name, |mut host| {
        let folder = fixture();
        open_in_columns(&mut host, folder.path());
        let browser = host.app().browser().clone();

        press(&mut host, Key::Down, Mods::default());
        assert_eq!(browser_holds(&host).0, ["documents"]);
        press(&mut host, Key::Enter, Mods::default());
        assert!(
            host.run_until(PATIENCE, |_| {
                browser
                    .column_snapshot(1)
                    .is_some_and(|column| !column.loading)
            }),
            "documents child column to open"
        );
        press(&mut host, Key::Left, Mods::default());
        press(&mut host, Key::Up, Mods::default());
        idle(&mut host);
        assert_eq!(browser_holds(&host).0, ["archive"]);
        assert_eq!(
            browser.location_at(1).map(|l| l.display_name()),
            Some("documents".to_owned())
        );

        // Unchanged round-trip through List and Icons keeps the open child column.
        for (digit, mode) in [('3', "list"), ('2', "icons"), ('1', "columns")] {
            press(&mut host, Key::Command(digit), ctrl());
            assert_shown(&host, mode);
            idle(&mut host);
        }
        assert_eq!(browser_holds(&host).0, ["archive"]);
        assert_eq!(
            browser.location_at(1).map(|l| l.display_name()),
            Some("documents".to_owned())
        );

        // Changing selection in List and moving back closes the mismatched child on return.
        press(&mut host, Key::Command('3'), ctrl());
        press(&mut host, Key::Down, Mods::default());
        press(&mut host, Key::Up, Mods::default());
        idle(&mut host);
        press(&mut host, Key::Command('1'), ctrl());
        idle(&mut host);
        assert_eq!(browser.location_at(1), None);
        assert_eq!(browser_holds(&host).0, ["archive"]);
    });
}

#[test]
fn returning_to_columns_respects_mirroring_and_load_cursor() {
    let name = "returning_to_columns_respects_mirroring_and_load_cursor";
    let saved = "columns_mirror_selection = false\n".to_owned();
    hosted_with(MODULE, "list", saved, name, |mut host| {
        let folder = fixture();
        open(&mut host, LIST, folder.path());
        press(&mut host, Key::Down, Mods::default());
        assert_eq!(seen(&host, LIST).selected, ["documents"]);
        let browser = host.app().browser().clone();

        // Unmirrored: switching to Columns does not open the selected folder.
        press(&mut host, Key::Command('1'), ctrl());
        host.run_until(NONE_OPENS, |_| browser.location_at(1).is_some());
        idle(&mut host);
        assert_eq!(browser.location_at(1), None);
        assert_eq!(browser_holds(&host).0, ["documents"]);

        // Mirrored: switching to Columns opens the selected folder.
        press(&mut host, Key::Command('3'), ctrl());
        host.runtime().update(|app, _| {
            shell::saved(app).change(|s| s.columns_mirror_selection = true);
            shell::follow_look(app);
        });
        idle(&mut host);
        press(&mut host, Key::Command('1'), ctrl());
        host.run_until(PATIENCE, |_| browser.location_at(1).is_some());
        idle(&mut host);
        assert_eq!(
            browser.location_at(1).map(|l| l.display_name()),
            Some("documents".to_owned())
        );

        // Entering a child and stepping back up leaves a load cursor: returning to Columns opens no child.
        press(&mut host, Key::Command('3'), ctrl());
        press(&mut host, Key::Enter, Mods::default());
        wait(&mut host, LIST, "documents", |s| s.entries.len() == 3);
        press(&mut host, Key::Up, alt());
        wait(&mut host, LIST, "root again", |s| {
            s.entries.len() == 5 && !s.selected.is_empty()
        });
        idle(&mut host);
        assert!(browser.selection_is_load_cursor());
        press(&mut host, Key::Command('1'), ctrl());
        host.run_until(NONE_OPENS, |_| browser.location_at(1).is_some());
        idle(&mut host);
        assert_eq!(browser.location_at(1), None);
        assert_eq!(browser_holds(&host).0, ["documents"]);
    });
}

#[test]
fn a_mirror_waiting_when_another_view_shows_opens_no_column() {
    let name = "a_mirror_waiting_when_another_view_shows_opens_no_column";
    hosted_with(MODULE, "columns", String::new(), name, |mut host| {
        let folder = fixture();
        open_in_columns(&mut host, folder.path());
        let browser = host.app().browser().clone();
        assert_eq!(browser_holds(&host).1.as_deref(), Some("archive"));

        // Rune frames alone: no GLib turn between the keys, so the mirror's wall-clock wait cannot
        // end before Icons shows.
        for (key, mods) in [(Key::Down, Mods::default()), (Key::Command('2'), ctrl())] {
            send_key(&mut host, KeyEvent { key, mods });
            host.runtime().frame(1.0 / 60.0);
        }
        idle(&mut host);
        assert_shown(&host, "icons");
        host.run_until(NONE_OPENS, |_| browser.location_at(1).is_some());

        assert_eq!(browser.location_at(1), None);
        assert_eq!(browser_holds(&host).0, ["documents"]);
    });
}

#[test]
fn a_folder_comes_back_by_back_or_parent_where_another_view_left_it() {
    let name = "a_folder_comes_back_by_back_or_parent_where_another_view_left_it";
    hosted_with(MODULE, "list", String::new(), name, |mut host| {
        let folder = fixture();
        open(&mut host, LIST, folder.path());

        for key in [Key::Left, Key::Up] {
            press(&mut host, Key::End, Mods::default());
            assert_eq!(seen(&host, LIST).selected, ["todo.txt"]);

            press(&mut host, Key::Command('2'), ctrl());
            press(&mut host, Key::Home, Mods::default());
            press(&mut host, Key::Right, Mods::default());
            assert_eq!(seen(&host, ICONS).focused.as_deref(), Some("documents"));
            press(&mut host, Key::Enter, Mods::default());
            wait(&mut host, ICONS, "documents in Icons", |s| {
                s.entries.len() == 3
            });

            press(&mut host, Key::Command('3'), ctrl());
            wait(&mut host, LIST, "documents in List", |s| {
                s.entries.len() == 3
            });
            press(&mut host, key.clone(), alt());
            wait(&mut host, LIST, "root again", |s| {
                s.entries.len() == 5 && !s.selected.is_empty()
            });
            idle(&mut host);
            let back = seen(&host, LIST);
            assert_eq!(back.selected, ["documents"], "{key:?}");
            assert_eq!(back.focused.as_deref(), Some("documents"), "{key:?}");
            assert_eq!(browser_holds(&host).0, ["documents"], "{key:?}");
        }
    });
}

mod density;
mod first_visit;
mod popover;
mod text_size;
mod thumbnails;
mod wheel;
