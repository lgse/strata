// SPDX-License-Identifier: MIT

use rune::{GesturePhase, Key, KeyEvent, Mods, Tx, WheelEvent, accesskit::Role};
use strata_components::list_table::MenuAt;

use super::{MODULE, settle};
use crate::{
    App,
    commands::Holds,
    host::offscreen::Offscreen,
    list::List,
    slots::Part,
    test_support::{
        PATIENCE, folder_of, send_key,
        view::{self, hosted_in},
    },
};

fn upd(host: &mut Offscreen, f: impl FnOnce(&mut App, &mut Tx)) {
    host.runtime().update(f);
    settle(host);
}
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
fn saved_pref(key: &str) -> Option<toml::Value> {
    std::fs::read_to_string(strata_core::storage::config_directory().join("settings.toml"))
        .ok()?
        .parse::<toml::Table>()
        .ok()?
        .get(key)
        .cloned()
}
fn live_rect(host: &Offscreen, key: &str) -> [f32; 4] {
    host.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .expect(key)
        .visible
}
fn centre(host: &Offscreen, key: &str) -> (f32, f32) {
    let [x, y, w, h] = live_rect(host, key);
    (x + w / 2.0, y + h / 2.0)
}
fn wheel_down_at(host: &mut Offscreen, (x, y): (f32, f32)) {
    let rt = host.runtime();
    rt.wheel_event(
        WheelEvent::new(0.0, -120.0)
            .at(x, y)
            .phase(GesturePhase::Began),
    );
    rt.wheel_event(
        WheelEvent::new(0.0, 0.0)
            .at(x, y)
            .phase(GesturePhase::Ended),
    );
    settle(host);
}
fn find_role(host: &mut Offscreen, id: &str) -> Option<(Role, Option<String>)> {
    host.runtime()
        .accessibility_tree()
        .nodes
        .into_iter()
        .find(|(_, n)| n.author_id() == Some(id))
        .map(|(_, n)| (n.role(), n.label().map(str::to_owned)))
}

#[test]
fn columns_menu_a11y_toggle_reset_wheel_forwarding_and_filter_mode() {
    hosted_in(
        MODULE,
        "list",
        "menu::columns_menu_a11y_toggle_reset_wheel_forwarding_and_filter_mode",
        |mut host| {
            let names: Vec<String> = (1..=120).map(|n| format!("f{n:03}.txt")).collect();
            let refs: Vec<&str> = names.iter().map(String::as_str).collect();
            let folder = folder_of(&refs);
            host.app()
                .open(strata_core::model::Location::local(folder.path()));
            assert!(host.run_until(PATIENCE, |h| h.app().list.single.pane.source().len() == 120));
            settle(&mut host);

            // 1) Columns button a11y + keyboard toggle/persist/reset.
            assert_eq!(
                find_role(&mut host, "list-columns-button"),
                Some((Role::Button, Some("Columns".into())))
            );
            let btn = centre(&host, "list-columns-button");
            host.runtime()
                .update(|_: &mut App, tx: &mut Tx| tx.focus("list-columns-button", true));
            settle(&mut host);
            press(&mut host, Key::Enter);
            assert_eq!(
                find_role(&mut host, "list-columns-menu-menu"),
                Some((Role::Menu, Some("Columns".into())))
            );
            let name_item = view::all(&host.tree(), &|n| {
                n["role"]
                    .as_str()
                    .is_some_and(|r| r.starts_with("menu-item"))
            })[0]
                .clone();
            assert!(
                view::text(&name_item, "name") == "Name"
                    && name_item["states"]
                        .as_array()
                        .is_some_and(|s| s.iter().any(|v| v == "disabled"))
            );

            press(&mut host, Key::Down);
            press(&mut host, Key::Enter);
            assert!(host.run_until(PATIENCE, |_| {
                saved_pref("list_hidden_columns").is_some_and(|v| v.to_string().contains("size"))
            }));
            for _ in 0..3 {
                press(&mut host, Key::Down);
            }
            press(&mut host, Key::Enter);
            assert!(host.run_until(PATIENCE, |_| {
                saved_pref("list_shown_columns").is_some_and(|v| v.to_string().contains("duration"))
            }));
            for _ in 0..3 {
                press(&mut host, Key::Down);
            }
            press(&mut host, Key::Enter);
            assert!(
                host.run_until(PATIENCE, |_| saved_pref("list_hidden_columns").is_none()
                    && saved_pref("list_shown_columns").is_none())
            );
            press(&mut host, Key::Escape);

            // 2) Wheel over sidebar closes without scrolling; wheel over listing closes & scrolls; right-click headings opens menu.
            let scroll_y = |h: &Offscreen| h.app().list.single.pane.collection().scroll_offset();
            let menu_open = |h: &Offscreen| h.app().list.table.columns_menu().is_some();
            let lr = live_rect(&host, "list");
            let listing_pt = (lr[0] + 60.0, lr[1] + lr[3] - 40.0);
            let sidebar_home = centre(&host, "sidebar-place-home");

            host.runtime().pointer_move(btn.0, btn.1);
            host.runtime().pointer_down(btn.0, btn.1);
            host.turn();
            host.runtime().pointer_up(btn.0, btn.1);
            settle(&mut host);
            assert!(menu_open(&host));
            wheel_down_at(&mut host, sidebar_home);
            assert!(host.run_until(PATIENCE, |h| !menu_open(h)) && scroll_y(&host) == 0.0);

            let heading = centre(&host, "head-name");
            host.runtime().pointer_move(heading.0, heading.1);
            host.runtime().secondary_down(heading.0, heading.1);
            host.runtime().secondary_up(heading.0, heading.1);
            settle(&mut host);
            assert_eq!(
                find_role(&mut host, "list-headings-menu-menu"),
                Some((Role::Menu, Some("Columns".into())))
            );
            let mr = live_rect(&host, "list-headings-menu-menu");
            wheel_down_at(
                &mut host,
                (
                    (mr[0] + mr[2] + 40.0).min(lr[0] + lr[2] - 20.0),
                    lr[1] + lr[3] - 40.0,
                ),
            );
            assert!(host.run_until(PATIENCE, |h| !menu_open(h) && scroll_y(h) > 0.0));

            // 3) Under pane filter: unmounted Headings menu holds no keyboard; customize_columns holds Popover & dismisses.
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
            assert!(host.run_until(PATIENCE, |h| h.app().filter.pane.shows()
                && !h.app().filter.pane.source().is_empty()));
            settle(&mut host);

            upd(&mut host, |a, _| {
                a.list.table.open_columns_menu(MenuAt::Headings(None))
            });
            assert_eq!(List::keyboard(host.app()), None);
            upd(&mut host, |a, _| a.list.table.close_columns_menu());

            upd(&mut host, crate::list::customize_columns);
            assert!(
                host.app().list.table.columns_menu() == Some(MenuAt::Button)
                    && List::keyboard(host.app()) == Some(Holds::Popover)
            );
            press(&mut host, Key::Escape);
            assert!(
                host.app().list.table.columns_menu().is_none()
                    && List::keyboard(host.app()).is_none()
            );
            upd(&mut host, crate::list::customize_columns);
            wheel_down_at(&mut host, listing_pt);
            assert!(
                host.run_until(PATIENCE, |h| h.app().list.table.columns_menu().is_none()
                    && h.app().filter.pane.collection().scroll_offset() > 0.0)
            );
        },
    );
}
