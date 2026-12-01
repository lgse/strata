// SPDX-License-Identifier: MIT

use rune::{GesturePhase, Key, KeyEvent, Mods, Tx, WheelEvent};
use serde_json::Value;

use super::{LIST, MODULE, mixed, settle};
use crate::{
    App,
    host::offscreen::Offscreen,
    test_support::{
        PATIENCE, folder_of, send_key,
        view::{self, hosted_in, open},
    },
};

fn press(host: &mut Offscreen, key: Key) {
    send_key(
        host,
        KeyEvent {
            key,
            mods: Mods::default(),
        },
    );
    settle(host);
}

fn has(node: &Value, state: &str) -> bool {
    node["states"]
        .as_array()
        .is_some_and(|states| states.iter().any(|seen| seen == state))
}

fn items(host: &Offscreen) -> Vec<(String, String, bool, bool)> {
    let tree = host.tree();
    let items = view::all(&tree, &|node| {
        node["role"]
            .as_str()
            .is_some_and(|role| role.starts_with("menu-item"))
    });
    items
        .into_iter()
        .map(|item| {
            (
                view::text(item, "name"),
                view::text(item, "description"),
                has(item, "checked"),
                !has(item, "disabled"),
            )
        })
        .collect()
}

fn saved_pref(key: &str) -> Option<toml::Value> {
    let path = strata_core::storage::config_directory().join("settings.toml");
    let text = std::fs::read_to_string(path).ok()?;
    text.parse::<toml::Table>().ok()?.get(key).cloned()
}

#[test]
fn return_on_the_columns_button_opens_the_columns_menu() {
    hosted_in(
        MODULE,
        "list",
        "menu::return_on_the_columns_button_opens_the_columns_menu",
        |mut host| {
            let folder = mixed();
            open(&mut host, LIST, folder.path());
            settle(&mut host);
            host.runtime().update(|_: &mut App, tx: &mut Tx| {
                tx.focus("list-columns-button", true);
            });
            settle(&mut host);
            press(&mut host, Key::Enter);

            let shown = |name: &str, description: &str, checked, sensitive| {
                (name.to_owned(), description.to_owned(), checked, sensitive)
            };
            assert_eq!(
                items(&host),
                [
                    shown("Name", "The Name column cannot be hidden", true, false),
                    shown("Mode", "", true, true),
                    shown("Size", "", true, true),
                    shown("Type", "", true, true),
                    shown("Modified", "", true, true),
                    shown("Duration", "", false, true),
                    shown("Dimensions", "", false, true),
                    shown("Created", "", false, true),
                    shown("Reset to default columns", "", false, true),
                ]
            );

            press(&mut host, Key::Down);
            press(&mut host, Key::Enter);
            let saved = host.run_until(PATIENCE, |_| {
                saved_pref("list_hidden_columns")
                    .is_some_and(|hidden| hidden.to_string().contains("size"))
            });
            assert!(
                saved,
                "Size hidden and saved: {:?}",
                saved_pref("list_hidden_columns")
            );
            let size = items(&host).into_iter().find(|item| item.0 == "Size");
            assert_eq!(
                size,
                Some(shown("Size", "", false, true)),
                "the menu stays open"
            );

            // Step past Type and Modified to Duration and toggle it on.
            for _ in 0..3 {
                press(&mut host, Key::Down);
            }
            press(&mut host, Key::Enter);
            let shown_saved = host.run_until(PATIENCE, |_| {
                saved_pref("list_shown_columns")
                    .is_some_and(|value| value.to_string().contains("duration"))
            });
            assert!(
                shown_saved,
                "Duration shown and saved: {:?}",
                saved_pref("list_shown_columns")
            );
            let duration = items(&host).into_iter().find(|item| item.0 == "Duration");
            assert_eq!(duration, Some(shown("Duration", "", true, true)));

            // Step past Dimensions and Created to Reset to default columns.
            for _ in 0..3 {
                press(&mut host, Key::Down);
            }
            press(&mut host, Key::Enter);
            let reset = host.run_until(PATIENCE, |_| {
                saved_pref("list_hidden_columns").is_none()
                    && saved_pref("list_shown_columns").is_none()
            });
            assert!(reset, "Reset clears hidden and shown column overrides");
            let after = items(&host);
            assert!(after.contains(&shown("Size", "", true, true)));
            assert!(after.contains(&shown("Duration", "", false, true)));
        },
    );
}

fn live_rect(host: &Offscreen, key: &str) -> [f32; 4] {
    host.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("expected live element {key}"))
        .visible
}

fn centre(host: &Offscreen, key: &str) -> (f32, f32) {
    let [x, y, w, h] = live_rect(host, key);
    (x + w / 2.0, y + h / 2.0)
}

fn wheel_down_at(host: &mut Offscreen, (x, y): (f32, f32)) {
    let runtime = host.runtime();
    runtime.wheel_event(
        WheelEvent::new(0.0, -120.0)
            .at(x, y)
            .phase(GesturePhase::Began),
    );
    runtime.wheel_event(
        WheelEvent::new(0.0, 0.0)
            .at(x, y)
            .phase(GesturePhase::Ended),
    );
    settle(host);
}

fn click_at(host: &mut Offscreen, (x, y): (f32, f32)) {
    host.runtime().pointer_move(x, y);
    host.runtime().pointer_down(x, y);
    host.turn();
    host.runtime().pointer_up(x, y);
    settle(host);
}

fn right_click_at(host: &mut Offscreen, (x, y): (f32, f32)) {
    host.runtime().pointer_move(x, y);
    host.runtime().secondary_down(x, y);
    host.runtime().secondary_up(x, y);
    settle(host);
}

#[test]
fn outside_wheel_closes_columns_menus_and_scrolls_only_the_listing() {
    hosted_in(
        MODULE,
        "list",
        "menu::outside_wheel_closes_columns_menus_and_scrolls_only_the_listing",
        |mut host| {
            let names: Vec<String> = (1..=120).map(|n| format!("f{n:03}.txt")).collect();
            let refs: Vec<&str> = names.iter().map(String::as_str).collect();
            let folder = folder_of(&refs);
            host.app()
                .open(strata_core::model::Location::local(folder.path()));
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().list.single.pane.source().len() == 120
                }),
                "all 120 rows listed"
            );
            settle(&mut host);

            let scroll_y = |h: &Offscreen| h.app().list.single.pane.collection().scroll_offset();
            let menu_open = |h: &Offscreen| h.app().list.table.columns_menu().is_some();

            // Helper point in the listing clear of both top-right button menu and heading menu.
            let list_rect = live_rect(&host, "list");
            let listing_point = (list_rect[0] + 60.0, list_rect[1] + list_rect[3] - 40.0);
            let sidebar_home = centre(&host, "sidebar-place-home");

            // 1. Columns button menu: wheel over sidebar closes without scrolling anything.
            let btn = centre(&host, "list-columns-button");
            click_at(&mut host, btn);
            assert!(menu_open(&host), "Columns button opened menu");
            let sidebar_before = live_rect(&host, "sidebar-place-home")[1];
            wheel_down_at(&mut host, sidebar_home);
            assert!(
                host.run_until(PATIENCE, |h| !menu_open(h)),
                "wheel over sidebar closes Columns button menu"
            );
            assert_eq!(
                scroll_y(&host),
                0.0,
                "sidebar wheel does not scroll listing"
            );
            assert_eq!(
                live_rect(&host, "sidebar-place-home")[1],
                sidebar_before,
                "sidebar wheel does not scroll sidebar"
            );

            // 2. Columns button menu: wheel over listing closes and scrolls the listing.
            click_at(&mut host, btn);
            assert!(menu_open(&host), "Columns button reopened menu");
            wheel_down_at(&mut host, listing_point);
            assert!(
                host.run_until(PATIENCE, |h| !menu_open(h)),
                "wheel over listing closes Columns button menu"
            );
            assert!(
                host.run_until(PATIENCE, |h| scroll_y(h) > 0.0),
                "wheel over listing forwards and scrolls the listing"
            );

            // 3. Column headings right-click menu: wheel over sidebar closes without scrolling.
            let before_headings = scroll_y(&host);
            let heading = centre(&host, "head-name");
            right_click_at(&mut host, heading);
            assert!(menu_open(&host), "right-click on heading opened menu");
            wheel_down_at(&mut host, sidebar_home);
            assert!(
                host.run_until(PATIENCE, |h| !menu_open(h)),
                "wheel over sidebar closes headings menu"
            );
            assert_eq!(
                scroll_y(&host),
                before_headings,
                "sidebar wheel leaves listing scroll offset unchanged"
            );

            // 4. Column headings right-click menu: wheel over listing closes and scrolls listing.
            right_click_at(&mut host, heading);
            assert!(menu_open(&host), "right-click on heading reopened menu");
            let menu_rect = live_rect(&host, "list-headings-menu-menu");
            let clear_listing_point = (
                (menu_rect[0] + menu_rect[2] + 40.0).min(list_rect[0] + list_rect[2] - 20.0),
                list_rect[1] + list_rect[3] - 40.0,
            );
            wheel_down_at(&mut host, clear_listing_point);
            assert!(
                host.run_until(PATIENCE, |h| !menu_open(h)),
                "wheel over listing closes headings menu"
            );
            assert!(
                host.run_until(PATIENCE, |h| scroll_y(h) > before_headings),
                "wheel over listing forwards and scrolls the listing from headings menu"
            );
        },
    );
}

#[test]
fn customize_columns_while_pane_filter_active_opens_under_button_and_dismisses_cleanly() {
    use strata_components::list_table::MenuAt;

    use crate::{commands::Holds, list::List, slots::Part};

    hosted_in(
        MODULE,
        "list",
        "menu::customize_columns_while_pane_filter_active_opens_under_button_and_dismisses_cleanly",
        |mut host| {
            let names: Vec<String> = (1..=120).map(|n| format!("f{n:03}.txt")).collect();
            let refs: Vec<&str> = names.iter().map(String::as_str).collect();
            let folder = folder_of(&refs);
            host.app()
                .open(strata_core::model::Location::local(folder.path()));
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().list.single.pane.source().len() == 120
                }),
                "all 120 rows listed"
            );
            settle(&mut host);

            // Activate the pane filter so results() renders in place of table().
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Text("f".into()),
                    mods: Mods {
                        ctrl: true,
                        cmd: true,
                        ..Mods::default()
                    },
                },
            );
            settle(&mut host);
            for ch in "f0".chars() {
                press(&mut host, Key::Text(ch.to_string()));
            }
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().filter.pane.shows() && !h.app().filter.pane.source().is_empty()
                }),
                "pane filter results are showing"
            );
            settle(&mut host);

            // An unmounted Headings menu must not claim keyboard holds while filter is active.
            host.runtime().update(|app: &mut App, _| {
                app.list.table.open_columns_menu(MenuAt::Headings(None))
            });
            settle(&mut host);
            assert_eq!(
                List::keyboard(host.app()),
                None,
                "unmounted headings menu must not hold keyboard during pane filter"
            );
            host.runtime()
                .update(|app: &mut App, _| app.list.table.close_columns_menu());
            settle(&mut host);

            // Customize columns opens under the header button, holds Popover, and Escape dismisses.
            host.runtime()
                .update(|app: &mut App, tx: &mut Tx| crate::list::customize_columns(app, tx));
            settle(&mut host);
            assert_eq!(host.app().list.table.columns_menu(), Some(MenuAt::Button));
            assert_eq!(List::keyboard(host.app()), Some(Holds::Popover));
            assert!(
                host.elements()
                    .iter()
                    .any(|e| !e.exiting && e.key.as_deref() == Some("list-columns-menu-menu")),
                "button-anchored columns menu is mounted"
            );

            press(&mut host, Key::Escape);
            assert_eq!(host.app().list.table.columns_menu(), None);
            assert_eq!(List::keyboard(host.app()), None);
            let mut focused = None;
            host.runtime()
                .update(|_: &mut App, tx: &mut Tx| focused = tx.focused().map(str::to_owned));
            assert_eq!(focused.as_deref(), Some("list"));

            // Reopen under filter and wheel over the filtered listing: closes and scrolls results.
            host.runtime()
                .update(|app: &mut App, tx: &mut Tx| crate::list::customize_columns(app, tx));
            settle(&mut host);
            assert_eq!(host.app().list.table.columns_menu(), Some(MenuAt::Button));
            let list_rect = live_rect(&host, "list");
            wheel_down_at(
                &mut host,
                (list_rect[0] + 60.0, list_rect[1] + list_rect[3] - 40.0),
            );
            assert!(
                host.run_until(PATIENCE, |h| h.app().list.table.columns_menu().is_none()),
                "outside wheel over filtered listing closes columns menu"
            );
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().filter.pane.collection().scroll_offset() > 0.0
                }),
                "outside wheel forwards and scrolls filtered results"
            );
        },
    );
}

fn find_a11y(
    host: &mut Offscreen,
    id: &str,
) -> Option<(rune::accesskit::Role, Option<String>, Option<String>)> {
    host.runtime()
        .accessibility_tree()
        .nodes
        .into_iter()
        .find(|(_, node)| node.author_id() == Some(id))
        .map(|(_, node)| {
            (
                node.role(),
                node.label().map(str::to_owned),
                node.description().map(str::to_owned),
            )
        })
}

#[test]
fn columns_button_popover_and_idle_status_accessibility() {
    use rune::accesskit::Role;

    hosted_in(
        MODULE,
        "list",
        "menu::columns_button_popover_and_idle_status_accessibility",
        |mut host| {
            let folder = mixed();
            open(&mut host, LIST, folder.path());
            settle(&mut host);

            // Columns trigger button has name="Columns", no duplicate description, and hover tooltip.
            assert_eq!(
                find_a11y(&mut host, "list-columns-button"),
                Some((Role::Button, Some("Columns".to_owned()), None))
            );
            let (bx, by) = centre(&host, "list-columns-button");
            host.runtime().pointer_move(bx, by);
            host.runtime().frame(1.0 / 60.0);
            let delay = host.runtime().help_delay + 0.1;
            host.runtime().frame(delay);
            assert_eq!(
                host.runtime().help_tooltip().map(|(text, _)| text),
                Some("Columns")
            );

            // Idle List view emits zero status nodes (unnamed empty label#status omitted).
            assert_eq!(find_a11y(&mut host, "status"), None);
            let idle_tree = host.tree();
            let buttons = view::all(&idle_tree, &|node| node["key"] == "list-columns-button");
            assert_eq!(buttons.len(), 1);
            assert_eq!(buttons[0]["role"], "button");
            assert_eq!(view::text(buttons[0], "name"), "Columns");
            assert_eq!(view::text(buttons[0], "description"), "");
            assert!(
                view::all(&idle_tree, &|node| node["key"] == "status").is_empty(),
                "idle List view must not expose an empty status node"
            );

            // Clicking Columns opens a named menu matching the trigger's localized label.
            click_at(&mut host, (bx, by));
            assert_eq!(
                find_a11y(&mut host, "list-columns-menu-menu"),
                Some((Role::Menu, Some("Columns".to_owned()), None))
            );
            let menu_tree = host.tree();
            let menus = view::all(&menu_tree, &|node| node["key"] == "list-columns-menu-menu");
            assert_eq!(menus.len(), 1);
            assert_eq!(menus[0]["role"], "menu");
            assert_eq!(view::text(menus[0], "name"), "Columns");

            // Dismiss and right-click a column heading: context menu variant is also named.
            press(&mut host, Key::Escape);
            let heading = centre(&host, "head-name");
            right_click_at(&mut host, heading);
            assert_eq!(
                find_a11y(&mut host, "list-headings-menu-menu"),
                Some((Role::Menu, Some("Columns".to_owned()), None))
            );
            let headings_tree = host.tree();
            let heading_menus = view::all(&headings_tree, &|node| {
                node["key"] == "list-headings-menu-menu"
            });
            assert_eq!(heading_menus.len(), 1);
            assert_eq!(heading_menus[0]["role"], "menu");
            assert_eq!(view::text(heading_menus[0], "name"), "Columns");
        },
    );
}
