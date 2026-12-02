// SPDX-License-Identifier: MIT

use rune::{GesturePhase, Key, Mods, WheelEvent};

use super::{
    BUTTON, LIST, MODULE, ctrl, focused, has_state, node, open_in_columns, open_popover,
    popover_open, return_on, shown, wait_popover_closed,
};
use crate::{
    App,
    host::offscreen::Offscreen,
    shell,
    test_support::{
        PATIENCE, fixture,
        view::{self, hosted_with, idle, open, press},
    },
};

fn row_checked_enabled(h: &Offscreen, key: &str) -> (bool, bool) {
    let n = node(h, key).unwrap_or_else(|| panic!("row {key}"));
    (has_state(&n, "checked"), !has_state(&n, "disabled"))
}

fn element_of(h: &Offscreen, key: &str) -> rune::ElementInfo {
    h.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .unwrap()
}

fn click_visible(h: &mut Offscreen, key: &str) {
    let [x, y, w, hh] = element_of(h, key).visible;
    let (cx, cy) = (x + w / 2.0, y + hh / 2.0);
    h.runtime().pointer_move(cx, cy);
    h.runtime().pointer_down(cx, cy);
    h.turn();
    h.runtime().pointer_up(cx, cy);
    idle(h);
}

fn wheel_inside(h: &mut Offscreen, key: &str, dy: f32) {
    let [x, y, w, hh] = element_of(h, key).visible;
    let (cx, cy) = (x + w / 2.0, y + hh / 2.0);
    h.runtime().wheel_event(
        WheelEvent::new(0.0, dy)
            .at(cx, cy)
            .phase(GesturePhase::Began),
    );
    h.runtime().wheel_event(
        WheelEvent::new(0.0, 0.0)
            .at(cx, cy)
            .phase(GesturePhase::Ended),
    );
    idle(h);
}

fn badges(h: &Offscreen) -> Vec<String> {
    h.elements()
        .into_iter()
        .filter(|e| !e.exiting && e.opacity > 0.0 && e.key.as_deref() == Some("badge"))
        .filter_map(|e| e.text)
        .collect()
}

fn assert_contained(h: &Offscreen, vp: (f32, f32)) {
    let s = element_of(h, "appearance-popover").visible;
    assert!(s[0] >= 0.0 && s[1] >= 0.0 && s[0] + s[2] <= vp.0 + 0.5 && s[1] + s[3] <= vp.1 + 0.5);
    for el in h.elements().into_iter().filter(|e| {
        !e.exiting
            && e.opacity > 0.0
            && e.text.is_some()
            && e.path.contains("/appearance-popover/")
            && e.rect[2] > 0.0
    }) {
        assert!(el.rect[0] >= s[0] - 0.5 && el.rect[0] + el.rect[2] <= s[0] + s[2] + 0.5);
    }
}

#[test]
fn popover_rows_shortcuts_stepper_sizes_and_view_switching() {
    let name = "popover::popover_rows_shortcuts_stepper_sizes_and_view_switching";
    hosted_with(
        MODULE,
        "columns",
        "columns_show_sizes = false\n".into(),
        name,
        |mut host| {
            let folder = fixture();
            open_in_columns(&mut host, folder.path());
            press(&mut host, Key::Down, Mods::default());
            assert!(badges(&host).is_empty());

            open_popover(&mut host);
            assert!(
                has_state(&node(&host, BUTTON).unwrap(), "checked")
                    && focused(&mut host).as_deref() == Some("appearance-columns")
            );
            assert_eq!(
                row_checked_enabled(&host, "appearance-group"),
                (false, false)
            );

            // Window view shortcuts blocked while open; Escape closes to button.
            press(&mut host, Key::Command('3'), ctrl());
            assert!(shown(&host) == Some("Columns") && popover_open(&host));
            press(&mut host, Key::Escape, Mods::default());
            wait_popover_closed(&mut host, "Escape");
            assert_eq!(focused(&mut host).as_deref(), Some(BUTTON));

            // Text stepper stays open without dock notices; Show sizes toggles badges live.
            open_popover(&mut host);
            for (btn, px) in [
                ("appearance-text-larger", 14),
                ("appearance-text-smaller", 13),
                ("appearance-text-larger", 14),
                ("appearance-text-reset", 13),
            ] {
                return_on(&mut host, btn);
                assert!(host.run_until(PATIENCE, |h| {
                    shell::preferences(h.app()).text_size.root_font_px() == px
                }));
                assert!(
                    popover_open(&host) && crate::transfer::dock_notices(host.app()).is_empty()
                );
            }

            return_on(&mut host, "appearance-column-sizes");
            wait_popover_closed(&mut host, "Show sizes");
            assert!(shell::preferences(host.app()).columns_show_sizes);
            assert!(host.run_until(PATIENCE, |h| badges(h).contains(&"3 items".to_owned())));

            open_popover(&mut host);
            return_on(&mut host, "appearance-list");
            wait_popover_closed(&mut host, "List");
            assert!(
                shown(&host) == Some("List")
                    && shell::preferences(host.app()).browser_mode == "list"
            );
            assert_eq!(focused(&mut host).as_deref(), shell::view_focus(host.app()));
            open_popover(&mut host);
            assert!(node(&host, "appearance-column-sizes").is_none());
        },
    );
}

#[test]
fn popover_list_controls_group_hidden_and_customize_columns() {
    let name = "popover::popover_list_controls_group_hidden_and_customize_columns";
    hosted_with(MODULE, "list", String::new(), name, |mut host| {
        let folder = fixture();
        open(&mut host, LIST, folder.path());

        // Toggling Group by file type closes active filter and preserves selection.
        press(&mut host, Key::End, Mods::default());
        press(&mut host, Key::Up, Mods::default());
        let held_before = view::browser_holds(&host);
        for ch in "todo".chars() {
            press(&mut host, Key::Text(ch.to_string()), Mods::default());
        }
        view::wait(&mut host, LIST, "filtered", |s| s.names() == ["todo.txt"]);

        open_popover(&mut host);
        assert!(row_checked_enabled(&host, "appearance-group").1);
        return_on(&mut host, "appearance-group");
        wait_popover_closed(&mut host, "Group");
        assert!(
            shell::preferences(host.app()).group_by_type
                && !host.app().filter.pane.shows()
                && view::browser_holds(&host) == held_before
                && element_of(&host, BUTTON).focus_visible
        );
        view::wait(&mut host, LIST, "grouped", |s| s.entries.len() == 5);
        assert!(host.app().browser().shows_type_groups(0));

        // Pointer-toggling Group by file type returns focus to Appearance without a focus ring.
        click_visible(&mut host, BUTTON);
        assert!(host.run_until(PATIENCE, popover_open));
        click_visible(&mut host, "appearance-group");
        wait_popover_closed(&mut host, "Group pointer");
        assert!(
            !shell::preferences(host.app()).group_by_type
                && focused(&mut host).as_deref() == Some(BUTTON)
                && !element_of(&host, BUTTON).focus_visible
        );

        // Hidden files toggles show_hidden; Customize columns opens List headings menu and hides in Columns view.
        open_popover(&mut host);
        return_on(&mut host, "appearance-hidden");
        wait_popover_closed(&mut host, "Hidden");
        assert!(
            host.app().browser().preferences().show_hidden
                && focused(&mut host).as_deref() == Some(BUTTON)
        );

        open_popover(&mut host);
        return_on(&mut host, "appearance-customize-columns");
        wait_popover_closed(&mut host, "Customize");
        assert!(host.run_until(PATIENCE, |h| {
            !view::all(&h.tree(), &|n| {
                n["role"] == "menu-item-check-box" && n["name"] == "Size"
            })
            .is_empty()
        }));
        press(&mut host, Key::Escape, Mods::default());
        press(&mut host, Key::Command('1'), ctrl());
        open_popover(&mut host);
        assert!(node(&host, "appearance-customize-columns").is_none());
    });
}

#[test]
fn popover_viewport_fit_scrolling_and_localization_clamping() {
    let name = "popover::popover_viewport_fit_scrolling_and_localization_clamping";
    hosted_with(
        MODULE,
        "columns",
        "language = \"ru\"\ntext_size = 13\n".into(),
        name,
        |mut host| {
            let folder = fixture();
            open_in_columns(&mut host, folder.path());
            host.runtime().set_viewport((1200.0, 760.0), 1.0);
            idle(&mut host);

            open_popover(&mut host);
            assert_contained(&host, (1200.0, 760.0));
            assert_eq!(
                element_of(&host, "appearance-frame-snap-1")
                    .label
                    .as_deref(),
                Some("Просторная")
            );
            click_visible(&mut host, "appearance-frame-snap-1");
            assert_eq!(host.app().look.frame.inset, 4.0);

            // Short viewport clips & scrolls via Shift+Tab wrap, Tab wrap, and wheel even at 48px text.
            press(&mut host, Key::Escape, Mods::default());
            wait_popover_closed(&mut host, "Escape");
            host.runtime().set_viewport((420.0, 320.0), 1.0);
            idle(&mut host);
            open_popover(&mut host);
            assert_contained(&host, (420.0, 320.0));
            assert!(element_of(&host, "appearance-popover-scroll-area").clips);

            press(
                &mut host,
                Key::Tab,
                Mods {
                    shift: true,
                    ..Mods::default()
                },
            );
            assert!(
                focused(&mut host).as_deref() == Some("appearance-hidden")
                    && element_of(&host, "appearance-hidden").scrolled[1] > 0.0
            );
            press(&mut host, Key::Tab, Mods::default());
            assert_eq!(focused(&mut host).as_deref(), Some("appearance-columns"));

            host.runtime().update(|a: &mut App, _| {
                shell::saved(a)
                    .change(|s| s.text_size = strata_desktop::settings::TextSize::new(48));
                shell::follow_look(a);
            });
            for _ in 0..3 {
                host.turn();
            }
            idle(&mut host);
            assert_contained(&host, (420.0, 320.0));
            for _ in 0..16 {
                wheel_inside(&mut host, "appearance-popover", -240.0);
            }
            click_visible(&mut host, "appearance-hidden");
            wait_popover_closed(&mut host, "Hidden");
            assert!(host.app().browser().preferences().show_hidden);
        },
    );
}
