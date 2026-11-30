// SPDX-License-Identifier: MIT

use rune::{Key, KeyEvent, Mods, Tx};
use serde_json::Value;
use strata_components::sidebar::Step;
use strata_core::model::Location;

use crate::{
    App,
    host::offscreen::Offscreen,
    preview::viewer::Viewer,
    shell,
    test_support::{
        PATIENCE, fixture, hosted, send_key,
        view::{all, idle, text},
    },
};

const MODULE: &str = "preview::layout::tests";
const TOGGLE: &str = "header-sidebar-toggle";

fn ctrl_b(host: &mut Offscreen) {
    let ctrl = Mods {
        ctrl: true,
        ..Mods::default()
    };
    send_key(
        host,
        KeyEvent {
            key: Key::Command('b'),
            mods: ctrl,
        },
    );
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

fn settle(host: &mut Offscreen) {
    idle(host);
    for _ in 0..4 {
        host.runtime().frame(1.0 / 60.0);
    }
    idle(host);
}

fn resize(host: &mut Offscreen, size: (f32, f32)) {
    host.runtime().set_viewport(size, 1.0);
    settle(host);
}

fn wait_for_sidebar(host: &mut Offscreen) {
    let started = host.run_until(PATIENCE, |host| host.app().sidebar.is_started());
    assert!(started, "the sidebar started");
    settle(host);
}

fn toggle_description(host: &Offscreen) -> String {
    let tree: Value = host.tree();
    let toggle = all(&tree, &|node| node["key"] == TOGGLE)
        .into_iter()
        .next()
        .expect("sidebar toggle button");
    text(toggle, "description")
}

#[test]
fn narrow_window_ctrl_b_reaches_full_and_cycles_all_three_steps() {
    hosted(
        MODULE,
        "narrow_window_ctrl_b_reaches_full_and_cycles_all_three_steps",
        |mut host| {
            wait_for_sidebar(&mut host);
            assert_eq!(host.app().sidebar.step(), Step::Full);
            assert!(!host.app().sidebar.is_auto_railed());

            resize(&mut host, (680.0, 600.0));
            assert_eq!(host.app().sidebar.step(), Step::Rail);
            assert!(host.app().sidebar.is_auto_railed());
            assert_eq!(toggle_description(&host), "Hide sidebar (Ctrl+B)");

            ctrl_b(&mut host);
            assert_eq!(host.app().sidebar.step(), Step::Hidden);
            assert!(!host.app().sidebar.is_auto_railed());
            assert_eq!(toggle_description(&host), "Show sidebar (Ctrl+B)");

            ctrl_b(&mut host);
            assert_eq!(host.app().sidebar.step(), Step::Full);
            assert!(!host.app().sidebar.is_auto_railed());
            assert_eq!(toggle_description(&host), "Compact sidebar (Ctrl+B)");

            // Subsequent layout frames in the same narrow window must not re-rail.
            resize(&mut host, (682.0, 600.0));
            assert_eq!(host.app().sidebar.step(), Step::Full);
            assert!(!host.app().sidebar.is_auto_railed());

            ctrl_b(&mut host);
            assert_eq!(host.app().sidebar.step(), Step::Rail);
            ctrl_b(&mut host);
            assert_eq!(host.app().sidebar.step(), Step::Hidden);
            ctrl_b(&mut host);
            assert_eq!(host.app().sidebar.step(), Step::Full);
        },
    );
}

#[test]
fn wide_to_narrow_auto_rails_and_widening_restores_full_unless_rail_was_chosen() {
    hosted(
        MODULE,
        "wide_to_narrow_auto_rails_and_widening_restores_full_unless_rail_was_chosen",
        |mut host| {
            wait_for_sidebar(&mut host);

            resize(&mut host, (680.0, 600.0));
            assert_eq!(host.app().sidebar.step(), Step::Rail);
            assert!(host.app().sidebar.is_auto_railed());

            resize(&mut host, (1440.0, 900.0));
            assert_eq!(host.app().sidebar.step(), Step::Full);
            assert!(!host.app().sidebar.is_auto_railed());

            // Override auto-rail to Full, widen back out, then narrow again: new edge re-rails.
            resize(&mut host, (680.0, 600.0));
            assert!(host.app().sidebar.is_auto_railed());
            ctrl_b(&mut host);
            ctrl_b(&mut host);
            assert_eq!(host.app().sidebar.step(), Step::Full);

            resize(&mut host, (1440.0, 900.0));
            assert_eq!(host.app().sidebar.step(), Step::Full);

            resize(&mut host, (680.0, 600.0));
            assert_eq!(host.app().sidebar.step(), Step::Rail);
            assert!(host.app().sidebar.is_auto_railed());

            // Explicitly choosing Rail keeps Rail when the window widens again.
            ctrl_b(&mut host);
            ctrl_b(&mut host);
            ctrl_b(&mut host);
            assert_eq!(host.app().sidebar.step(), Step::Rail);
            assert!(!host.app().sidebar.is_auto_railed());

            resize(&mut host, (1440.0, 900.0));
            assert_eq!(host.app().sidebar.step(), Step::Rail);
        },
    );
}

#[test]
fn opening_preview_in_narrow_list_rails_once_and_allows_full_override() {
    hosted(
        MODULE,
        "opening_preview_in_narrow_list_rails_once_and_allows_full_override",
        |mut host| {
            let folder = fixture();
            host.app().open(Location::local(folder.path()));
            let counted = |host: &Offscreen| host.app().browser().column_entry_counts(0).is_some();
            assert!(host.run_until(PATIENCE, counted), "the folder's listing");
            wait_for_sidebar(&mut host);

            host.runtime().update(|app: &mut App, tx: &mut Tx| {
                shell::saved(app).change(|settings| settings.single_click_previews = false);
                shell::show_view(app, "list", tx);
            });
            settle(&mut host);

            resize(&mut host, (640.0, 480.0));
            assert_eq!(host.app().sidebar.step(), Step::Full);
            assert!(!host.app().sidebar.is_auto_railed());

            let todo = Location::local(folder.path().join("todo.txt"));
            host.runtime().update(move |app: &mut App, tx: &mut Tx| {
                let id = shell::id_of(app, &todo);
                let view = shell::shown_view(app).expect("list view");
                (view.rows.select_only)(app, (0, id), tx);
                let key = shell::view_focus(app).expect("list focus").to_owned();
                tx.focus(key, true);
            });
            settle(&mut host);

            press(&mut host, Key::Text(" ".to_owned()));
            let loaded = host.run_until(PATIENCE, |host| {
                matches!(host.app().preview.viewer, Viewer::Code(_))
            });
            assert!(loaded, "todo.txt preview loads");
            settle(&mut host);

            assert_eq!(host.app().sidebar.step(), Step::Rail);
            assert!(host.app().sidebar.is_auto_railed());

            ctrl_b(&mut host);
            assert_eq!(host.app().sidebar.step(), Step::Hidden);
            ctrl_b(&mut host);
            assert_eq!(host.app().sidebar.step(), Step::Full);
            assert!(!host.app().sidebar.is_auto_railed());

            // Closing and reopening the preview triggers a fresh auto-rail edge;
            // closing while auto-railed restores Full.
            press(&mut host, Key::Escape);
            assert_eq!(host.app().sidebar.step(), Step::Full);

            press(&mut host, Key::Text(" ".to_owned()));
            settle(&mut host);
            assert_eq!(host.app().sidebar.step(), Step::Rail);
            assert!(host.app().sidebar.is_auto_railed());

            press(&mut host, Key::Escape);
            assert_eq!(host.app().sidebar.step(), Step::Full);
            assert!(!host.app().sidebar.is_auto_railed());
        },
    );
}
