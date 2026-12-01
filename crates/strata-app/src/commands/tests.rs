// SPDX-License-Identifier: MIT

use rune::{Key, KeyEvent, Mods, Tx};
use strata_components::contract::Rect;
use strata_core::model::Location;
use strata_desktop::{
    keys::{Map, Modifiers, SHORTCUT_MODIFIERS},
    settings::{KeymapOverrides, Preferences},
};

use super::{On, Outcome, Reads, Stage, bound, has, run};
use crate::{
    App,
    host::offscreen::Offscreen,
    menus::{self, Request},
    shell,
    slots::{Entry, View},
    test_support::{PATIENCE, fixture, hosted, hosted_after, send_key},
};

const MODULE: &str = "commands::tests";

macro_rules! in_each_view {
    ($run:ident: $($mode:literal => $test:ident,)*) => {
        $(
            #[test]
            fn $test() {
                $run($mode, stringify!($test));
            }
        )*

        #[test]
        fn every_registered_view_has_this_test() {
            crate::commands::tests::assert_each_view_answers_to_one_of(&[$($mode,)*]);
        }
    };
}

mod menu_key;
mod nav_jumps;
mod navigate_up;
mod places;
mod refresh_anchor;
mod refresh_scope;
mod routing;
mod structural_aliases;
mod views;
mod wake;

fn assert_each_view_answers_to_one_of(modes: &[&str]) {
    let views: Vec<_> = crate::PARTS.iter().filter_map(Entry::view).collect();
    let tests_of = |view: &&View<App>| modes.iter().filter(|mode| (view.shows)(mode)).count();
    assert_eq!(
        views.iter().map(tests_of).collect::<Vec<_>>(),
        vec![1; modes.len()],
        "each registered view answers to one of {modes:?}, and each of those is a view"
    );
}

/// Opens the fixture and waits for the browser to list it.
fn listed(host: &mut Offscreen) -> tempfile::TempDir {
    let folder = fixture();
    host.app().open(Location::local(folder.path()));
    let counted = |host: &Offscreen| host.app().browser().column_entry_counts(0).is_some();
    assert!(host.run_until(PATIENCE, counted), "the folder's listing");
    while host.turn() {}
    folder
}

/// A key with its modifiers held, as a keyboard sends one.
fn press(host: &mut Offscreen, key: Key, mods: Mods) {
    send_key(host, KeyEvent { key, mods });
    while host.turn() {}
}

fn act<T>(host: &mut Offscreen, act: impl FnOnce(&mut App, &mut Tx) -> T) -> T {
    let mut said = None;
    host.runtime().update(|app, tx| said = Some(act(app, tx)));
    while host.turn() {}
    said.expect("the update ran")
}

#[test]
fn refresh_is_read_with_any_modifiers_held_as_the_gtk_stage_reads_it() {
    hosted(
        MODULE,
        "refresh_is_read_with_any_modifiers_held_as_the_gtk_stage_reads_it",
        |mut host| {
            let _folder = listed(&mut host);
            let copied = host.app().rows_copied();
            let held = Mods {
                shift: true,
                cmd: true,
                ctrl: true,
                ..Mods::default()
            };

            press(&mut host, Key::Function(5), held);

            let read_again = host.run_until(PATIENCE, |host| host.app().rows_copied() > copied);
            assert!(read_again, "Ctrl+Shift+F5 read nothing");
        },
    );
}

#[test]
fn the_catalogs_map_follows_the_saved_10xer_mode() {
    hosted_after(
        MODULE,
        "the_catalogs_map_follows_the_saved_10xer_mode",
        || {
            let file = strata_core::storage::config_directory().join("settings.toml");
            std::fs::create_dir_all(file.parent().expect("a folder")).expect("settings folder");
            let saved = "mode = \"theme\"\ntheme = \"azure-glow\"\ntenxer_mode = true\n";
            std::fs::write(file, saved).expect("settings");
        },
        |mut host| {
            while host.turn() {}
            assert_eq!(Map::active(), Map::Tenxer);

            act(&mut host, |app, _| {
                shell::saved(app).change(|settings| settings.tenxer_mode = false);
            });
            press(&mut host, Key::Function(9), Mods::default());

            assert_eq!(Map::active(), Map::Default);
        },
    );
}

#[test]
fn a_saved_keymap_rebinds_a_command_and_a_change_to_it_applies() {
    hosted_after(
        MODULE,
        "a_saved_keymap_rebinds_a_command_and_a_change_to_it_applies",
        || {
            let file = strata_core::storage::config_directory().join("settings.toml");
            std::fs::create_dir_all(file.parent().expect("a folder")).expect("settings folder");
            let saved = "[keymap.default]\ntoggle_hidden_files = [\"<Control>j\"]\n";
            std::fs::write(file, saved).expect("settings");
        },
        |mut host| {
            let _folder = listed(&mut host);
            // A window built later and closed since, as a folder chooser is, took the
            // catalog's source with it.
            drop(super::Live::registered(&Preferences::default(), None));
            let ctrl = Mods {
                ctrl: true,
                ..Mods::default()
            };
            let hidden_shown = |host: &Offscreen| host.app().browser().preferences().show_hidden;

            press(&mut host, Key::Command('h'), ctrl);
            assert!(!hidden_shown(&host), "the shipped key still answers");
            press(&mut host, Key::Command('j'), ctrl);
            assert!(hidden_shown(&host), "the saved key does not answer");

            act(&mut host, |app, _| {
                shell::saved(app).change(|settings| settings.keymap = KeymapOverrides::default());
            });
            press(&mut host, Key::Command('j'), ctrl);
            assert!(hidden_shown(&host), "the removed key still answers");
            press(&mut host, Key::Command('h'), ctrl);
            assert!(!hidden_shown(&host), "the shipped key is not back");
        },
    );
}

#[test]
fn a_command_runs_by_its_name_as_it_does_by_its_key() {
    hosted(
        MODULE,
        "a_command_runs_by_its_name_as_it_does_by_its_key",
        |mut host| {
            let _folder = listed(&mut host);
            let shown = |host: &Offscreen| host.app().browser().preferences().show_hidden;
            let before = shown(&host);

            let row = act(&mut host, |app, tx| run(app, "hidden", On::Column(0), tx));
            assert_eq!((row, shown(&host)), (Outcome::Ran, !before));

            let ctrl = Mods {
                cmd: true,
                ctrl: true,
                ..Mods::default()
            };
            press(&mut host, Key::Command('h'), ctrl);
            assert_eq!(shown(&host), before, "the key ran the same command");

            let unknown = act(&mut host, |app, tx| run(app, "no-such", On::Focus, tx));
            assert_eq!((unknown, shown(&host)), (Outcome::Declined, before));
        },
    );
}

#[test]
fn under_an_open_menu_the_chains_commands_wait_and_refresh_still_runs() {
    hosted(
        MODULE,
        "under_an_open_menu_the_chains_commands_wait_and_refresh_still_runs",
        |mut host| {
            let _folder = listed(&mut host);
            let shown = |host: &Offscreen| host.app().browser().preferences().show_hidden;
            let before = shown(&host);
            let ctrl = Mods {
                cmd: true,
                ctrl: true,
                ..Mods::default()
            };
            act(&mut host, |app, tx| {
                let folder = Request {
                    depth: 0,
                    entry: None,
                    anchor: Rect::new(40.0, 80.0, 0.0, 0.0),
                };
                menus::open(app, folder, tx);
            });
            assert!(host.app().menu.state.is_open());

            press(&mut host, Key::Command('h'), ctrl);
            assert_eq!(shown(&host), before, "Ctrl+H waited under the menu");

            let copied = host.app().rows_copied();
            press(&mut host, Key::Function(5), Mods::default());
            let read_again = host.run_until(PATIENCE, |host| host.app().rows_copied() > copied);
            assert!(read_again, "F5 read nothing under the menu");
        },
    );
}

#[test]
fn the_headers_buttons_wait_for_the_parts_that_own_their_commands() {
    hosted(
        MODULE,
        "the_headers_buttons_wait_for_the_parts_that_own_their_commands",
        |host| {
            let inert: Vec<&str> = shell::header_commands()
                .filter(|command| !has(host.app(), command))
                .collect();
            assert!(inert.is_empty(), "every header button is wired: {inert:?}");
        },
    );
}

#[test]
fn the_keys_a_command_answers_are_listed_with_their_catalog_command_and_stage() {
    hosted(
        MODULE,
        "the_keys_a_command_answers_are_listed_with_their_catalog_command_and_stage",
        |host| {
            let mut refresh = Vec::new();
            for key in bound(host.app()) {
                let Reads::Commands(matchers) = key.reads else {
                    continue;
                };
                for matcher in *matchers {
                    assert_eq!(Some(matcher.command()), key.command, "{}", key.id);
                }
                if key.id == "refresh" {
                    refresh.push((key.stage, matchers[0].map(), matchers[0].ignored()));
                }
            }
            assert_eq!(
                refresh,
                [
                    (Stage::FileCommands, None, SHORTCUT_MODIFIERS),
                    (Stage::AfterYield, None, Modifiers::empty()),
                ]
            );
        },
    );
}

#[test]
fn arrow_scope_toggles_in_default_mode_and_stays_blocked_over_rename_modals_and_10xer() {
    hosted(
        MODULE,
        "arrow_scope_toggles_in_default_mode_and_stays_blocked_over_rename_modals_and_10xer",
        |mut host| {
            let _folder = listed(&mut host);
            act(&mut host, |app, tx| {
                let view = shell::view_focus(app).expect("a shown view");
                tx.focus(view, true);
            });
            let ctrl = Mods {
                ctrl: true,
                ..Mods::default()
            };
            let arrow_scope_key = Key::Text("\\".to_owned());

            assert!(!shell::preferences(host.app()).arrow_navigation_scoped);
            press(&mut host, arrow_scope_key.clone(), ctrl);
            assert!(
                shell::preferences(host.app()).arrow_navigation_scoped,
                "Ctrl+\\ enables Keep arrows in file list"
            );

            // Inline rename keeps focus and ignores Ctrl+\.
            press(&mut host, Key::Down, Mods::default());
            press(&mut host, Key::Function(2), Mods::default());
            assert!(host.app().rename.state.is_open(), "F2 opens inline rename");
            press(&mut host, arrow_scope_key.clone(), ctrl);
            assert!(
                host.app().rename.state.is_open(),
                "Ctrl+\\ leaves inline rename open"
            );
            assert!(
                shell::preferences(host.app()).arrow_navigation_scoped,
                "Ctrl+\\ does not toggle arrow scope during inline rename"
            );
            press(&mut host, Key::Escape, Mods::default());
            assert!(!host.app().rename.state.is_open());

            // Modal dialog (permanent delete via Shift+Delete) blocks Ctrl+\.
            press(
                &mut host,
                Key::Delete,
                Mods {
                    shift: true,
                    ..Mods::default()
                },
            );
            let modal_open = |host: &mut Offscreen| {
                act(host, |app, tx| {
                    matches!(
                        super::Situation::of(app, tx).holds(),
                        Some(super::Holds::Modal { .. })
                    )
                })
            };
            assert!(
                modal_open(&mut host),
                "Shift+Delete opens confirmation modal"
            );
            press(&mut host, arrow_scope_key.clone(), ctrl);
            assert!(
                modal_open(&mut host),
                "Ctrl+\\ leaves the confirmation modal open"
            );
            assert!(
                shell::preferences(host.app()).arrow_navigation_scoped,
                "Ctrl+\\ does not toggle arrow scope over a modal dialog"
            );
            press(&mut host, Key::Escape, Mods::default());
            assert!(!modal_open(&mut host));

            // 10xer mode swallows default Ctrl+\ without mutating the preference.
            act(&mut host, |app, _| {
                shell::saved(app).change(|saved| saved.tenxer_mode = true);
                shell::live_keys(app).follow(shell::preferences(app));
            });
            press(&mut host, arrow_scope_key, ctrl);
            assert!(
                shell::preferences(host.app()).arrow_navigation_scoped,
                "default Ctrl+\\ stays inert in 10xer mode"
            );
        },
    );
}

fn wait_location(host: &mut Offscreen, target: &Location, why: &str) {
    assert!(
        host.run_until(PATIENCE, |h| {
            h.app().browser().active_location() == Some(target.clone())
        }),
        "{why}"
    );
    while host.turn() {}
}

fn focus_listing(host: &mut Offscreen) {
    act(host, |app, tx| {
        let view = shell::view_focus(app).expect("a shown view");
        tx.focus(view, true);
    });
}

fn assert_default_table_overrides_work_in_default_mode(
    host: &mut Offscreen,
    root: &Location,
    sub: &Location,
) {
    let hidden = |h: &Offscreen| h.app().browser().preferences().show_hidden;
    let ctrl = Mods {
        ctrl: true,
        cmd: true,
        ..Mods::default()
    };
    let alt = Mods {
        alt: true,
        ..Mods::default()
    };

    press(host, Key::Function(9), Mods::default());
    assert!(hidden(host), "default F9 toggles hidden files on");
    press(host, Key::Command('h'), ctrl);
    assert!(!hidden(host), "default Ctrl+H toggles hidden files off");

    press(host, Key::Function(7), Mods::default());
    wait_location(host, root, "default F7 navigates back to root");
    press(host, Key::Function(8), Mods::default());
    wait_location(host, sub, "default F8 navigates forward to sub");

    press(host, Key::Left, alt);
    wait_location(host, root, "default Alt+Left navigates back to root");
    press(host, Key::Right, alt);
    wait_location(host, sub, "default Alt+Right navigates forward to sub");
}

fn assert_default_table_overrides_stay_inert_in_10xer_mode(
    host: &mut Offscreen,
    root: &Location,
    sub: &Location,
) {
    let hidden = |h: &Offscreen| h.app().browser().preferences().show_hidden;
    let shift = Mods {
        shift: true,
        ..Mods::default()
    };
    let ctrl = Mods {
        ctrl: true,
        cmd: true,
        ..Mods::default()
    };
    let alt = Mods {
        alt: true,
        ..Mods::default()
    };

    // Default-only overrides stay inert in the 10xer listing while 10xer keys still work.
    press(host, Key::Function(9), Mods::default());
    assert!(!hidden(host), "default F9 must not fire in 10xer mode");
    press(host, Key::Text(".".to_owned()), Mods::default());
    assert!(hidden(host), "10xer . still toggles hidden files on");
    press(host, Key::Command('h'), ctrl);
    assert!(!hidden(host), "10xer Ctrl+H still toggles hidden files off");

    press(host, Key::Function(7), Mods::default());
    assert_eq!(
        host.app().browser().active_location(),
        Some(sub.clone()),
        "default F7 must not navigate back in 10xer mode"
    );
    press(host, Key::Text("H".to_owned()), shift);
    wait_location(host, root, "10xer Shift+H still navigates back to root");

    press(host, Key::Function(8), Mods::default());
    assert_eq!(
        host.app().browser().active_location(),
        Some(root.clone()),
        "default F8 must not navigate forward in 10xer mode"
    );
    press(host, Key::Text("L".to_owned()), shift);
    wait_location(host, sub, "10xer Shift+L still navigates forward to sub");

    // Non-typed 10xer bindings still work from header focus while default-only overrides do not.
    act(host, |_, tx| tx.focus("header-sidebar-toggle", true));
    press(host, Key::Function(9), Mods::default());
    assert!(!hidden(host), "default F9 stays inert from header in 10xer");
    press(host, Key::Command('h'), ctrl);
    assert!(hidden(host), "10xer Ctrl+H works from header");
    press(host, Key::Left, alt);
    wait_location(host, root, "10xer Alt+Left works from header");
    press(host, Key::Right, alt);
    wait_location(host, sub, "10xer Alt+Right works from header");
}

#[test]
fn default_table_overrides_for_hidden_and_history_stay_inert_in_10xer_mode() {
    hosted_after(
        MODULE,
        "default_table_overrides_for_hidden_and_history_stay_inert_in_10xer_mode",
        || {
            let file = strata_core::storage::config_directory().join("settings.toml");
            std::fs::create_dir_all(file.parent().expect("a folder")).expect("settings folder");
            let saved = concat!(
                "[keymap.default]\n",
                "toggle_hidden_files = [\"<Control>h\", \"<Control>period\", \"F9\"]\n",
                "history_back = [\"<Alt>Left\", \"F7\"]\n",
                "history_forward = [\"<Alt>Right\", \"F8\"]\n",
            );
            std::fs::write(file, saved).expect("settings");
        },
        |mut host| {
            let folder = listed(&mut host);
            let root = Location::local(folder.path());
            let sub = Location::local(folder.path().join("documents"));
            host.app().browser().navigate(sub.clone());
            wait_location(&mut host, &sub, "navigated into documents");
            focus_listing(&mut host);

            assert_default_table_overrides_work_in_default_mode(&mut host, &root, &sub);

            act(&mut host, |app, _| {
                shell::saved(app).change(|saved| saved.tenxer_mode = true);
                shell::live_keys(app).follow(shell::preferences(app));
            });
            focus_listing(&mut host);

            assert_default_table_overrides_stay_inert_in_10xer_mode(&mut host, &root, &sub);
        },
    );
}
