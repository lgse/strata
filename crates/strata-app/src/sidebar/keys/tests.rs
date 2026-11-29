// SPDX-License-Identifier: MIT

use rune::{Key, Mods};
use serde_json::Value;
use strata_components::sidebar::Step;
use strata_core::model::Location;

use super::TOGGLE;
use crate::{
    App,
    host::offscreen::Offscreen,
    test_support::{
        PATIENCE, fixture, hosted,
        view::{all, idle, press},
    },
};

const MODULE: &str = "sidebar::keys::tests";

fn focused(node: &Value) -> Option<String> {
    let states = node["states"].as_array();
    if states.is_some_and(|states| states.iter().any(|state| state == "focused")) {
        return node["key"].as_str().map(str::to_owned);
    }
    let children = node["children"].as_array().into_iter().flatten();
    children.filter_map(focused).next()
}

fn wait_key(host: &mut Offscreen, key: &str) {
    let shown = host.run_until(PATIENCE, |host| {
        !all(&host.tree(), &|node| node["key"] == key).is_empty()
    });
    assert!(shown, "expected element {key:?} to mount");
}

fn open_fixture(host: &mut Offscreen) -> tempfile::TempDir {
    let folder = fixture();
    let target = Location::local(folder.path());
    host.app().open(target.clone());
    assert!(host.run_until(PATIENCE, |h| {
        h.app().browser().active_location() == Some(target.clone())
            && h.app().browser().column_entry_counts(0).is_some()
    }));
    wait_key(host, "sidebar-place-home");
    idle(host);
    folder
}

fn focus_sidebar(host: &mut Offscreen) {
    let ctrl_shift = Mods {
        ctrl: true,
        shift: true,
        ..Mods::default()
    };
    press(host, Key::Text("B".to_owned()), ctrl_shift);
}

fn focus_key(host: &mut Offscreen, key: &'static str) {
    host.runtime().update(move |_, tx| tx.focus(key, true));
    idle(host);
    // Focus commits after frame 1's poll; turn once more so poll observers see the new focus.
    host.turn();
    idle(host);
}

fn click_key(host: &mut Offscreen, key: &str) {
    wait_key(host, key);
    let elements = host.runtime().elements();
    let target = elements
        .iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(key))
        .expect("target element mounted");
    let [x, y, w, h] = target.visible;
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    host.runtime().pointer_move(cx, cy);
    host.runtime().pointer_down(cx, cy);
    host.turn();
    host.runtime().pointer_up(cx, cy);
    idle(host);
    host.turn();
}

#[test]
fn sidebar_focus_restores_location_bar_crumbs_and_copy_button() {
    hosted(
        MODULE,
        "sidebar_focus_restores_location_bar_crumbs_and_copy_button",
        |mut host| {
            let _folder = open_fixture(&mut host);
            for control in ["location-crumb-0", "location-copy"] {
                wait_key(&mut host, control);
                focus_key(&mut host, control);
                assert_eq!(focused(&host.tree()).as_deref(), Some(control));

                focus_sidebar(&mut host);
                assert_eq!(focused(&host.tree()).as_deref(), Some("sidebar-place-home"));

                focus_sidebar(&mut host);
                assert_eq!(
                    focused(&host.tree()).as_deref(),
                    Some(control),
                    "Ctrl+Shift+B restores {control} instead of dropping to the file list"
                );
            }

            // Entering the sidebar while editing the location field ends editing and falls back to the view.
            let ctrl = Mods {
                ctrl: true,
                ..Mods::default()
            };
            press(&mut host, Key::Text("l".to_owned()), ctrl);
            assert!(host.app().location.is_editing());
            focus_sidebar(&mut host);
            assert!(!host.app().location.is_editing());
            assert_eq!(focused(&host.tree()).as_deref(), Some("sidebar-place-home"));
            focus_sidebar(&mut host);
            assert_eq!(
                focused(&host.tree()).as_deref(),
                Some(crate::columns::VIEW),
                "ended location-field falls back to the file list"
            );
        },
    );
}

#[test]
fn leaving_sidebar_via_up_or_outside_focus_clears_stale_previous_focus() {
    hosted(
        MODULE,
        "leaving_sidebar_via_up_or_outside_focus_clears_stale_previous_focus",
        |mut host| {
            let _folder = open_fixture(&mut host);
            wait_key(&mut host, "header-search");

            // Leaving via Up to the header toggle clears previous_focus immediately.
            focus_key(&mut host, "header-search");
            focus_sidebar(&mut host);
            assert_eq!(focused(&host.tree()).as_deref(), Some("sidebar-place-home"));
            press(&mut host, Key::Up, Mods::default());
            assert_eq!(focused(&host.tree()).as_deref(), Some(TOGGLE));
            assert!(host.app().sidebar.previous_focus.is_none());

            // Re-entering via Down and leaving via Right goes to the file list, not header-search.
            press(&mut host, Key::Down, Mods::default());
            assert_eq!(focused(&host.tree()).as_deref(), Some("sidebar-place-home"));
            press(&mut host, Key::Right, Mods::default());
            assert_eq!(focused(&host.tree()).as_deref(), Some(crate::columns::VIEW));

            // Leaving by clicking a control outside the sidebar clears previous_focus on poll.
            focus_key(&mut host, "header-search");
            focus_sidebar(&mut host);
            assert!(host.app().sidebar.previous_focus.is_some());
            click_key(&mut host, crate::columns::VIEW);
            assert!(
                host.app().sidebar.previous_focus.is_none(),
                "clicking outside the sidebar clears stale previous_focus"
            );
            press(&mut host, Key::Left, Mods::default());
            assert_eq!(focused(&host.tree()).as_deref(), Some("sidebar-place-home"));
            press(&mut host, Key::Right, Mods::default());
            assert_eq!(focused(&host.tree()).as_deref(), Some(crate::columns::VIEW));
        },
    );
}

#[test]
fn revealing_hidden_sidebar_preserves_previous_focus_until_restored_and_tenxer_leave_clears_it() {
    hosted(
        MODULE,
        "revealing_hidden_sidebar_preserves_previous_focus_until_restored_and_tenxer_leave_clears_it",
        |mut host| {
            let _folder = open_fixture(&mut host);
            wait_key(&mut host, "header-search");

            // Hide the sidebar, focus header-search, then reveal with Ctrl+Shift+B.
            let ctrl = Mods {
                ctrl: true,
                ..Mods::default()
            };
            for _ in [Step::Rail, Step::Hidden] {
                press(&mut host, Key::Text("b".to_owned()), ctrl);
            }
            assert_eq!(host.app().sidebar.state.width.shown(), Step::Hidden);
            focus_key(&mut host, "header-search");
            focus_sidebar(&mut host);
            assert!(host.run_until(PATIENCE, |h| {
                focused(&h.tree()).as_deref() == Some("sidebar-place-home")
            }));
            focus_sidebar(&mut host);
            assert_eq!(
                focused(&host.tree()).as_deref(),
                Some("header-search"),
                "previous_focus survives awaiting a hidden sidebar reveal"
            );

            // In 10xer mode, leaving the sidebar via Left restores/clears previous_focus cleanly.
            host.runtime().update(|app: &mut App, _| {
                crate::shell::saved(app).change(|saved| saved.tenxer_mode = true);
                crate::shell::live_keys(app).follow(crate::shell::preferences(app));
            });
            idle(&mut host);
            host.runtime().update(|app: &mut App, _| {
                app.sidebar.previous_focus = Some("stale-control".to_owned());
            });
            focus_key(&mut host, "sidebar-place-home");
            press(&mut host, Key::Left, Mods::default());
            assert!(host.app().sidebar.previous_focus.is_none());
        },
    );
}
