// SPDX-License-Identifier: MIT

use rune::{GesturePhase, Key, KeyEvent, Mods, Tx, WheelEvent};
use serde_json::Value;

use super::{LIST, MODULE, ctrl, shown};
use crate::{
    App,
    host::offscreen::Offscreen,
    shell,
    test_support::{
        PATIENCE, fixture, send_key,
        view::{self, hosted_with, open},
    },
};

const BUTTON: &str = "header-appearance";

pub(super) fn idle(host: &mut Offscreen) {
    while host.turn() {
        host.runtime().settle_all();
    }
}

fn node(host: &Offscreen, key: &str) -> Option<Value> {
    let tree = host.tree();
    view::all(&tree, &|node| node["key"] == key)
        .into_iter()
        .next()
        .cloned()
}

fn has(node: &Value, state: &str) -> bool {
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

pub(super) fn press(host: &mut Offscreen, key: Key, mods: Mods) {
    send_key(host, KeyEvent { key, mods });
    idle(host);
}

/// Return on the element keyed `key`, with the keyboard given to it first.
pub(super) fn return_on(host: &mut Offscreen, key: &'static str) {
    host.runtime()
        .update(move |_: &mut App, tx: &mut Tx| tx.focus(key, true));
    idle(host);
    press(host, Key::Enter, Mods::default());
}

fn is_open(host: &Offscreen) -> bool {
    node(host, "appearance-columns").is_some()
}

/// Opens the popover from the header's Appearance button.
pub(super) fn open_popover(host: &mut Offscreen) {
    return_on(host, BUTTON);
    let opened = host.run_until(PATIENCE, is_open);
    assert!(opened, "Return on Appearance opened its popover");
    idle(host);
}

pub(super) fn wait_closed(host: &mut Offscreen, after: &str) {
    let closed = host.run_until(PATIENCE, |host| !is_open(host));
    assert!(closed, "{after} closed the popover");
}

/// A row's role, name and description, and whether it is checked and sensitive.
fn row(host: &Offscreen, key: &str) -> (String, String, String, bool, bool) {
    let node = node(host, key).unwrap_or_else(|| panic!("the row {key}"));
    (
        view::text(&node, "role"),
        view::text(&node, "name"),
        view::text(&node, "description"),
        has(&node, "checked"),
        !has(&node, "disabled"),
    )
}

fn in_columns(name: &'static str, run: impl FnOnce(Offscreen)) {
    hosted_with(MODULE, "columns", String::new(), name, run);
}

/// Opens the fixture in Columns and waits for the browser to list it.
fn open_in_columns(host: &mut Offscreen, folder: &std::path::Path) {
    host.app().open(strata_core::model::Location::local(folder));
    let browser = host.app().browser().clone();
    let listed = host.run_until(PATIENCE, |_| {
        browser
            .column_snapshot(0)
            .is_some_and(|column| !column.loading)
    });
    assert!(listed, "the folder to be listed");
    idle(host);
}

#[test]
fn the_button_opens_the_popover_on_its_first_row_named_as_gtks() {
    in_columns(
        "popover::the_button_opens_the_popover_on_its_first_row_named_as_gtks",
        |mut host| {
            let folder = fixture();
            open_in_columns(&mut host, folder.path());
            let button = node(&host, BUTTON).expect("the Appearance button");
            assert_eq!(view::text(&button, "name"), "Appearance");
            assert!(!has(&button, "checked"));

            open_popover(&mut host);
            assert!(has(&node(&host, BUTTON).expect("the button"), "checked"));
            assert_eq!(focused(&mut host).as_deref(), Some("appearance-columns"));
            let cases = [
                (
                    "appearance-columns",
                    "menu-item-radio",
                    "Columns",
                    "",
                    true,
                    true,
                ),
                (
                    "appearance-icons",
                    "menu-item-radio",
                    "Icons",
                    "",
                    false,
                    true,
                ),
                (
                    "appearance-list",
                    "menu-item-radio",
                    "List",
                    "",
                    false,
                    true,
                ),
                (
                    "appearance-preview",
                    "button",
                    "Preview panel",
                    "Toggle preview panel while browsing (Space)",
                    true,
                    true,
                ),
                (
                    "appearance-group",
                    "menu-item-check-box",
                    "Group by file type",
                    "Group List entries under file-type headings",
                    false,
                    false,
                ),
                (
                    "appearance-hidden",
                    "menu-item-check-box",
                    "Hidden files",
                    "Ctrl+H",
                    false,
                    true,
                ),
            ];
            for (key, role, name, description, checked, sensitive) in cases {
                let expected = (
                    role.to_owned(),
                    name.to_owned(),
                    description.to_owned(),
                    checked,
                    sensitive,
                );
                assert_eq!(row(&host, key), expected, "{key}");
            }
        },
    );
}

#[test]
fn a_view_row_shows_its_view_and_closes_the_popover() {
    in_columns(
        "popover::a_view_row_shows_its_view_and_closes_the_popover",
        |mut host| {
            let folder = fixture();
            open_in_columns(&mut host, folder.path());
            assert_eq!(
                crate::appearance::button_icon(host.app()),
                strata_kit::icons::IconName::ViewColumns
            );
            open_popover(&mut host);
            return_on(&mut host, "appearance-list");
            wait_closed(&mut host, "the List row");

            assert_eq!(shown(&host), Some("List"));
            assert_eq!(
                crate::appearance::button_icon(host.app()),
                strata_kit::icons::IconName::ViewList
            );
            assert_eq!(shell::preferences(host.app()).browser_mode, "list");
            assert_eq!(focused(&mut host).as_deref(), shell::view_focus(host.app()));

            open_popover(&mut host);
            return_on(&mut host, "appearance-icons");
            wait_closed(&mut host, "the Icons row");
            assert_eq!(
                crate::appearance::button_icon(host.app()),
                strata_kit::icons::IconName::ViewIcons
            );
        },
    );
}

#[test]
fn the_popover_keeps_the_windows_keys_and_escape_closes_it() {
    in_columns(
        "popover::the_popover_keeps_the_windows_keys_and_escape_closes_it",
        |mut host| {
            let folder = fixture();
            open_in_columns(&mut host, folder.path());
            open_popover(&mut host);

            press(&mut host, Key::Command('3'), ctrl());
            assert_eq!(shown(&host), Some("Columns"));
            assert!(is_open(&host), "Ctrl+3 left the popover open");

            press(&mut host, Key::Escape, Mods::default());
            wait_closed(&mut host, "Escape");
            assert_eq!(focused(&mut host).as_deref(), Some(BUTTON));
        },
    );
}

#[test]
fn the_stepper_changes_the_text_size_and_stays_open() {
    in_columns(
        "popover::the_stepper_changes_the_text_size_and_stays_open",
        |mut host| {
            let folder = fixture();
            open_in_columns(&mut host, folder.path());
            open_popover(&mut host);
            return_on(&mut host, "appearance-text-larger");
            let grew = host.run_until(PATIENCE, |host| {
                shell::preferences(host.app()).text_size.root_font_px() == 14
            });
            assert!(grew, "Increase text size");
            assert!(
                crate::transfer::dock_notices(host.app()).is_empty(),
                "Appearance popover Increase must not emit a dock notice"
            );
            assert!(is_open(&host), "the stepper left the popover open");
            let reset = row(&host, "appearance-text-reset");
            assert_eq!(
                (reset.1.as_str(), reset.2.as_str()),
                ("14 px", "Reset text size (Ctrl+0)")
            );
            assert_eq!(
                row(&host, "appearance-text-larger").1,
                "Increase text size (Ctrl++)"
            );
            assert_eq!(
                row(&host, "appearance-text-smaller").1,
                "Decrease text size (Ctrl+−)"
            );

            return_on(&mut host, "appearance-text-smaller");
            let shrank = host.run_until(PATIENCE, |host| {
                shell::preferences(host.app()).text_size.root_font_px() == 13
            });
            assert!(shrank, "Decrease text size");
            assert!(
                crate::transfer::dock_notices(host.app()).is_empty(),
                "Appearance popover Decrease must not emit a dock notice"
            );

            return_on(&mut host, "appearance-text-larger");
            let grew_again = host.run_until(PATIENCE, |host| {
                shell::preferences(host.app()).text_size.root_font_px() == 14
            });
            assert!(grew_again, "Increase text size before reset");

            return_on(&mut host, "appearance-text-reset");
            let reset = host.run_until(PATIENCE, |host| {
                shell::preferences(host.app()).text_size.root_font_px() == 13
            });
            assert!(reset, "the size's button reset it");
            assert!(
                crate::transfer::dock_notices(host.app()).is_empty(),
                "Appearance popover Reset must not emit a dock notice"
            );
        },
    );
}

#[test]
fn group_by_file_type_regroups_the_list_and_hidden_files_shows_them() {
    hosted_with(
        MODULE,
        "list",
        String::new(),
        "popover::group_by_file_type_regroups_the_list_and_hidden_files_shows_them",
        |mut host| {
            let folder = fixture();
            open(&mut host, LIST, folder.path());
            press(&mut host, Key::End, Mods::default());
            press(&mut host, Key::Up, Mods::default());
            let cursor = view::seen(&host, LIST).focused;
            assert_eq!(cursor.as_deref(), Some("readme.md"));
            open_popover(&mut host);
            assert!(
                row(&host, "appearance-group").4,
                "Group is sensitive in List"
            );

            return_on(&mut host, "appearance-group");
            wait_closed(&mut host, "Group by file type");
            assert!(shell::preferences(host.app()).group_by_type);
            assert_eq!(
                focused(&mut host).as_deref(),
                Some(BUTTON),
                "the keyboard stays on the Appearance button through the regroup, as on GTK"
            );
            let browser = host.app().browser().clone();
            assert!(
                browser.shows_type_groups(0),
                "the browser groups the folder"
            );
            let headings = |host: &Offscreen| {
                let tree = host.tree();
                view::all(&tree, &|node| node["role"] == "heading").len()
            };
            idle(&mut host);
            assert!(
                headings(&host) > 0,
                "the List view shows the file-type groups at once"
            );
            assert_eq!(
                view::seen(&host, LIST).focused,
                cursor,
                "the cursor stays on its entry through the regroup"
            );

            open_popover(&mut host);
            assert!(row(&host, "appearance-group").3, "Group is checked");
            return_on(&mut host, "appearance-hidden");
            wait_closed(&mut host, "Hidden files");
            assert!(browser.preferences().show_hidden);
            assert_eq!(focused(&mut host).as_deref(), Some(BUTTON));
            open_popover(&mut host);
            assert!(row(&host, "appearance-hidden").3, "Hidden files is checked");
        },
    );
}

#[test]
fn group_by_file_type_closes_a_typed_query_in_the_list() {
    hosted_with(
        MODULE,
        "list",
        String::new(),
        "popover::group_by_file_type_closes_a_typed_query_in_the_list",
        |mut host| {
            let folder = fixture();
            open(&mut host, LIST, folder.path());
            for character in "todo".chars() {
                press(&mut host, Key::Text(character.to_string()), Mods::default());
            }
            view::wait(&mut host, LIST, "the typed query's one result", |seen| {
                seen.names() == ["todo.txt"]
            });
            let held = view::browser_holds(&host);

            open_popover(&mut host);
            return_on(&mut host, "appearance-group");
            wait_closed(&mut host, "Group by file type");

            assert!(shell::preferences(host.app()).group_by_type);
            assert_eq!(view::field(&host), None, "the filter's field closed");
            assert!(
                !host.app().filter.pane.shows(),
                "the filter's results closed"
            );
            let shown = view::wait(&mut host, LIST, "the whole folder, grouped", |seen| {
                seen.entries.len() == 5
            });
            assert!(
                shown.names().contains(&"todo.txt") && shown.names().contains(&"archive"),
                "the folder's own entries show: {shown:#?}"
            );
            assert_eq!(
                focused(&mut host).as_deref(),
                Some(BUTTON),
                "the keyboard stays on the Appearance button"
            );
            assert_eq!(
                view::browser_holds(&host),
                held,
                "the browser's selection from before the query stays"
            );
        },
    );
}

#[test]
fn customize_columns_opens_the_list_columns_menu() {
    hosted_with(
        MODULE,
        "list",
        String::new(),
        "popover::customize_columns_opens_the_list_columns_menu",
        |mut host| {
            let folder = fixture();
            open(&mut host, LIST, folder.path());
            open_popover(&mut host);
            assert_eq!(
                row(&host, "appearance-customize-columns"),
                (
                    "menu-item".to_owned(),
                    "Customize columns…".to_owned(),
                    String::new(),
                    false,
                    true
                )
            );

            return_on(&mut host, "appearance-customize-columns");
            wait_closed(&mut host, "Customize columns…");
            let size = |host: &Offscreen| {
                let tree = host.tree();
                let items = view::all(&tree, &|node| {
                    node["role"] == "menu-item-check-box" && node["name"] == "Size"
                });
                !items.is_empty()
            };
            let opened = host.run_until(PATIENCE, size);
            assert!(opened, "the columns menu to open");
            let focus = focused(&mut host).unwrap_or_default();
            assert!(
                focus.starts_with("list-headings-menu"),
                "the keyboard is in the columns menu: {focus}"
            );

            press(&mut host, Key::Escape, Mods::default());
            assert_eq!(
                focused(&mut host).as_deref(),
                Some("list"),
                "Escape gives the keyboard back to the table, whose headings GTK's popover is on"
            );
            press(&mut host, Key::Command('1'), ctrl());
            open_popover(&mut host);
            assert!(
                node(&host, "appearance-customize-columns").is_none(),
                "no Customize columns… in Columns"
            );
        },
    );
}

fn badges(host: &Offscreen) -> Vec<String> {
    host.elements()
        .into_iter()
        .filter(|element| !element.exiting && element.opacity > 0.0)
        .filter(|element| element.key.as_deref() == Some("badge"))
        .filter_map(|element| element.text)
        .collect()
}

#[test]
fn show_sizes_saves_the_setting_and_the_columns_follow() {
    hosted_with(
        MODULE,
        "columns",
        "columns_show_sizes = false\n".to_owned(),
        "popover::show_sizes_saves_the_setting_and_the_columns_follow",
        |mut host| {
            let folder = fixture();
            open_in_columns(&mut host, folder.path());
            press(&mut host, Key::Down, Mods::default());
            let selected = |host: &Offscreen| view::browser_holds(host).0;
            assert_eq!(selected(&host), ["documents"]);
            assert!(badges(&host).is_empty(), "no badge while sizes are off");
            open_popover(&mut host);
            assert_eq!(
                row(&host, "appearance-column-sizes"),
                (
                    "menu-item-check-box".to_owned(),
                    "Show sizes in Columns view".to_owned(),
                    String::new(),
                    false,
                    true
                )
            );

            return_on(&mut host, "appearance-column-sizes");
            wait_closed(&mut host, "Show sizes in Columns view");
            assert!(shell::preferences(host.app()).columns_show_sizes);
            let counted = host.run_until(PATIENCE, |host| {
                badges(host).contains(&"3 items".to_owned())
            });
            assert!(counted, "the selected folder's badge: {:?}", badges(&host));

            open_popover(&mut host);
            assert!(row(&host, "appearance-column-sizes").3, "checked while on");
            return_on(&mut host, "appearance-column-sizes");
            wait_closed(&mut host, "Show sizes in Columns view");
            assert!(!shell::preferences(host.app()).columns_show_sizes);
            idle(&mut host);
            assert!(badges(&host).is_empty(), "no badge once sizes are off");

            press(&mut host, Key::Command('3'), ctrl());
            open_popover(&mut host);
            assert!(
                node(&host, "appearance-column-sizes").is_none(),
                "no Show sizes in List"
            );
        },
    );
}

fn rect_of(host: &Offscreen, key: &str) -> [f32; 4] {
    host.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("{key} is drawn"))
        .visible
}

fn click_visible(host: &mut Offscreen, key: &str) {
    let [x, y, w, h] = rect_of(host, key);
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    host.runtime().pointer_move(cx, cy);
    host.runtime().pointer_down(cx, cy);
    host.turn();
    host.runtime().pointer_up(cx, cy);
    idle(host);
}

fn wheel_inside(host: &mut Offscreen, key: &str, dy: f32) {
    let [x, y, w, h] = rect_of(host, key);
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    host.runtime().wheel_event(
        WheelEvent::new(0.0, dy)
            .at(cx, cy)
            .phase(GesturePhase::Began),
    );
    host.runtime().wheel_event(
        WheelEvent::new(0.0, 0.0)
            .at(cx, cy)
            .phase(GesturePhase::Ended),
    );
    idle(host);
}

fn assert_surface_and_texts_contained(host: &Offscreen, surface_key: &str, vp: (f32, f32)) {
    let surface = rect_of(host, surface_key);
    assert!(
        surface[0] >= 0.0
            && surface[1] >= 0.0
            && surface[0] + surface[2] <= vp.0 + 0.5
            && surface[1] + surface[3] <= vp.1 + 0.5,
        "{surface_key} {surface:?} must stay inside viewport {vp:?}"
    );
    let surface_right = surface[0] + surface[2];
    let marker = format!("/{surface_key}/");
    let texts: Vec<_> = host
        .elements()
        .into_iter()
        .filter(|e| {
            !e.exiting
                && e.opacity > 0.0
                && e.text.is_some()
                && e.path.contains(&marker)
                && e.rect[2] > 0.0
        })
        .collect();
    assert!(!texts.is_empty(), "{surface_key} must draw text elements");
    for el in texts {
        assert!(
            el.rect[0] >= surface[0] - 0.5 && el.rect[0] + el.rect[2] <= surface_right + 0.5,
            "text {:?} rect {:?} bleeds outside {surface_key} {:?}",
            el.text,
            el.rect,
            surface
        );
    }
}

#[test]
fn large_text_size_fits_labels_and_scrolls_bottom_controls_into_view() {
    hosted_with(
        MODULE,
        "list",
        "text_size = 24\n".to_owned(),
        "popover::large_text_size_fits_labels_and_scrolls_bottom_controls_into_view",
        |mut host| {
            let folder = fixture();
            open(&mut host, LIST, folder.path());
            host.runtime().set_viewport((1200.0, 760.0), 1.0);
            idle(&mut host);

            open_popover(&mut host);
            let surface = rect_of(&host, "appearance-popover");
            assert!(
                surface[2] > 260.0,
                "Appearance popover widens past 260 px at 24 px text size: {surface:?}"
            );
            assert_surface_and_texts_contained(&host, "appearance-popover", (1200.0, 760.0));
            let ui_font = host.app().look.kit.ty.ui;
            for label in ["Preview panel", "Group by file type", "Customize columns…"] {
                let el = host
                    .elements()
                    .into_iter()
                    .find(|e| {
                        !e.exiting
                            && e.path.contains("/appearance-popover/")
                            && e.text.as_deref() == Some(label)
                    })
                    .unwrap_or_else(|| panic!("{label} drawn"));
                let full_w = rune::text::advance(label, ui_font);
                assert!(
                    el.rect[2] + 1.0 >= full_w,
                    "{label:?} truncated at 1200x760: box {} < advance {full_w} (surface {surface:?})",
                    el.rect[2]
                );
            }

            // Scroll down inside the popover so bottom controls are visible and clickable.
            for _ in 0..8 {
                wheel_inside(&mut host, "appearance-popover", -200.0);
            }
            let hidden = rect_of(&host, "appearance-hidden");
            let customize = rect_of(&host, "appearance-customize-columns");
            for (name, rect) in [
                ("appearance-customize-columns", customize),
                ("appearance-hidden", hidden),
            ] {
                assert!(
                    rect[3] >= 24.0
                        && rect[1] >= surface[1] - 0.5
                        && rect[1] + rect[3] <= surface[1] + surface[3] + 0.5
                        && rect[1] + rect[3] <= 760.0 + 0.5,
                    "{name} {rect:?} must be fully reachable inside {surface:?}"
                );
            }
            assert!(!host.app().browser().preferences().show_hidden);
            click_visible(&mut host, "appearance-hidden");
            wait_closed(&mut host, "clicking scrolled Hidden files");
            assert!(
                host.app().browser().preferences().show_hidden,
                "scrolled Hidden files toggles show_hidden"
            );

            // Re-open, scroll down, and verify Customize columns… opens the List Columns menu.
            open_popover(&mut host);
            for _ in 0..8 {
                wheel_inside(&mut host, "appearance-popover", -200.0);
            }
            click_visible(&mut host, "appearance-customize-columns");
            wait_closed(&mut host, "clicking scrolled Customize columns…");
            let columns_open = host.run_until(PATIENCE, |host| {
                let tree = host.tree();
                !view::all(&tree, &|node| {
                    node["role"] == "menu-item-check-box" && node["name"] == "Size"
                })
                .is_empty()
            });
            assert!(
                columns_open,
                "scrolled Customize columns… opens List Columns menu"
            );
            press(&mut host, Key::Escape, Mods::default());

            // Narrow/short viewport at 48 px text size still keeps the popover inside bounds.
            host.runtime().update(|app: &mut App, _| {
                shell::saved(app)
                    .change(|s| s.text_size = strata_desktop::settings::TextSize::new(48));
                shell::follow_look(app);
            });
            host.runtime().set_viewport((420.0, 320.0), 1.0);
            idle(&mut host);

            open_popover(&mut host);
            assert_surface_and_texts_contained(&host, "appearance-popover", (420.0, 320.0));
            for _ in 0..16 {
                wheel_inside(&mut host, "appearance-popover", -240.0);
            }
            let hidden = rect_of(&host, "appearance-hidden");
            assert!(
                hidden[3] > 0.0 && hidden[1] + hidden[3] <= 320.0 + 0.5,
                "Hidden files {hidden:?} stays reachable in a 420x320 viewport at 48 px"
            );
            click_visible(&mut host, "appearance-hidden");
            wait_closed(&mut host, "clicking scrolled Hidden files at 420x320");
            assert!(
                !host.app().browser().preferences().show_hidden,
                "clicking Hidden files in short viewport toggles show_hidden back off"
            );
        },
    );
}

fn element_of(host: &Offscreen, key: &str) -> rune::ElementInfo {
    host.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("{key} is drawn"))
}

fn assert_fully_visible_inside(el: &rune::ElementInfo, surface: [f32; 4], name: &str) {
    assert!(
        el.visible[3] >= el.rect[3] - 0.5
            && el.visible[1] >= surface[1] - 0.5
            && el.visible[1] + el.visible[3] <= surface[1] + surface[3] + 0.5,
        "{name} visible {:?} (rect {:?}) must fit inside surface {surface:?}",
        el.visible,
        el.rect
    );
}

#[test]
fn short_window_clips_and_scrolls_appearance_popover_by_keyboard_and_wheel() {
    in_columns(
        "popover::short_window_clips_and_scrolls_appearance_popover_by_keyboard_and_wheel",
        |mut host| {
            let folder = fixture();
            open_in_columns(&mut host, folder.path());
            host.runtime().set_viewport((420.0, 320.0), 1.0);
            idle(&mut host);

            open_popover(&mut host);
            assert_surface_and_texts_contained(&host, "appearance-popover", (420.0, 320.0));
            let surface = rect_of(&host, "appearance-popover");

            let scroll_area = element_of(&host, "appearance-popover-scroll-area");
            assert!(
                scroll_area.clips,
                "popover scroll area must clip content inside rounded surface"
            );
            let viewport = host
                .elements()
                .into_iter()
                .find(|e| !e.exiting && e.path.contains("/appearance-popover/") && e.scroll_axes[1])
                .expect("Appearance popover must contain a vertical scroll viewport");
            assert!(
                viewport.rect[1] + viewport.rect[3] <= surface[1] + surface[3] + 0.5,
                "scroll viewport {:?} must stay within surface {surface:?}",
                viewport.rect
            );

            // Initially scrolled to top: top row fits while lower controls are clipped inside.
            assert_fully_visible_inside(
                &element_of(&host, "appearance-columns"),
                surface,
                "appearance-columns",
            );
            for clipped_key in ["appearance-text-smaller", "appearance-hidden"] {
                let clipped = element_of(&host, clipped_key);
                assert!(
                    clipped.visible[3] <= 0.5,
                    "{clipped_key} must be clipped inside short popover before scrolling: {:?}",
                    clipped.visible
                );
            }

            // Shift+Tab wraps focus to Hidden files and scrolls it into view.
            let shift = Mods {
                shift: true,
                ..Mods::default()
            };
            press(&mut host, Key::Tab, shift);
            assert_eq!(focused(&mut host).as_deref(), Some("appearance-hidden"));
            let hidden = element_of(&host, "appearance-hidden");
            assert!(
                hidden.scrolled[1] > 0.0,
                "Shift+Tab to Hidden files must scroll the popover down: {:?}",
                hidden.scrolled
            );
            assert_fully_visible_inside(&hidden, surface, "appearance-hidden after Shift+Tab");

            // Tab wraps back to Columns and scrolls it back into view at the top.
            press(&mut host, Key::Tab, Mods::default());
            assert_eq!(focused(&mut host).as_deref(), Some("appearance-columns"));
            assert_fully_visible_inside(
                &element_of(&host, "appearance-columns"),
                surface,
                "appearance-columns after Tab wrap",
            );

            // Wheel scrolling reveals Hidden files inside the viewport so clicking toggles it.
            for _ in 0..8 {
                wheel_inside(&mut host, "appearance-popover", -200.0);
            }
            let hidden_after_wheel = element_of(&host, "appearance-hidden");
            assert!(
                hidden_after_wheel.scrolled[1] > 0.0,
                "wheel must scroll Appearance popover on a 420x320 window"
            );
            assert_fully_visible_inside(
                &hidden_after_wheel,
                surface,
                "appearance-hidden after wheel",
            );
            assert!(!host.app().browser().preferences().show_hidden);
            click_visible(&mut host, "appearance-hidden");
            wait_closed(&mut host, "clicking scrolled Hidden files at 420x320");
            assert!(
                host.app().browser().preferences().show_hidden,
                "clicking scrolled Hidden files toggles show_hidden"
            );
        },
    );
}

#[test]
fn normal_window_fits_appearance_popover_without_vertical_overflow() {
    in_columns(
        "popover::normal_window_fits_appearance_popover_without_vertical_overflow",
        |mut host| {
            let folder = fixture();
            open_in_columns(&mut host, folder.path());
            host.runtime().set_viewport((1200.0, 760.0), 1.0);
            idle(&mut host);

            open_popover(&mut host);
            assert_surface_and_texts_contained(&host, "appearance-popover", (1200.0, 760.0));
            let surface = rect_of(&host, "appearance-popover");

            for key in [
                "appearance-columns",
                "appearance-text-smaller",
                "appearance-hidden",
            ] {
                let el = element_of(&host, key);
                assert_eq!(el.scrolled[1], 0.0, "{key} starts unscrolled");
                assert_fully_visible_inside(&el, surface, key);
            }

            wheel_inside(&mut host, "appearance-popover", -200.0);
            assert_eq!(
                element_of(&host, "appearance-hidden").scrolled[1],
                0.0,
                "default 1200x760 Appearance popover must not overflow vertically"
            );
        },
    );
}

fn assert_snap_buttons_separated_and_contained(host: &Offscreen, surface: [f32; 4], context: &str) {
    let surface_left = surface[0];
    let surface_right = surface[0] + surface[2];
    let small_font = host.app().look.kit.ty.small;
    for slider_key in ["appearance-frame", "appearance-content"] {
        let slider = element_of(host, slider_key);
        let snap0 = element_of(host, &format!("{slider_key}-snap-0"));
        let snap1 = element_of(host, &format!("{slider_key}-snap-1"));
        for (which, snap, expected_label) in [
            ("snap-0", &snap0, "Компактная"),
            ("snap-1", &snap1, "Просторная"),
        ] {
            assert_eq!(
                snap.label.as_deref(),
                Some(expected_label),
                "{context}: {slider_key}-{which} should be localized to Russian"
            );
            assert!(
                snap.rect[0] >= surface_left - 0.5
                    && snap.rect[0] + snap.rect[2] <= surface_right + 0.5,
                "{context}: {slider_key}-{which} {:?} must stay inside surface {surface:?}",
                snap.rect
            );
            assert!(
                snap.rect[0] >= slider.rect[0] - 0.5
                    && snap.rect[0] + snap.rect[2] <= slider.rect[0] + slider.rect[2] + 0.5,
                "{context}: {slider_key}-{which} {:?} must stay inside slider {:?}",
                snap.rect,
                slider.rect
            );
            let advance = rune::text::advance(expected_label, small_font);
            assert!(
                snap.rect[2] + 0.5 >= advance,
                "{context}: {slider_key}-{which} width {} < text advance {advance}",
                snap.rect[2]
            );
        }
        let gap = snap1.rect[0] - (snap0.rect[0] + snap0.rect[2]);
        assert!(
            gap >= 8.0 - 0.01,
            "{context}: {slider_key} snap buttons gap {gap:.2} < 8.0 (snap0 {:?}, snap1 {:?}, slider {:?}, surface {surface:?})",
            snap0.rect,
            snap1.rect,
            slider.rect
        );
    }
}

#[test]
fn russian_locale_density_snap_buttons_fit_with_gap_at_default_and_large_text_sizes() {
    hosted_with(
        MODULE,
        "columns",
        "language = \"ru\"\ntext_size = 13\n".to_owned(),
        "popover::russian_locale_density_snap_buttons_fit_with_gap_at_default_and_large_text_sizes",
        |mut host| {
            let folder = fixture();
            open_in_columns(&mut host, folder.path());
            host.runtime().set_viewport((1200.0, 760.0), 1.0);
            idle(&mut host);

            open_popover(&mut host);
            let surface_13 = rect_of(&host, "appearance-popover");
            assert_surface_and_texts_contained(&host, "appearance-popover", (1200.0, 760.0));
            assert_snap_buttons_separated_and_contained(&host, surface_13, "ru 13px");

            // Clicking the localized Airy snap button updates the Frame density preset.
            click_visible(&mut host, "appearance-frame-snap-1");
            assert_eq!(
                host.app().look.frame.inset,
                4.0,
                "clicking Russian Airy snap button applies Airy frame density"
            );

            // Increase text size to 24 px: popover widens cleanly for Russian labels and snap buttons.
            host.runtime().update(|app: &mut App, _| {
                shell::saved(app)
                    .change(|s| s.text_size = strata_desktop::settings::TextSize::new(24));
                shell::follow_look(app);
            });
            for _ in 0..3 {
                host.turn();
            }
            idle(&mut host);

            let surface_24 = rect_of(&host, "appearance-popover");
            assert!(
                surface_24[2] > 260.0 && surface_24[2] > surface_13[2],
                "Appearance popover must widen for Russian at 24 px: 13px={surface_13:?}, 24px={surface_24:?}"
            );
            assert_surface_and_texts_contained(&host, "appearance-popover", (1200.0, 760.0));
            assert_snap_buttons_separated_and_contained(&host, surface_24, "ru 24px");

            // Narrow viewport at 24 px and 48 px clamps width with zero horizontal bleed,
            // including when the combined Russian snap labels exceed the clamped viewport width.
            for (text_size, vp) in [(24u32, (320.0, 320.0)), (48u32, (420.0, 320.0))] {
                host.runtime().update(move |app: &mut App, _| {
                    shell::saved(app).change(|s| {
                        s.text_size = strata_desktop::settings::TextSize::new(text_size);
                    });
                    shell::follow_look(app);
                });
                host.runtime().set_viewport(vp, 1.0);
                for _ in 0..3 {
                    host.turn();
                }
                idle(&mut host);

                let surface = rect_of(&host, "appearance-popover");
                assert_surface_and_texts_contained(&host, "appearance-popover", vp);
                for slider_key in ["appearance-frame", "appearance-content"] {
                    let snap0 = element_of(&host, &format!("{slider_key}-snap-0"));
                    let snap1 = element_of(&host, &format!("{slider_key}-snap-1"));
                    let gap = snap1.rect[0] - (snap0.rect[0] + snap0.rect[2]);
                    assert!(
                        gap >= 8.0 - 0.01,
                        "ru {text_size}px at {vp:?}: {slider_key} gap {gap:.2} < 8.0"
                    );
                    assert!(
                        snap0.rect[0] >= surface[0] - 0.5
                            && snap1.rect[0] + snap1.rect[2] <= surface[0] + surface[2] + 0.5,
                        "ru {text_size}px at {vp:?}: {slider_key} snaps {:?}/{:?} must stay inside {surface:?}",
                        snap0.rect,
                        snap1.rect
                    );
                }
            }
        },
    );
}
