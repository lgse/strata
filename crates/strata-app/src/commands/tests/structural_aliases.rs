// SPDX-License-Identifier: MIT

//! Structural key aliases (`escape`, `activate`, `focus_next`, `focus_previous`, arrows) across
//! file views, sidebar, header, modal dialogs, context menus, popovers, Settings, and F1.

use rune::{Key, Mods};
use strata_core::model::Location;
use strata_desktop::keys::{
    Binding, Command, Key as DesktopKey, Map,
    bindings::{DOWN, ENTER, ESCAPE, FOCUS_NEXT, FOCUS_PREVIOUS, LEFT, RIGHT, UP},
};

use super::{act, listed, press};
use crate::{
    host::offscreen::Offscreen,
    shell,
    test_support::{PATIENCE, hosted},
};

const MODULE: &str = "commands::tests::structural_aliases";

fn ctrl() -> Mods {
    Mods {
        ctrl: true,
        cmd: true,
        ..Mods::default()
    }
}

fn shift() -> Mods {
    Mods {
        shift: true,
        ..Mods::default()
    }
}

fn idle(host: &mut Offscreen) {
    while host.turn() {
        host.runtime().settle_all();
    }
}

fn set_extra(host: &mut Offscreen, command: Command, added: &[Binding]) {
    act(host, |app, _| {
        shell::saved(app).change(|settings| {
            for map in [Map::Default, Map::Tenxer] {
                let mut bindings = command.defaults(map).to_vec();
                bindings.extend_from_slice(added);
                settings.keymap.set_bindings(map, command, bindings);
            }
        });
    });
}

fn focused(host: &Offscreen) -> Option<String> {
    host.runtime_ref().presented_focus_key().map(str::to_owned)
}

fn selected_names(host: &Offscreen) -> Vec<String> {
    host.app()
        .browser()
        .selected_entries()
        .into_iter()
        .map(|entry| entry.display_name)
        .collect()
}

fn focused_entry_name(host: &Offscreen) -> Option<String> {
    host.app()
        .browser()
        .focused_entry()
        .map(|entry| entry.display_name)
}

fn focus_view(host: &mut Offscreen) -> String {
    let view = act(host, |app, tx| {
        let view = shell::view_focus(app).expect("active view").to_owned();
        tx.focus(view.clone(), true);
        view
    });
    idle(host);
    view
}

fn is_mounted(host: &Offscreen, key: &str) -> bool {
    host.runtime_ref()
        .elements()
        .into_iter()
        .any(|el| !el.exiting && el.key.as_deref() == Some(key))
}

#[test]
fn aliased_arrow_reaches_file_list_in_both_modes() {
    hosted(
        MODULE,
        "aliased_arrow_reaches_file_list_in_both_modes",
        |mut host| {
            let _folder = listed(&mut host);
            set_extra(&mut host, DOWN, &[Binding::ctrl(DesktopKey::j)]);

            for tenxer in [false, true] {
                act(&mut host, |app, _| {
                    shell::saved(app).change(|settings| settings.tenxer_mode = tenxer);
                });
                let view = focus_view(&mut host);
                press(&mut host, Key::Home, Mods::default());
                let first = focused_entry_name(&host).expect("Home focuses the first entry");

                press(&mut host, Key::Command('j'), ctrl());
                let second = focused_entry_name(&host).expect("Ctrl+J focuses an entry");
                assert_ne!(
                    second, first,
                    "Ctrl+J moves cursor to the next item (tenxer={tenxer})"
                );
                assert_eq!(
                    focused(&host).as_deref(),
                    Some(view.as_str()),
                    "file view keeps focus after aliased arrow (tenxer={tenxer})"
                );
            }
        },
    );
}

#[test]
fn aliased_tab_and_enter_move_focus_and_activate_across_sidebar_header_and_files() {
    hosted(
        MODULE,
        "aliased_tab_and_enter_move_focus_and_activate_across_sidebar_header_and_files",
        |mut host| {
            let folder = listed(&mut host);
            let before_count = host
                .app()
                .browser()
                .column_entry_counts(0)
                .expect("column 0 counts")
                .total;
            let sub = folder.path().join("sub_dir");
            std::fs::create_dir(&sub).expect("create subfolder");
            act(&mut host, |app, _| app.browser().refresh_all());
            assert!(
                host.run_until(PATIENCE, |host| {
                    host.app()
                        .browser()
                        .column_entry_counts(0)
                        .is_some_and(|counts| counts.total == before_count + 1)
                }),
                "subfolder appears in listing"
            );

            set_extra(&mut host, FOCUS_NEXT, &[Binding::plain(DesktopKey::F7)]);
            set_extra(&mut host, FOCUS_PREVIOUS, &[Binding::shift(DesktopKey::F7)]);
            set_extra(&mut host, ENTER, &[Binding::plain(DesktopKey::F8)]);

            // Compare real Tab vs F7 (focus_next) from the sidebar (Ctrl+Shift+B focuses sidebar).
            let ctrl_shift = Mods {
                ctrl: true,
                cmd: true,
                shift: true,
                ..Mods::default()
            };
            press(&mut host, Key::Command('b'), ctrl_shift);
            let sidebar_key = focused(&host).expect("sidebar row focused via Ctrl+Shift+B");
            assert!(
                sidebar_key.starts_with("sidebar"),
                "Ctrl+Shift+B focused sidebar: got {sidebar_key}"
            );
            press(&mut host, Key::Tab, Mods::default());
            let after_tab = focused(&host);
            assert!(
                after_tab
                    .as_deref()
                    .is_some_and(|k| !k.starts_with("sidebar")),
                "Tab moved focus out of sidebar"
            );

            act(&mut host, |_, tx| tx.focus(sidebar_key.clone(), true));
            idle(&mut host);
            press(&mut host, Key::Function(7), Mods::default());
            assert_eq!(
                focused(&host),
                after_tab,
                "F7 (focus_next alias) moves focus to the same stop as Tab"
            );

            // Shift+F7 (focus_previous alias) steps back.
            press(&mut host, Key::Function(7), shift());
            assert_ne!(
                focused(&host),
                after_tab,
                "Shift+F7 (focus_previous alias) moves focus backward"
            );

            // F8 (activate alias) toggles a focused header button (Full -> Rail changes its tooltip).
            let before_tooltip = crate::sidebar::toggle_face(host.app()).tooltip;
            act(&mut host, |_, tx| tx.focus("header-sidebar-toggle", true));
            idle(&mut host);
            press(&mut host, Key::Function(8), Mods::default());
            assert_ne!(
                crate::sidebar::toggle_face(host.app()).tooltip,
                before_tooltip,
                "F8 (activate alias) toggled the focused sidebar button"
            );

            // F8 (activate alias) opens the selected folder in List view.
            act(&mut host, |app, tx| shell::show_view(app, "list", tx));
            idle(&mut host);
            focus_view(&mut host);
            press(&mut host, Key::Home, Mods::default());
            for _ in 0..10 {
                if selected_names(&host) == ["sub_dir"] {
                    break;
                }
                press(&mut host, Key::Down, Mods::default());
            }
            assert_eq!(selected_names(&host), ["sub_dir"]);
            press(&mut host, Key::Function(8), Mods::default());
            let sub_location = Location::local(&sub);
            assert!(
                host.run_until(PATIENCE, |host| {
                    let browser = host.app().browser();
                    browser.active_depth().and_then(|d| browser.location_at(d))
                        == Some(sub_location.clone())
                }),
                "F8 (activate alias) opened the focused subfolder"
            );
        },
    );
}

#[test]
fn structural_aliases_navigate_and_dismiss_modal_dialog() {
    hosted(
        MODULE,
        "structural_aliases_navigate_and_dismiss_modal_dialog",
        |mut host| {
            let _folder = listed(&mut host);
            set_extra(&mut host, ESCAPE, &[Binding::ctrl(DesktopKey::bracketleft)]);
            set_extra(&mut host, FOCUS_NEXT, &[Binding::plain(DesktopKey::F7)]);
            set_extra(&mut host, ENTER, &[Binding::plain(DesktopKey::F8)]);
            set_extra(&mut host, LEFT, &[Binding::ctrl(DesktopKey::h)]);
            set_extra(&mut host, RIGHT, &[Binding::ctrl(DesktopKey::l)]);

            // Open permanent delete confirmation modal (Shift+Delete).
            focus_view(&mut host);
            press(&mut host, Key::End, Mods::default());
            press(&mut host, Key::Delete, shift());
            assert!(
                host.run_until(PATIENCE, |host| is_mounted(host, "delete-confirm-1-dialog")),
                "delete confirmation modal opened"
            );

            // F7 (focus_next) cycles between Cancel and Delete buttons.
            let first_btn = focused(&host).expect("dialog focused button");
            press(&mut host, Key::Function(7), Mods::default());
            let second_btn = focused(&host).expect("dialog second focused button");
            assert_ne!(
                second_btn, first_btn,
                "F7 moves focus between modal buttons"
            );

            // Ctrl+H / Ctrl+L (arrow aliases) navigate footer buttons.
            let cancel_key = host
                .runtime_ref()
                .elements()
                .into_iter()
                .find(|el| !el.exiting && el.label.as_deref() == Some("Cancel"))
                .and_then(|el| el.key)
                .expect("Cancel button in delete confirmation");
            act(&mut host, |_, tx| tx.focus(cancel_key.clone(), true));
            idle(&mut host);
            let at_cancel = focused(&host);
            press(&mut host, Key::Command('l'), ctrl());
            let after_right = focused(&host);
            assert_ne!(
                after_right, at_cancel,
                "Ctrl+L moves from Cancel to the next modal footer button"
            );
            press(&mut host, Key::Command('h'), ctrl());
            assert_eq!(
                focused(&host),
                at_cancel,
                "Ctrl+H moves back to Cancel in modal footer"
            );

            // Ctrl+[ (escape alias) dismisses the modal dialog.
            press(&mut host, Key::Command('['), ctrl());
            assert!(
                host.run_until(PATIENCE, |host| !is_mounted(
                    host,
                    "delete-confirm-1-dialog"
                )),
                "Ctrl+[ dismissed the modal dialog"
            );

            // Reopen and press F8 (activate alias) on Cancel to dismiss cleanly.
            focus_view(&mut host);
            press(&mut host, Key::Delete, shift());
            assert!(
                host.run_until(PATIENCE, |host| is_mounted(host, "delete-confirm-2-dialog")),
                "second delete confirmation modal opened"
            );
            let cancel_key_2 = host
                .runtime_ref()
                .elements()
                .into_iter()
                .find(|el| !el.exiting && el.label.as_deref() == Some("Cancel"))
                .and_then(|el| el.key)
                .expect("Cancel button in second delete confirmation");
            act(&mut host, |_, tx| tx.focus(cancel_key_2, true));
            idle(&mut host);
            press(&mut host, Key::Function(8), Mods::default());
            assert!(
                host.run_until(PATIENCE, |host| !is_mounted(
                    host,
                    "delete-confirm-2-dialog"
                )),
                "F8 activated focused Cancel button inside modal dialog"
            );
        },
    );
}

#[test]
fn structural_aliases_navigate_and_dismiss_context_menu_and_submenu() {
    hosted(
        MODULE,
        "structural_aliases_navigate_and_dismiss_context_menu_and_submenu",
        |mut host| {
            let _folder = listed(&mut host);
            set_extra(&mut host, ESCAPE, &[Binding::ctrl(DesktopKey::bracketleft)]);
            set_extra(&mut host, DOWN, &[Binding::ctrl(DesktopKey::j)]);
            set_extra(&mut host, UP, &[Binding::ctrl(DesktopKey::k)]);
            set_extra(&mut host, LEFT, &[Binding::ctrl(DesktopKey::h)]);
            set_extra(&mut host, RIGHT, &[Binding::ctrl(DesktopKey::l)]);
            set_extra(&mut host, FOCUS_NEXT, &[Binding::plain(DesktopKey::F7)]);

            // Select the first directory ("archive") and open its item context menu via the Menu key.
            focus_view(&mut host);
            press(&mut host, Key::Home, Mods::default());
            press(&mut host, Key::ContextMenu, Mods::default());
            assert!(
                host.run_until(PATIENCE, |host| host.app().menu.state.is_open()),
                "context menu opened"
            );

            // Ctrl+J / Ctrl+K step through menu rows; F7 steps like Tab.
            press(&mut host, Key::Command('j'), ctrl());
            let first = focused(&host).expect("focused menu row");
            press(&mut host, Key::Command('j'), ctrl());
            let second = focused(&host).expect("second menu row");
            assert_ne!(second, first, "Ctrl+J advances focus in context menu");

            press(&mut host, Key::Command('k'), ctrl());
            assert_eq!(
                focused(&host).as_deref(),
                Some(first.as_str()),
                "Ctrl+K returns to previous menu row"
            );

            press(&mut host, Key::Function(7), Mods::default());
            assert_eq!(
                focused(&host).as_deref(),
                Some(second.as_str()),
                "F7 (focus_next) advances in context menu"
            );

            // Navigate to the "Open in…" submenu row, open with Ctrl+L, step with Ctrl+J, close with Ctrl+H.
            let submenu_row = host
                .runtime_ref()
                .elements()
                .into_iter()
                .find(|el| !el.exiting && el.label.as_deref() == Some("Open in…"))
                .and_then(|el| el.key)
                .expect("Open in… submenu row");
            act(&mut host, |_, tx| tx.focus(submenu_row.clone(), true));
            idle(&mut host);

            press(&mut host, Key::Command('l'), ctrl());
            idle(&mut host);
            let sub_menu_key = format!("{submenu_row}-sub-menu");
            assert!(
                is_mounted(&host, &sub_menu_key),
                "Ctrl+L (right alias) opened submenu"
            );
            press(&mut host, Key::Command('j'), ctrl());
            let sub_first = focused(&host).expect("first submenu row");
            assert!(
                sub_first.starts_with(&format!("{submenu_row}-sub")),
                "Ctrl+J navigates inside submenu: got {sub_first}"
            );
            press(&mut host, Key::Command('h'), ctrl());
            idle(&mut host);
            assert!(
                !is_mounted(&host, &sub_menu_key),
                "Ctrl+H (left alias) closed submenu"
            );

            // Ctrl+[ (escape alias) dismisses the context menu.
            press(&mut host, Key::Command('['), ctrl());
            assert!(
                host.run_until(PATIENCE, |host| !host.app().menu.state.is_open()),
                "Ctrl+[ dismissed the context menu"
            );
        },
    );
}

#[test]
fn structural_aliases_work_in_popovers_while_keeping_plain_aliases_typed() {
    hosted(
        MODULE,
        "structural_aliases_work_in_popovers_while_keeping_plain_aliases_typed",
        |mut host| {
            let _folder = listed(&mut host);
            set_extra(&mut host, ESCAPE, &[Binding::ctrl(DesktopKey::bracketleft)]);
            set_extra(&mut host, DOWN, &[Binding::ctrl(DesktopKey::j)]);
            set_extra(&mut host, FOCUS_NEXT, &[Binding::plain(DesktopKey::F7)]);
            set_extra(&mut host, ENTER, &[Binding::plain(DesktopKey::F8)]);

            // Open the Appearance popover.
            act(&mut host, |_, tx| tx.focus("header-appearance", true));
            idle(&mut host);
            press(&mut host, Key::Enter, Mods::default());
            assert!(
                host.run_until(PATIENCE, |host| is_mounted(host, "appearance-columns")),
                "appearance popover opened"
            );

            // Plain 'j' must NOT move focus inside a popover.
            let before = focused(&host);
            press(&mut host, Key::Text("j".into()), Mods::default());
            assert_eq!(
                focused(&host),
                before,
                "plain 'j' must stay typed and not navigate popover"
            );

            // F7 (focus_next) and Ctrl+J (down) move focus across popover controls.
            press(&mut host, Key::Function(7), Mods::default());
            let after_f7 = focused(&host);
            assert_ne!(after_f7, before, "F7 moves focus in popover");

            press(&mut host, Key::Command('j'), ctrl());
            let after_down = focused(&host);
            assert_ne!(after_down, after_f7, "Ctrl+J moves focus in popover");

            // F8 (activate) activates the focused view switch button.
            act(&mut host, |_, tx| tx.focus("appearance-list", true));
            idle(&mut host);
            press(&mut host, Key::Function(8), Mods::default());
            assert!(
                shell::shown_view(host.app()).is_some_and(|view| (view.shows)("list")),
                "F8 activated List view inside popover"
            );

            // Ctrl+[ (escape) closes the popover.
            press(&mut host, Key::Command('['), ctrl());
            assert!(
                host.run_until(PATIENCE, |host| !is_mounted(host, "appearance-columns")),
                "Ctrl+[ closed the appearance popover"
            );
        },
    );
}

#[test]
fn structural_aliases_work_in_f1_shortcut_reference() {
    hosted(
        MODULE,
        "structural_aliases_work_in_f1_shortcut_reference",
        |mut host| {
            let _folder = listed(&mut host);
            set_extra(&mut host, ESCAPE, &[Binding::ctrl(DesktopKey::bracketleft)]);
            set_extra(&mut host, DOWN, &[Binding::ctrl(DesktopKey::j)]);
            set_extra(&mut host, FOCUS_NEXT, &[Binding::plain(DesktopKey::F7)]);
            set_extra(&mut host, ENTER, &[Binding::plain(DesktopKey::o)]);

            focus_view(&mut host);
            press(&mut host, Key::Function(1), Mods::default());
            assert!(
                host.app().shortcuts.reference.is_open(),
                "F1 opened shortcut reference"
            );
            assert_eq!(
                focused(&host).as_deref(),
                Some("shortcuts-search"),
                "search field holds initial focus"
            );

            // Plain printable aliases ('j', 'o') stay typed inside the search box.
            press(&mut host, Key::Text("j".into()), Mods::default());
            press(&mut host, Key::Text("o".into()), Mods::default());
            assert_eq!(host.app().shortcuts.reference.search.text, "jo");
            assert!(host.app().shortcuts.reference.is_open());

            // Ctrl+[ closes F1 directly from the search field.
            press(&mut host, Key::Command('['), ctrl());
            assert!(
                !host.app().shortcuts.reference.is_open(),
                "Ctrl+[ dismissed F1 Shortcut Reference from its search field"
            );

            // Reopen F1, move focus from search to categories via F7, step category via Ctrl+J,
            // and close via Ctrl+[.
            press(&mut host, Key::Function(1), Mods::default());
            assert!(host.app().shortcuts.reference.is_open());
            press(&mut host, Key::Function(7), Mods::default());
            let category_before = focused(&host).expect("category focus after F7");
            assert!(
                category_before.starts_with("shortcuts-category-"),
                "F7 moved focus from search to categories: got {category_before}"
            );

            press(&mut host, Key::Command('j'), ctrl());
            let category_after = focused(&host).expect("category focus after Ctrl+J");
            assert_ne!(
                category_after, category_before,
                "Ctrl+J stepped to the next category in F1 Shortcut Reference"
            );

            press(&mut host, Key::Command('['), ctrl());
            assert!(
                !host.app().shortcuts.reference.is_open(),
                "Ctrl+[ dismissed F1 Shortcut Reference from category list"
            );
        },
    );
}

#[test]
fn structural_aliases_apply_live_in_settings_dialog() {
    hosted(
        MODULE,
        "structural_aliases_apply_live_in_settings_dialog",
        |mut host| {
            // Open Settings BEFORE changing keymap to verify live updates take effect immediately.
            press(&mut host, Key::Text(",".into()), ctrl());
            assert!(host.app().settings_dialog.is_open(), "Settings opened");

            set_extra(&mut host, ESCAPE, &[Binding::ctrl(DesktopKey::bracketleft)]);
            set_extra(&mut host, FOCUS_NEXT, &[Binding::plain(DesktopKey::F7)]);

            let before = focused(&host);
            press(&mut host, Key::Function(7), Mods::default());
            assert_ne!(
                focused(&host),
                before,
                "live-added F7 moved focus inside Settings"
            );

            press(&mut host, Key::Command('['), ctrl());
            assert!(
                !host.app().settings_dialog.is_open(),
                "live-added Ctrl+[ closed Settings"
            );
        },
    );
}
