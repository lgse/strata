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

fn ctrl() -> Mods {
    Mods {
        ctrl: true,
        ..Mods::default()
    }
}

/// A control that turned itself off leaves the keyboard on the page's entry in the rail.
pub(in crate::settings_dialog) fn assert_keyboard_stepped_aside(host: &Offscreen) {
    let entry = host.app().settings_dialog.page.nav_key();
    let mut elements = host.elements().into_iter();
    let focused = elements.find(|element| !element.exiting && element.focused);
    assert_eq!(focused.and_then(|element| element.key), Some(entry));
}

fn switch_view(host: &mut Offscreen, mode: &str) {
    host.runtime().update(|app, tx| {
        let _ = shell::show_view(app, mode, tx);
        if let Some(view) = shell::view_focus(app) {
            tx.focus(view, true);
        }
    });
    assert!(host.run_until(PATIENCE, |h| {
        match mode {
            "columns" => h.app().columns.listed(0),
            "list" => h
                .app()
                .list
                .single
                .pane
                .listing()
                .is_some_and(|c| *c.load() == Load::Listed),
            "icons" => h
                .app()
                .icons
                .single
                .pane
                .listing()
                .is_some_and(|c| *c.load() == Load::Listed),
            other => panic!("unknown view mode {other}"),
        }
    }));
    idle(host);
}

fn open_ctrl_comma(host: &mut Offscreen) {
    press(host, Key::Text(",".into()), ctrl());
    assert!(host.app().settings_dialog.is_open());
}

fn wait_for_filter_hits(host: &mut Offscreen, mode: &str) {
    assert!(host.run_until(PATIENCE, |h| {
        let shown = if mode == "columns" {
            h.app().columns.shows_hits(0)
        } else {
            h.app().filter.pane.shows()
        };
        shown && filter::targets::displayed_at(h.app(), 0).is_some_and(|e| !e.is_empty())
    }));
    idle(host);
}

fn close_via(host: &mut Offscreen, route: u8) {
    match route {
        0 => press(host, Key::Escape, Mods::default()),
        1 => click_chrome(host, "settings-close"),
        _ => click_at(host, 5.0, 5.0),
    }
    assert!(!host.app().settings_dialog.is_open(), "route {route}");
}

#[test]
fn closing_settings_returns_focus_for_filter_sidebar_gear_and_unmounted_filter() {
    hosted(
        MODULE,
        "closing_settings_returns_focus_for_filter_sidebar_gear_and_unmounted_filter",
        |mut host| {
            let folder = fixture();
            host.app().open(Location::local(folder.path()));
            assert!(host.run_until(PATIENCE, |h| h.app().columns.listed(0)));
            idle(&mut host);

            for (i, mode) in ["columns", "list", "icons"].into_iter().enumerate() {
                switch_view(&mut host, mode);
                let view_key = shell::view_focus(host.app()).unwrap();
                let route = u8::try_from(i).unwrap();

                // Filter field (empty & with query) returns focus and keeps accepting text.
                press(&mut host, Key::Text("f".into()), ctrl());
                let field_key = filter::shown_field_key(host.app()).unwrap();
                assert_eq!(
                    host.runtime().presented_focus_key(),
                    Some(field_key.as_str())
                );
                type_text(&mut host, "read");
                wait_for_filter_hits(&mut host, mode);
                open_ctrl_comma(&mut host);
                close_via(&mut host, route);
                assert_eq!(
                    host.runtime().presented_focus_key(),
                    Some(field_key.as_str()),
                    "{mode}"
                );
                type_text(&mut host, "m");
                assert_eq!(field(&host), Some(("readm".into(), true)));

                // Focused filter result keeps focus & cursor entry across Escape/Close/OutsideClick.
                press(&mut host, Key::Down, Mods::default());
                let before_loc = filter::targets::under_cursor(host.app())
                    .unwrap()
                    .1
                    .location;
                open_ctrl_comma(&mut host);
                close_via(&mut host, (route + 1) % 3);
                assert!(
                    host.runtime().presented_focus_key() == Some(view_key)
                        && filter::is_open(host.app())
                        && filter::targets::under_cursor(host.app())
                            .unwrap()
                            .1
                            .location
                            == before_loc
                );
                press(&mut host, Key::Escape, Mods::default());

                // Sidebar, header gear (click / keyboard), and gear-while-filter-focused return to file list.
                press(
                    &mut host,
                    Key::Text("b".into()),
                    Mods {
                        ctrl: true,
                        shift: true,
                        ..Mods::default()
                    },
                );
                open_ctrl_comma(&mut host);
                close_via(&mut host, 0);
                assert_eq!(host.runtime().presented_focus_key(), Some(view_key));

                click(&mut host, "header-settings");
                close_via(&mut host, route % 2);
                assert_eq!(host.runtime().presented_focus_key(), Some(view_key));

                host.runtime()
                    .update(|_, tx| tx.focus("header-settings", true));
                idle(&mut host);
                press(
                    &mut host,
                    if i == 0 {
                        Key::Enter
                    } else {
                        Key::Text(" ".into())
                    },
                    Mods::default(),
                );
                close_via(&mut host, 0);
                assert_eq!(host.runtime().presented_focus_key(), Some(view_key));

                press(&mut host, Key::Text("f".into()), ctrl());
                click(&mut host, "header-settings");
                close_via(&mut host, 0);
                assert_eq!(host.runtime().presented_focus_key(), Some(view_key));
                if filter::is_open(host.app()) {
                    press(&mut host, Key::Escape, Mods::default());
                }

                // Filter unmounting while Settings open (10xer on/off) falls back to file list.
                press(&mut host, Key::Text("f".into()), ctrl());
                open_ctrl_comma(&mut host);
                host.runtime().update(|a: &mut crate::App, _| {
                    shell::saved(a).change(|s| s.tenxer_mode = true)
                });
                idle(&mut host);
                assert!(filter::shown_field_key(host.app()).is_none());
                close_via(&mut host, 0);
                assert_eq!(host.runtime().presented_focus_key(), Some(view_key));

                press(&mut host, Key::Text("f".into()), Mods::default());
                type_text(&mut host, "read");
                press(&mut host, Key::Enter, Mods::default());
                wait_for_filter_hits(&mut host, mode);
                open_ctrl_comma(&mut host);
                host.runtime().update(|a: &mut crate::App, _| {
                    shell::saved(a).change(|s| s.tenxer_mode = false)
                });
                idle(&mut host);
                close_via(&mut host, 0);
                assert_eq!(host.runtime().presented_focus_key(), Some(view_key));
            }
        },
    );
}
