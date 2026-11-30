// SPDX-License-Identifier: MIT

use rune::{Key, Mods};
use strata_core::model::Location;

use super::{click, click_at, click_chrome, press, type_text};
use crate::{
    filter,
    host::offscreen::Offscreen,
    listing::Load,
    shell,
    test_support::{
        PATIENCE, fixture, hosted,
        view::{field, idle},
    },
};

const MODULE: &str = "settings_dialog::tests::focus_return";
const MODES: [&str; 3] = ["columns", "list", "icons"];

fn ctrl() -> Mods {
    Mods {
        ctrl: true,
        ..Mods::default()
    }
}

fn ctrl_shift() -> Mods {
    Mods {
        ctrl: true,
        shift: true,
        ..Mods::default()
    }
}

fn open_fixture(host: &mut Offscreen) -> tempfile::TempDir {
    let folder = fixture();
    host.app().open(Location::local(folder.path()));
    let listed = host.run_until(PATIENCE, |host| host.app().columns.listed(0));
    assert!(listed, "fixture did not finish listing");
    idle(host);
    folder
}

fn switch_view(host: &mut Offscreen, mode: &str) {
    host.runtime().update(|app, tx| {
        let _ = shell::show_view(app, mode, tx);
        if let Some(view) = shell::view_focus(app) {
            tx.focus(view, true);
        }
    });
    let listed = host.run_until(PATIENCE, |host| match mode {
        "columns" => host.app().columns.listed(0),
        "list" => host
            .app()
            .list
            .single
            .pane
            .listing()
            .is_some_and(|col| *col.load() == Load::Listed),
        "icons" => host
            .app()
            .icons
            .single
            .pane
            .listing()
            .is_some_and(|col| *col.load() == Load::Listed),
        other => panic!("unknown view mode {other}"),
    });
    assert!(listed, "{mode}: view did not finish listing");
    idle(host);
}

fn open_ctrl_comma(host: &mut Offscreen) {
    press(host, Key::Text(",".into()), ctrl());
    assert!(host.app().settings_dialog.is_open(), "Settings opened");
}

fn wait_for_filter_hits(host: &mut Offscreen, mode: &str) {
    let shown = host.run_until(PATIENCE, |host| {
        let shows_hits = match mode {
            "columns" => host.app().columns.shows_hits(0),
            "list" | "icons" => host.app().filter.pane.shows(),
            other => panic!("unknown view mode {other}"),
        };
        shows_hits
            && filter::targets::displayed_at(host.app(), 0)
                .is_some_and(|entries| !entries.is_empty())
    });
    assert!(shown, "{mode}: filter hits never appeared");
    idle(host);
}

#[derive(Clone, Copy, Debug)]
enum CloseRoute {
    Escape,
    CloseButton,
    OutsideClick,
}

fn close_settings_via(host: &mut Offscreen, route: CloseRoute) {
    match route {
        CloseRoute::Escape => press(host, Key::Escape, Mods::default()),
        CloseRoute::CloseButton => click_chrome(host, "settings-close"),
        CloseRoute::OutsideClick => click_at(host, 5.0, 5.0),
    }
    assert!(
        !host.app().settings_dialog.is_open(),
        "Settings closed via {route:?}"
    );
}

#[test]
fn closing_settings_returns_focus_to_focused_filter_field_across_views() {
    hosted(
        MODULE,
        "closing_settings_returns_focus_to_focused_filter_field_across_views",
        |mut host| {
            let _folder = open_fixture(&mut host);
            for mode in MODES {
                switch_view(&mut host, mode);

                // Open pane filter with empty query: Ctrl+, then Escape keeps focus in field.
                press(&mut host, Key::Text("f".into()), ctrl());
                let field_key = filter::shown_field_key(host.app())
                    .unwrap_or_else(|| panic!("{mode}: filter field key must be shown"));
                assert_eq!(
                    host.runtime().presented_focus_key(),
                    Some(field_key.as_str()),
                    "{mode}: Ctrl+F focuses the pane filter field"
                );
                open_ctrl_comma(&mut host);
                close_settings_via(&mut host, CloseRoute::Escape);
                assert_eq!(
                    host.runtime().presented_focus_key(),
                    Some(field_key.as_str()),
                    "{mode}: closing Settings returns focus to an empty filter field"
                );

                // Type a query and verify Escape, Close button, and backdrop click all return
                // focus to the filter field and leave it accepting input.
                type_text(&mut host, "read");
                wait_for_filter_hits(&mut host, mode);
                for route in [
                    CloseRoute::Escape,
                    CloseRoute::CloseButton,
                    CloseRoute::OutsideClick,
                ] {
                    open_ctrl_comma(&mut host);
                    assert_eq!(
                        host.runtime().presented_focus_key(),
                        Some("settings-nav-general"),
                        "{mode} ({route:?}): Settings took focus on open"
                    );
                    close_settings_via(&mut host, route);
                    assert_eq!(
                        host.runtime().presented_focus_key(),
                        Some(field_key.as_str()),
                        "{mode} ({route:?}): closing Settings must return focus to {field_key}"
                    );
                }

                type_text(&mut host, "m");
                assert_eq!(
                    field(&host),
                    Some(("readm".to_owned(), true)),
                    "{mode}: returned filter field still receives typed text"
                );

                // Dismiss filter before switching to the next view mode.
                press(&mut host, Key::Escape, Mods::default());
                assert!(
                    !filter::is_open(host.app()),
                    "{mode}: filter dismissed cleanly"
                );
            }
        },
    );
}

#[test]
fn closing_settings_returns_focus_to_focused_filter_result_across_views() {
    hosted(
        MODULE,
        "closing_settings_returns_focus_to_focused_filter_result_across_views",
        |mut host| {
            let _folder = open_fixture(&mut host);
            for mode in MODES {
                switch_view(&mut host, mode);
                let view_key = shell::view_focus(host.app()).expect("active view focus key");

                press(&mut host, Key::Text("f".into()), ctrl());
                type_text(&mut host, "read");
                wait_for_filter_hits(&mut host, mode);

                press(&mut host, Key::Down, Mods::default());
                assert_eq!(
                    host.runtime().presented_focus_key(),
                    Some(view_key),
                    "{mode}: Down moves focus from filter field to filter results"
                );
                let (_, before_entry) = filter::targets::under_cursor(host.app())
                    .unwrap_or_else(|| panic!("{mode}: filter result under cursor"));

                for route in [
                    CloseRoute::Escape,
                    CloseRoute::CloseButton,
                    CloseRoute::OutsideClick,
                ] {
                    open_ctrl_comma(&mut host);
                    close_settings_via(&mut host, route);

                    assert_eq!(
                        host.runtime().presented_focus_key(),
                        Some(view_key),
                        "{mode} ({route:?}): closing Settings returns focus to filter results"
                    );
                    assert!(
                        filter::is_open(host.app()),
                        "{mode} ({route:?}): filter stays open after Settings closes"
                    );
                    let (_, after_entry) = filter::targets::under_cursor(host.app())
                        .unwrap_or_else(|| {
                            panic!("{mode} ({route:?}): filter result still under cursor")
                        });
                    assert_eq!(
                        after_entry.location, before_entry.location,
                        "{mode} ({route:?}): the same filter result stays under the cursor"
                    );
                }

                press(&mut host, Key::Escape, Mods::default());
                assert!(
                    !filter::is_open(host.app()),
                    "{mode}: filter dismissed cleanly"
                );
            }
        },
    );
}

#[test]
fn closing_settings_from_sidebar_or_header_gear_returns_focus_to_file_list() {
    hosted(
        MODULE,
        "closing_settings_from_sidebar_or_header_gear_returns_focus_to_file_list",
        |mut host| {
            let _folder = open_fixture(&mut host);
            for mode in MODES {
                switch_view(&mut host, mode);
                let view_key = shell::view_focus(host.app()).expect("active view focus key");

                // Sidebar Home -> Ctrl+, -> Escape returns focus to the file list, never Sidebar.
                press(&mut host, Key::Text("b".into()), ctrl_shift());
                let sidebar_focus = host.runtime().presented_focus_key().map(str::to_owned);
                assert!(
                    sidebar_focus
                        .as_deref()
                        .is_some_and(|key| key != view_key && key.starts_with("sidebar-")),
                    "{mode}: Ctrl+Shift+B focused sidebar, got {sidebar_focus:?}"
                );
                open_ctrl_comma(&mut host);
                close_settings_via(&mut host, CloseRoute::Escape);
                assert_eq!(
                    host.runtime().presented_focus_key(),
                    Some(view_key),
                    "{mode}: closing Settings opened from sidebar returns focus to file list"
                );

                // Header Settings gear via pointer click -> Escape / Close button -> file list.
                for route in [CloseRoute::Escape, CloseRoute::CloseButton] {
                    click(&mut host, "header-settings");
                    assert!(host.app().settings_dialog.is_open());
                    close_settings_via(&mut host, route);
                    assert_eq!(
                        host.runtime().presented_focus_key(),
                        Some(view_key),
                        "{mode} ({route:?}): pointer click on gear returns focus to file list"
                    );
                }

                // Header Settings gear via keyboard (Enter and Space) -> Escape -> file list.
                for activate in [Key::Enter, Key::Text(" ".into())] {
                    host.runtime().update(|_, tx| {
                        tx.focus("header-settings", true);
                    });
                    idle(&mut host);
                    assert_eq!(
                        host.runtime().presented_focus_key(),
                        Some("header-settings"),
                        "{mode}: header-settings focused before {activate:?}"
                    );
                    press(&mut host, activate.clone(), Mods::default());
                    assert!(
                        host.app().settings_dialog.is_open(),
                        "{mode}: {activate:?} on header-settings opened Settings"
                    );
                    close_settings_via(&mut host, CloseRoute::Escape);
                    assert_eq!(
                        host.runtime().presented_focus_key(),
                        Some(view_key),
                        "{mode}: keyboard activation ({activate:?}) on gear returns focus to file list"
                    );
                }

                // Pointer click on gear while a pane-filter field had focus moves focus off the
                // filter before Settings opens, so closing returns to the file list (matching main).
                press(&mut host, Key::Text("f".into()), ctrl());
                let field_key = filter::shown_field_key(host.app()).expect("filter field shown");
                assert_eq!(
                    host.runtime().presented_focus_key(),
                    Some(field_key.as_str())
                );
                click(&mut host, "header-settings");
                assert!(host.app().settings_dialog.is_open());
                close_settings_via(&mut host, CloseRoute::Escape);
                assert_eq!(
                    host.runtime().presented_focus_key(),
                    Some(view_key),
                    "{mode}: clicking gear while filter was focused returns focus to file list"
                );
                if filter::is_open(host.app()) {
                    press(&mut host, Key::Escape, Mods::default());
                }
            }
        },
    );
}

#[test]
fn closing_settings_falls_back_to_file_list_when_filter_unmounts_while_open() {
    hosted(
        MODULE,
        "closing_settings_falls_back_to_file_list_when_filter_unmounts_while_open",
        |mut host| {
            let _folder = open_fixture(&mut host);
            for mode in MODES {
                switch_view(&mut host, mode);
                let view_key = shell::view_focus(host.app()).expect("active view focus key");

                // Open filter field, open Settings, toggle 10xer mode ON (unmounting pane filter).
                press(&mut host, Key::Text("f".into()), ctrl());
                let field_key = filter::shown_field_key(host.app()).expect("filter field shown");
                assert_eq!(
                    host.runtime().presented_focus_key(),
                    Some(field_key.as_str())
                );
                open_ctrl_comma(&mut host);

                host.runtime().update(|app: &mut crate::App, _| {
                    shell::saved(app).change(|s| s.tenxer_mode = true);
                });
                idle(&mut host);
                assert!(
                    filter::shown_field_key(host.app()).is_none(),
                    "{mode}: toggling 10xer mode on unmounts the pane filter field"
                );

                close_settings_via(&mut host, CloseRoute::Escape);
                assert_eq!(
                    host.runtime().presented_focus_key(),
                    Some(view_key),
                    "{mode}: falls back to file list when captured filter field unmounted"
                );

                // In 10xer mode, commit an `f` filter, open Settings, toggle 10xer OFF (closing
                // the `f` filter), and verify closing Settings still returns cleanly to view_key.
                press(&mut host, Key::Text("f".into()), Mods::default());
                type_text(&mut host, "read");
                press(&mut host, Key::Enter, Mods::default());
                wait_for_filter_hits(&mut host, mode);
                open_ctrl_comma(&mut host);

                host.runtime().update(|app: &mut crate::App, _| {
                    shell::saved(app).change(|s| s.tenxer_mode = false);
                });
                idle(&mut host);
                close_settings_via(&mut host, CloseRoute::Escape);
                assert_eq!(
                    host.runtime().presented_focus_key(),
                    Some(view_key),
                    "{mode}: toggling 10xer off while Settings is open returns focus to file list"
                );
            }
        },
    );
}
