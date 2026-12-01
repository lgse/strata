// SPDX-License-Identifier: MIT

use std::path::{Path, PathBuf};

use rune::{Key, Mods};
use serde_json::Value;
use strata_components::contract::dnd::DropHover;
use strata_components::sidebar::{DropSite, ItemId, PinVerdict, Step};
use strata_core::model::Location;
use strata_fs::adapters::bookmarks;

use crate::{
    App,
    host::offscreen::Offscreen,
    test_support::{
        PATIENCE, fixture, folder_of, hosted, hosted_after,
        view::{all, browser_holds, idle, press, shift, text},
    },
};

const MODULE: &str = "sidebar::tests";

fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").expect("the test's home"))
}

fn keyed<'a>(tree: &'a Value, key: &str) -> Option<&'a Value> {
    all(tree, &|node| node["key"] == key).into_iter().next()
}

fn named_buttons(host: &Offscreen) -> Vec<String> {
    let tree = host.tree();
    let rows = all(&tree, &|node| {
        node["role"] == "button" && text(node, "key").starts_with("sidebar-")
    });
    rows.iter().map(|row| text(row, "name")).collect()
}

/// Waits for the sidebar's row keyed `key`.
fn shown(host: &mut Offscreen, key: &str) -> Value {
    let reached = host.run_until(PATIENCE, |host| keyed(&host.tree(), key).is_some());
    assert!(
        reached,
        "waited for {key}; the sidebar shows {:?}",
        named_buttons(host)
    );
    keyed(&host.tree(), key).expect("the row").clone()
}

/// The key of the element that has the keyboard, as the accessibility tree says.
fn focused(node: &Value) -> Option<String> {
    let states = node["states"].as_array();
    if states.is_some_and(|states| states.iter().any(|state| state == "focused")) {
        return node["key"].as_str().map(str::to_owned);
    }
    let children = node["children"].as_array().into_iter().flatten();
    children.filter_map(focused).next()
}

fn click(host: &mut Offscreen, key: &str) {
    shown(host, key);
    let elements = host.runtime().elements();
    let row = elements
        .iter()
        .find(|element| !element.exiting && element.key.as_deref() == Some(key));
    let [x, y, w, h] = row.expect("the row is mounted").visible;
    let (x, y) = (x + w / 2.0, y + h / 2.0);
    host.runtime().pointer_move(x, y);
    host.runtime().pointer_down(x, y);
    host.turn();
    host.runtime().pointer_up(x, y);
    idle(host);
}

fn wait_for_location(host: &mut Offscreen, folder: &Path) {
    let wanted = Location::local(folder);
    let reached = host.run_until(PATIENCE, |host| {
        host.app().browser().active_location() == Some(wanted.clone())
            && host.app().browser().column_entry_counts(0).is_some()
    });
    assert!(
        reached,
        "waited for the browser to open {}",
        folder.display()
    );
    idle(host);
}

fn opened(folder: &Path, host: &mut Offscreen) {
    host.app().open(Location::local(folder));
    wait_for_location(host, folder);
}

#[test]
fn places_are_buttons_named_and_described_as_gtk_names_its_rows() {
    hosted(
        MODULE,
        "places_are_buttons_named_and_described_as_gtk_names_its_rows",
        |mut host| {
            let row = shown(&mut host, "sidebar-place-home");
            let trash = shown(&mut host, "sidebar-place-trash");
            assert_eq!(text(&row, "role"), "button");
            assert_eq!(text(&row, "name"), "Home");
            let home_path = Location::local(home()).display_path();
            assert_eq!(text(&row, "description"), home_path);
            assert_eq!(text(&trash, "role"), "button");
            assert_eq!(text(&trash, "name"), "Trash");
            assert_eq!(text(&trash, "description"), "trash:///");
            let names = named_buttons(&host);
            let places = &names[..2];
            assert_eq!(places, ["Home", "Trash"], "the default order: {names:?}");
        },
    );
}

#[test]
fn a_click_opens_a_place_and_marks_its_row() {
    hosted(
        MODULE,
        "a_click_opens_a_place_and_marks_its_row",
        |mut host| {
            let folder = fixture();
            opened(folder.path(), &mut host);
            shown(&mut host, "sidebar-place-home");
            assert_eq!(host.app().sidebar.current, None, "the fixture has no row");

            click(&mut host, "sidebar-place-home");
            wait_for_location(&mut host, &home());
            assert_eq!(
                host.app().sidebar.current,
                Some(ItemId::Place("home".into()))
            );
            let (selected, _) = browser_holds(&host);
            assert!(selected.is_empty(), "a click selects nothing: {selected:?}");
        },
    );
}

#[test]
fn the_keyboard_comes_in_at_the_views_start_and_return_opens_a_place_with_its_first_item() {
    hosted(
        MODULE,
        "the_keyboard_comes_in_at_the_views_start_and_return_opens_a_place_with_its_first_item",
        |mut host| {
            for name in ["a.txt", "b.txt"] {
                std::fs::write(home().join(name), name).expect("a file at home");
            }
            let folder = fixture();
            opened(folder.path(), &mut host);
            shown(&mut host, "sidebar-place-home");

            press(&mut host, Key::Down, Mods::default());
            press(&mut host, Key::Left, Mods::default());
            assert_eq!(
                focused(&host.tree()).as_deref(),
                Some("sidebar-place-home"),
                "Left in the first column hands the keyboard to the sidebar's first row"
            );

            press(&mut host, Key::Enter, Mods::default());
            wait_for_location(&mut host, &home());
            let reached = host.run_until(PATIENCE, |host| browser_holds(host).0 == ["a.txt"]);
            assert!(
                reached,
                "Return opens Home with its first item selected: {:?}",
                browser_holds(&host)
            );
            assert_eq!(
                host.app().sidebar.current,
                Some(ItemId::Place("home".into()))
            );
        },
    );
}

fn bookmarks_file() -> PathBuf {
    bookmarks::pinned_places_path()
}

fn pin(path: &Path, name: &str) -> String {
    format!("file://{} {name}\n", path.display())
}

#[test]
fn pins_come_from_the_bookmarks_file_and_follow_the_shared_store() {
    hosted_after(
        MODULE,
        "pins_come_from_the_bookmarks_file_and_follow_the_shared_store",
        || {
            let file = bookmarks_file();
            std::fs::create_dir_all(file.parent().expect("a folder")).expect("gtk-3.0");
            let pins = format!(
                "{}{}",
                pin(&home(), "Home again"),
                pin(Path::new("/srv/work"), "Work")
            );
            std::fs::write(file, pins).expect("the bookmarks file");
        },
        |mut host| {
            let work = shown(&mut host, &super::pin_key(&Location::local("/srv/work")));
            assert_eq!(text(&work, "role"), "button");
            assert_eq!(text(&work, "name"), "Work");
            let names = named_buttons(&host);
            assert!(
                !names.iter().any(|name| name == "Home again"),
                "a pin of a built-in place is not listed twice: {names:?}"
            );

            let other = pin(Path::new("/srv/other"), "Other");
            glib::MainContext::default().spawn_local(async move {
                let written = bookmarks::update(move |_| Some(other.clone().into_bytes())).await;
                written.expect("the bookmarks file written");
            });
            let reached = host.run_until(PATIENCE, |host| {
                let names = named_buttons(host);
                names.iter().any(|name| name == "Other") && !names.iter().any(|name| name == "Work")
            });
            assert!(
                reached,
                "the store's change reaches the sidebar: {:?}",
                named_buttons(&host)
            );
        },
    );
}

/// Writes `pins` as the bookmarks file, before the window starts.
fn seed_pins(pins: &str) {
    let file = bookmarks_file();
    std::fs::create_dir_all(file.parent().expect("a folder")).expect("gtk-3.0");
    std::fs::write(file, pins).expect("the bookmarks file");
}

#[test]
fn left_comes_into_the_sidebar_on_the_open_places_row() {
    hosted_after(
        MODULE,
        "left_comes_into_the_sidebar_on_the_open_places_row",
        || {
            std::fs::create_dir_all(home().join("work/inner")).expect("a pinned folder");
            seed_pins(&pin(&home().join("work"), "Work"));
        },
        |mut host| {
            let work = Location::local(home().join("work"));
            let work_key = super::pin_key(&work);
            let work_item = ItemId::Pin(super::places::pin_id(&work));
            opened(&home().join("work"), &mut host);
            shown(&mut host, &work_key);
            let reached = host.run_until(PATIENCE, |host| {
                host.app().sidebar.current.as_ref() == Some(&work_item)
            });
            assert!(reached, "the pin of the open folder is marked");

            press(&mut host, Key::Down, Mods::default());
            press(&mut host, Key::Left, Mods::default());
            assert_eq!(focused(&host.tree()).as_deref(), Some(work_key.as_str()));
        },
    );
}

fn settings_file() -> PathBuf {
    strata_core::storage::config_directory().join("settings.toml")
}

#[test]
fn the_saved_sections_and_step_start_the_sidebar_and_a_heading_saves_its_state() {
    hosted_after(
        MODULE,
        "the_saved_sections_and_step_start_the_sidebar_and_a_heading_saves_its_state",
        || {
            let file = settings_file();
            std::fs::create_dir_all(file.parent().expect("a folder")).expect("settings folder");
            let saved = "mode = \"theme\"\ntheme = \"azure-glow\"\n\
                         sidebar_pinned_collapsed = true\nsidebar_compact = true\n";
            std::fs::write(file, saved).expect("settings");
            seed_pins(&pin(Path::new("/srv/work"), "Work"));
        },
        |mut host| {
            shown(&mut host, "sidebar-heading-pinned");
            let state = &host.app().sidebar.state;
            assert!(state.pinned_collapsed, "PINNED starts collapsed, as saved");
            assert_eq!(
                state.width.chosen(),
                Step::Rail,
                "the sidebar starts as the rail"
            );

            click(&mut host, "sidebar-heading-pinned");
            let reached = host.run_until(PATIENCE, |_| {
                std::fs::read_to_string(settings_file())
                    .is_ok_and(|saved| saved.contains("sidebar_pinned_collapsed = false"))
            });
            assert!(reached, "the heading saves PINNED as expanded");
            assert!(!host.app().sidebar.state.pinned_collapsed);
        },
    );
}

/// The box of the row keyed `key`, as drawn.
fn bounds(host: &mut Offscreen, key: &str) -> [f32; 4] {
    shown(host, key);
    let elements = host.runtime().elements();
    let row = elements
        .iter()
        .find(|element| !element.exiting && element.key.as_deref() == Some(key));
    row.expect("the row is mounted").visible
}

/// A pointer drag from the middle of `from` to `to`, in steps, as a scenario's `drag` makes.
fn drag(host: &mut Offscreen, from: (f32, f32), to: (f32, f32)) {
    host.runtime().pointer_move(from.0, from.1);
    host.runtime().pointer_down(from.0, from.1);
    host.turn();
    for step in 1..=12 {
        let k = step as f32 / 12.0;
        let (x, y) = (from.0 + (to.0 - from.0) * k, from.1 + (to.1 - from.1) * k);
        host.runtime().pointer_move(x, y);
        host.turn();
    }
    host.runtime().pointer_up(to.0, to.1);
    idle(host);
}

fn saved_order() -> Vec<String> {
    let saved = std::fs::read_to_string(settings_file()).unwrap_or_default();
    let saved: toml::Table = toml::from_str(&saved).unwrap_or_default();
    let order = saved.get("sidebar_order").and_then(toml::Value::as_array);
    let names = order.into_iter().flatten().filter_map(toml::Value::as_str);
    names.map(str::to_owned).collect()
}

#[test]
fn a_place_dropped_in_the_gap_below_a_row_lands_after_it_and_is_saved() {
    hosted(
        MODULE,
        "a_place_dropped_in_the_gap_below_a_row_lands_after_it_and_is_saved",
        |mut host| {
            shown(&mut host, "sidebar-place-network");
            let [x, y, w, h] = bounds(&mut host, "sidebar-place-home");
            let [_, trash_y, _, trash_h] = bounds(&mut host, "sidebar-place-trash");
            drag(
                &mut host,
                (x + w / 2.0, y + h / 2.0),
                (x + w / 2.0, trash_y + trash_h + 1.0),
            );
            let reached = host.run_until(PATIENCE, |_| saved_order().len() > 2);
            assert!(reached, "the new order is saved");
            assert_eq!(saved_order()[..3], ["trash", "home", "network"]);
            let shown: Vec<&str> = host
                .app()
                .sidebar
                .listed
                .places
                .iter()
                .map(|place| place.id.as_str())
                .collect();
            assert_eq!(shown[..3], ["trash", "home", "network"]);
            assert_eq!(
                host.app().browser().active_location(),
                None,
                "the drop opens nothing"
            );
        },
    );
}

#[test]
fn a_drag_dropped_back_in_place_opens_nothing() {
    hosted(
        MODULE,
        "a_drag_dropped_back_in_place_opens_nothing",
        |mut host| {
            let [x, y, w, h] = bounds(&mut host, "sidebar-place-home");
            let middle = (x + w / 2.0, y + h / 2.0);
            drag(&mut host, middle, (middle.0, middle.1 + 10.0));
            host.run_until(std::time::Duration::from_millis(300), |_| false);
            assert_eq!(host.app().browser().active_location(), None);
            assert_eq!(host.app().sidebar.current, None);
            let order = saved_order();
            assert!(
                order.is_empty(),
                "a drop in place saves no order: {order:?}"
            );
        },
    );
}

#[test]
fn a_press_held_across_a_relist_opens_nothing_on_its_release() {
    hosted(
        MODULE,
        "a_press_held_across_a_relist_opens_nothing_on_its_release",
        |mut host| {
            let [x, y, w, h] = bounds(&mut host, "sidebar-place-home");
            let (x, y) = (x + w / 2.0, y + h / 2.0);
            host.runtime().pointer_move(x, y);
            host.runtime().pointer_down(x, y);
            host.turn();
            host.runtime()
                .update(|app: &mut App, tx| super::relist(app, Some(tx)));
            host.turn();
            host.runtime().pointer_up(x, y);
            idle(&mut host);
            host.run_until(std::time::Duration::from_millis(300), |_| false);
            assert_eq!(host.app().browser().active_location(), None);
        },
    );
}

const TOGGLE: &str = "header-sidebar-toggle";

fn saved_width() -> (bool, bool) {
    let saved = std::fs::read_to_string(settings_file()).unwrap_or_default();
    let saved: toml::Table = toml::from_str(&saved).unwrap_or_default();
    let flag = |key: &str, default: bool| {
        saved
            .get(key)
            .and_then(toml::Value::as_bool)
            .unwrap_or(default)
    };
    (
        flag("sidebar_expanded", true),
        flag("sidebar_compact", false),
    )
}

fn stepped_to(host: &mut Offscreen, step: Step, saved: (bool, bool), next: &str) {
    let reached = host.run_until(PATIENCE, |_| saved_width() == saved);
    assert!(
        reached,
        "{step:?} saved as {saved:?}, not {:?}",
        saved_width()
    );
    assert_eq!(host.app().sidebar.state.width.shown(), step);
    let toggle = shown(host, TOGGLE);
    assert_eq!(text(&toggle, "name"), "Toggle sidebar (Ctrl+B)");
    assert_eq!(text(&toggle, "description"), next, "at {step:?}");
    let states = toggle["states"].as_array().cloned().unwrap_or_default();
    let on = if step == Step::Hidden {
        "unchecked"
    } else {
        "checked"
    };
    assert!(states.iter().any(|state| state == on), "{states:?}");
    let rows = keyed(&host.tree(), "sidebar-place-home").is_some();
    assert_eq!(rows, step != Step::Hidden, "the places at {step:?}");
}

#[test]
fn the_toggle_and_its_key_step_the_width_and_save_each_step() {
    hosted(
        MODULE,
        "the_toggle_and_its_key_step_the_width_and_save_each_step",
        |mut host| {
            shown(&mut host, "sidebar-place-home");
            stepped_to(
                &mut host,
                Step::Full,
                (true, false),
                "Compact sidebar (Ctrl+B)",
            );

            click(&mut host, TOGGLE);
            stepped_to(&mut host, Step::Rail, (true, true), "Hide sidebar (Ctrl+B)");

            let ctrl = Mods {
                ctrl: true,
                ..Mods::default()
            };
            press(&mut host, Key::Command('b'), ctrl);
            stepped_to(
                &mut host,
                Step::Hidden,
                (false, true),
                "Show sidebar (Ctrl+B)",
            );

            click(&mut host, TOGGLE);
            stepped_to(
                &mut host,
                Step::Full,
                (true, false),
                "Compact sidebar (Ctrl+B)",
            );
        },
    );
}

#[test]
fn a_sidebar_hidden_from_the_rail_starts_hidden_and_shows_full() {
    hosted_after(
        MODULE,
        "a_sidebar_hidden_from_the_rail_starts_hidden_and_shows_full",
        || {
            let file = settings_file();
            std::fs::create_dir_all(file.parent().expect("a folder")).expect("settings folder");
            let saved = "mode = \"theme\"\ntheme = \"azure-glow\"\n\
                         sidebar_expanded = false\nsidebar_compact = true\n";
            std::fs::write(file, saved).expect("settings");
        },
        |mut host| {
            stepped_to(
                &mut host,
                Step::Hidden,
                (false, true),
                "Show sidebar (Ctrl+B)",
            );
            click(&mut host, TOGGLE);
            stepped_to(
                &mut host,
                Step::Full,
                (true, false),
                "Compact sidebar (Ctrl+B)",
            );
        },
    );
}

/// Left at the start of a listed folder: the keyboard comes into the sidebar on Home's row.
fn into_the_sidebar(host: &mut Offscreen) {
    press(host, Key::Down, Mods::default());
    press(host, Key::Left, Mods::default());
    assert_eq!(focused(&host.tree()).as_deref(), Some("sidebar-place-home"));
}

fn focus_reaches(host: &mut Offscreen, key: &str, pressed: &Key) {
    host.run_until(PATIENCE, |host| {
        focused(&host.tree()).as_deref() == Some(key)
    });
    let at = focused(&host.tree());
    assert_eq!(at.as_deref(), Some(key), "after {pressed:?}");
}

fn letter(letter: &str) -> Key {
    Key::Text(letter.to_owned())
}

#[test]
fn the_arrows_and_their_other_keys_move_between_the_rows_and_back_to_the_files() {
    hosted(
        MODULE,
        "the_arrows_and_their_other_keys_move_between_the_rows_and_back_to_the_files",
        |mut host| {
            std::fs::write(home().join("a.txt"), "a").expect("a file at home");
            let folder = fixture();
            opened(folder.path(), &mut host);
            shown(&mut host, "sidebar-place-trash");
            let view = crate::shell::view_focus(host.app()).expect("the view's key");
            for [down, up, right] in [
                [Key::Down, Key::Up, Key::Right],
                [letter("j"), letter("k"), letter("l")],
            ] {
                into_the_sidebar(&mut host);
                press(&mut host, down.clone(), Mods::default());
                focus_reaches(&mut host, "sidebar-place-trash", &down);
                press(&mut host, up.clone(), Mods::default());
                focus_reaches(&mut host, "sidebar-place-home", &up);
                press(&mut host, right.clone(), Mods::default());
                focus_reaches(&mut host, view, &right);
            }
        },
    );
}

fn up_from_the_top_reaches_the_toggle(mut host: Offscreen, key: Key) {
    let folder = fixture();
    opened(folder.path(), &mut host);
    shown(&mut host, "sidebar-place-home");
    into_the_sidebar(&mut host);
    press(&mut host, key.clone(), Mods::default());
    focus_reaches(&mut host, TOGGLE, &key);
}

#[test]
fn up_from_the_first_row_reaches_the_headers_toggle() {
    hosted(
        MODULE,
        "up_from_the_first_row_reaches_the_headers_toggle",
        |host| up_from_the_top_reaches_the_toggle(host, Key::Up),
    );
}

#[test]
fn k_from_the_first_row_reaches_the_headers_toggle() {
    hosted(
        MODULE,
        "k_from_the_first_row_reaches_the_headers_toggle",
        |host| up_from_the_top_reaches_the_toggle(host, letter("k")),
    );
}

#[test]
fn shift_and_super_with_up_and_down_move_between_the_rows() {
    hosted(
        MODULE,
        "shift_and_super_with_up_and_down_move_between_the_rows",
        |mut host| {
            let folder = fixture();
            opened(folder.path(), &mut host);
            shown(&mut host, "sidebar-place-trash");
            let logo = Mods {
                logo: true,
                ..Mods::default()
            };
            into_the_sidebar(&mut host);
            for mods in [shift(), logo] {
                press(&mut host, Key::Down, mods);
                focus_reaches(&mut host, "sidebar-place-trash", &Key::Down);
                press(&mut host, Key::Up, mods);
                focus_reaches(&mut host, "sidebar-place-home", &Key::Up);
            }
            press(&mut host, Key::Up, shift());
            host.turn();
            idle(&mut host);
            let at = focused(&host.tree());
            assert_eq!(
                at.as_deref(),
                Some("sidebar-place-home"),
                "Shift+Up at the top"
            );
            press(&mut host, Key::Up, logo);
            focus_reaches(&mut host, TOGGLE, &Key::Up);
        },
    );
}

/// Presses `key` until `wanted` has the keyboard, at most `times` times: true when it did.
fn press_until(host: &mut Offscreen, key: Key, wanted: &str, times: usize) -> bool {
    for _ in 0..times {
        if focused(&host.tree()).as_deref() == Some(wanted) {
            return true;
        }
        press(host, key.clone(), Mods::default());
        host.run_until(PATIENCE, |host| focused(&host.tree()).is_some());
        idle(host);
    }
    focused(&host.tree()).as_deref() == Some(wanted)
}

/// Waits a few frames and checks that `key` still has the keyboard after `pressed`.
fn focus_stays(host: &mut Offscreen, key: &str, pressed: &Key) {
    for _ in 0..3 {
        host.turn();
        idle(host);
    }
    assert_eq!(
        focused(&host.tree()).as_deref(),
        Some(key),
        "after {pressed:?}"
    );
}

#[test]
fn the_arrows_move_along_the_header_and_down_returns_to_the_sidebar() {
    hosted(
        MODULE,
        "the_arrows_move_along_the_header_and_down_returns_to_the_sidebar",
        |mut host| {
            // Plain files keep `into_the_sidebar`'s Down press from opening a child column
            // in the background while the test walks the location bar's crumbs.
            let folder = folder_of(&["a.txt", "b.txt"]);
            opened(folder.path(), &mut host);
            shown(&mut host, "sidebar-place-home");
            into_the_sidebar(&mut host);
            press(&mut host, Key::Up, Mods::default());
            focus_reaches(&mut host, TOGGLE, &Key::Up);

            press(&mut host, Key::Left, Mods::default());
            focus_stays(&mut host, TOGGLE, &Key::Left);
            press(&mut host, Key::Up, Mods::default());
            focus_stays(&mut host, TOGGLE, &Key::Up);
            press(&mut host, Key::Right, Mods::default());
            focus_reaches(&mut host, "location-crumb-0", &Key::Right);
            press(&mut host, Key::Left, Mods::default());
            focus_reaches(&mut host, TOGGLE, &Key::Left);

            let last = crate::shell::header_last(host.app());
            assert!(
                press_until(&mut host, Key::Right, &last, 16),
                "Right walks the header to {last}, not {:?}",
                focused(&host.tree())
            );
            press(&mut host, Key::Right, Mods::default());
            focus_stays(&mut host, &last, &Key::Right);

            press(&mut host, Key::Down, Mods::default());
            focus_reaches(&mut host, "sidebar-place-home", &Key::Down);
        },
    );
}

#[test]
fn down_from_the_header_reaches_the_files_while_the_sidebar_is_hidden() {
    hosted(
        MODULE,
        "down_from_the_header_reaches_the_files_while_the_sidebar_is_hidden",
        |mut host| {
            let folder = fixture();
            opened(folder.path(), &mut host);
            shown(&mut host, "sidebar-place-home");
            let ctrl = Mods {
                ctrl: true,
                ..Mods::default()
            };
            press(&mut host, Key::Command('b'), ctrl);
            press(&mut host, Key::Command('b'), ctrl);
            let hidden = host.run_until(PATIENCE, |host| {
                host.app().sidebar.state.width.shown() == Step::Hidden
            });
            assert!(hidden, "two steps hide the sidebar");
            let view = crate::shell::view_focus(host.app()).expect("the view's key");
            assert!(
                press_until(&mut host, Key::Tab, TOGGLE, 4),
                "Tab reaches the toggle, not {:?}",
                focused(&host.tree())
            );
            press(&mut host, Key::Down, Mods::default());
            focus_reaches(&mut host, view, &Key::Down);
        },
    );
}

#[test]
fn down_from_the_header_returns_to_the_remembered_row_once() {
    hosted_after(
        MODULE,
        "down_from_the_header_returns_to_the_remembered_row_once",
        || {
            std::fs::create_dir_all(home().join("work")).expect("a pinned folder");
            seed_pins(&pin(&home().join("work"), "Work"));
            let file = settings_file();
            std::fs::create_dir_all(file.parent().expect("a folder")).expect("settings folder");
            let saved =
                "mode = \"theme\"\ntheme = \"azure-glow\"\nsidebar_pinned_collapsed = true\n";
            std::fs::write(file, saved).expect("settings");
        },
        |mut host| {
            let work = Location::local(home().join("work"));
            let work_key = super::pin_key(&work);
            let work_item = ItemId::Pin(super::places::pin_id(&work));
            opened(&home().join("work"), &mut host);
            let marked = host.run_until(PATIENCE, |host| {
                host.app().sidebar.current.as_ref() == Some(&work_item)
            });
            assert!(marked, "the open folder's pin is marked");
            shown(&mut host, &work_key);
            assert!(host.app().sidebar.state.pinned_collapsed);
            let entry_key = work_key.clone();
            host.runtime().update(move |app, _| {
                app.sidebar.header_entry = Some(entry_key);
            });
            for (back, why) in [
                (
                    work_key.as_str(),
                    "the remembered pin, shown in the collapsed section",
                ),
                (
                    "sidebar-place-home",
                    "the first element, the row being taken",
                ),
            ] {
                assert!(
                    press_until(&mut host, Key::Tab, TOGGLE, 8),
                    "Tab reaches the toggle, not {:?}",
                    focused(&host.tree())
                );
                press(&mut host, Key::Down, Mods::default());
                let at = host.run_until(PATIENCE, |host| {
                    focused(&host.tree()).as_deref() == Some(back)
                });
                assert!(at, "Down goes to {why}, not {:?}", focused(&host.tree()));
            }
        },
    );
}

#[test]
fn each_rows_menu_lists_gtks_rows_in_its_order() {
    use super::{
        menu::{self, CONNECT, CUSTOMIZE, EMPTY_TRASH, OPEN_IN_TAB, PROPERTIES, UNPIN},
        places::{Navigation, Row},
        trash::Contents,
    };
    let row = |item: ItemId, location: Location| Row {
        item,
        location,
        navigation: Navigation::Direct,
    };
    let place = |id: &str| ItemId::Place(id.into());
    let folder = Location::local("/srv/work");
    for (row, browser_expected, chooser_expected) in [
        (
            row(place("home"), folder.clone()),
            vec![vec![OPEN_IN_TAB], vec![UNPIN, CUSTOMIZE, PROPERTIES]],
            vec![vec![UNPIN, CUSTOMIZE, PROPERTIES]],
        ),
        (
            row(ItemId::Pin("0".into()), folder),
            vec![vec![OPEN_IN_TAB], vec![UNPIN, CUSTOMIZE, PROPERTIES]],
            vec![vec![UNPIN, CUSTOMIZE, PROPERTIES]],
        ),
        (
            row(place("network"), Location::uri("network:///")),
            vec![vec![OPEN_IN_TAB], vec![CONNECT, UNPIN, PROPERTIES]],
            vec![vec![CONNECT, UNPIN, PROPERTIES]],
        ),
        (
            row(place("recent"), Location::uri("recent:///")),
            vec![vec![OPEN_IN_TAB], vec![UNPIN, PROPERTIES]],
            vec![vec![UNPIN, PROPERTIES]],
        ),
        (
            row(place("trash"), Location::uri("trash:///")),
            vec![vec![OPEN_IN_TAB], vec![UNPIN, PROPERTIES]],
            vec![vec![UNPIN, PROPERTIES]],
        ),
    ] {
        assert_eq!(
            menu::rows(&row, Contents::Unknown, false),
            browser_expected,
            "browser mode: {:?}",
            row.item
        );
        assert_eq!(
            menu::rows(&row, Contents::Unknown, true),
            chooser_expected,
            "chooser mode: {:?}",
            row.item
        );
        for chooser in [false, true] {
            let built = menu::model(&row, Contents::NonEmpty, chooser);
            for item in built.sections.iter().flat_map(|s| &s.items) {
                assert!(
                    item.icon.is_some(),
                    "sidebar row {:?} missing icon (chooser={chooser})",
                    item.label
                );
            }
        }
    }
    let trash = row(place("trash"), Location::uri("trash:///"));
    assert_eq!(
        menu::rows(&trash, Contents::NonEmpty, false),
        vec![
            vec![OPEN_IN_TAB],
            vec![UNPIN, PROPERTIES],
            vec![EMPTY_TRASH]
        ]
    );
    assert_eq!(
        menu::rows(&trash, Contents::NonEmpty, true),
        vec![vec![UNPIN, PROPERTIES], vec![EMPTY_TRASH]]
    );
    let empty = menu::model(&trash, Contents::NonEmpty, false)
        .sections
        .into_iter()
        .flat_map(|s| s.items)
        .find(|i| &*i.action == "empty-trash")
        .expect("Empty Trash row");
    assert_eq!(
        empty.icon,
        Some(strata_components::context_menu::MenuIcon::Named(
            strata_kit::icons::IconName::Trash
        ))
    );
    assert!(empty.danger);
}

/// The open sidebar menu's rows, as assistive technology hears them: their names and keys.
fn menu_rows(host: &Offscreen) -> Vec<(String, String)> {
    let tree = host.tree();
    let rows = all(&tree, &|node| {
        text(node, "role").starts_with("menu-item") && text(node, "key").starts_with("sidebar-menu")
    });
    rows.iter()
        .map(|row| (text(row, "name"), text(row, "key")))
        .collect()
}

/// Waits for the sidebar's menu to list `names`, and gives the key of its row `choose`.
fn menu_lists(host: &mut Offscreen, names: &[&str], choose: &str) -> String {
    let reached = host.run_until(PATIENCE, |host| {
        let shown: Vec<String> = menu_rows(host).into_iter().map(|(name, _)| name).collect();
        shown == names
    });
    assert!(
        reached,
        "the menu lists {names:?}, not {:?}",
        menu_rows(host)
    );
    let row = menu_rows(host).into_iter().find(|(name, _)| name == choose);
    row.expect("the row to choose").1
}

#[test]
fn unpin_in_a_places_menu_hides_the_place_and_saves_it() {
    hosted(
        MODULE,
        "unpin_in_a_places_menu_hides_the_place_and_saves_it",
        |mut host| {
            right_click(&mut host, "sidebar-place-home");
            let unpin = menu_lists(
                &mut host,
                &["Open in New Tab", "Unpin", "Customize…", "Properties"],
                "Unpin",
            );
            click(&mut host, &unpin);
            let saved = host.run_until(PATIENCE, |host| {
                let file = std::fs::read_to_string(settings_file()).unwrap_or_default();
                file.contains("sidebar_show_home = false")
                    && keyed(&host.tree(), "sidebar-place-home").is_none()
            });
            assert!(
                saved,
                "Unpin hides Home and saves it: {:?}",
                named_buttons(&host)
            );
        },
    );
}

#[test]
fn the_menu_key_on_a_pin_opens_its_menu_and_unpin_takes_it_out_of_the_bookmarks() {
    hosted_after(
        MODULE,
        "the_menu_key_on_a_pin_opens_its_menu_and_unpin_takes_it_out_of_the_bookmarks",
        || {
            std::fs::create_dir_all(home().join("work")).expect("a pinned folder");
            std::fs::create_dir_all(home().join("notes")).expect("another pinned folder");
            seed_pins(&format!(
                "{}{}",
                pin(&home().join("work"), "Work"),
                pin(&home().join("notes"), "Notes")
            ));
        },
        |mut host| {
            let work_key = super::pin_key(&Location::local(home().join("work")));
            opened(&home().join("work"), &mut host);
            shown(&mut host, &work_key);
            press(&mut host, Key::Down, Mods::default());
            press(&mut host, Key::Left, Mods::default());
            focus_reaches(&mut host, &work_key, &Key::Left);
            press(&mut host, Key::ContextMenu, Mods::default());
            let unpin = menu_lists(
                &mut host,
                &["Open in New Tab", "Unpin", "Customize…", "Properties"],
                "Unpin",
            );
            click(&mut host, &unpin);
            let unpinned = host.run_until(PATIENCE, |_| {
                let file = std::fs::read_to_string(bookmarks_file()).unwrap_or_default();
                !file.contains("/work ") && file.contains("/notes ")
            });
            assert!(
                unpinned,
                "Unpin takes Work out of the bookmarks and keeps Notes"
            );
        },
    );
}

/// Opens the menu of the sidebar row keyed `key` by a right-click on it.
fn right_click(host: &mut Offscreen, key: &str) {
    let [x, y, w, h] = bounds(host, key);
    let (x, y) = (x + w / 2.0, y + h / 2.0);
    host.runtime().pointer_move(x, y);
    host.runtime().secondary_down(x, y);
    host.turn();
    host.runtime().secondary_up(x, y);
    idle(host);
}

#[test]
fn unpin_takes_the_pin_its_menu_opened_on_after_a_relist() {
    hosted_after(
        MODULE,
        "unpin_takes_the_pin_its_menu_opened_on_after_a_relist",
        || {
            for name in ["work", "notes", "new"] {
                std::fs::create_dir_all(home().join(name)).expect("a pinned folder");
            }
            seed_pins(&format!(
                "{}{}",
                pin(&home().join("work"), "Work"),
                pin(&home().join("notes"), "Notes")
            ));
        },
        |mut host| {
            let notes_key = super::pin_key(&Location::local(home().join("notes")));
            shown(&mut host, &notes_key);
            right_click(&mut host, &notes_key);
            let unpin = menu_lists(
                &mut host,
                &["Open in New Tab", "Unpin", "Customize…", "Properties"],
                "Unpin",
            );
            let renumbered = format!(
                "{}{}{}",
                pin(&home().join("new"), "New"),
                pin(&home().join("work"), "Work"),
                pin(&home().join("notes"), "Notes")
            );
            glib::MainContext::default().spawn_local(async move {
                let written =
                    bookmarks::update(move |_| Some(renumbered.clone().into_bytes())).await;
                written.expect("the bookmarks file written");
            });
            let relisted =
                host.run_until(PATIENCE, |host| host.app().sidebar.listed.pins.len() == 3);
            assert!(relisted, "the sidebar lists the three pins under its menu");
            click(&mut host, &unpin);
            let unpinned = host.run_until(PATIENCE, |_| {
                let file = std::fs::read_to_string(bookmarks_file()).unwrap_or_default();
                !file.contains("/notes ") && file.contains("/work ") && file.contains("/new ")
            });
            let file = std::fs::read_to_string(bookmarks_file()).unwrap_or_default();
            assert!(unpinned, "Unpin takes Notes out, and only Notes: {file}");
        },
    );
}

#[test]
fn unpinning_the_open_place_leaves_no_row_marked() {
    hosted(
        MODULE,
        "unpinning_the_open_place_leaves_no_row_marked",
        |mut host| {
            opened(&home(), &mut host);
            let home_item = ItemId::Place("home".into());
            let marked = host.run_until(PATIENCE, |host| {
                host.app().sidebar.current == Some(home_item.clone())
            });
            assert!(marked, "Home's row is marked first");
            right_click(&mut host, "sidebar-place-home");
            let unpin = menu_lists(
                &mut host,
                &["Open in New Tab", "Unpin", "Customize…", "Properties"],
                "Unpin",
            );
            click(&mut host, &unpin);
            let cleared = host.run_until(PATIENCE, |host| host.app().sidebar.current.is_none());
            assert!(
                cleared,
                "no row is marked: {:?}",
                host.app().sidebar.current
            );
        },
    );
}

#[test]
fn the_trash_menu_offers_empty_trash_once_the_trash_holds_something() {
    hosted_after(
        MODULE,
        "the_trash_menu_offers_empty_trash_once_the_trash_holds_something",
        || {
            let trash = home().join("seeded-trash");
            std::fs::create_dir_all(&trash).expect("the Trash");
            crate::trash::empty::use_test_root(&trash);
        },
        |mut host| {
            right_click(&mut host, "sidebar-place-trash");
            menu_lists(
                &mut host,
                &["Open in New Tab", "Unpin", "Properties"],
                "Unpin",
            );
            std::fs::write(home().join("seeded-trash/old.txt"), "old").expect("an item");
            let empty = menu_lists(
                &mut host,
                &["Open in New Tab", "Unpin", "Properties", "Empty Trash…"],
                "Empty Trash…",
            );
            click(&mut host, &empty);
            let asks = host.run_until(PATIENCE, |host| {
                let tree = host.tree();
                !all(&tree, &|node| {
                    node["role"] == "dialog" && node["name"] == "Empty Trash?"
                })
                .is_empty()
            });
            assert!(asks, "Empty Trash… asks to empty the Trash");
        },
    );
}

#[test]
fn the_headings_speak_the_users_language_and_the_list_has_no_name() {
    hosted_after(
        MODULE,
        "the_headings_speak_the_users_language_and_the_list_has_no_name",
        || {
            let file = settings_file();
            std::fs::create_dir_all(file.parent().expect("a folder")).expect("settings folder");
            let saved = "mode = \"theme\"\ntheme = \"azure-glow\"\nlanguage = \"fr\"\n";
            std::fs::write(file, saved).expect("settings");
            seed_pins(&pin(Path::new("/srv/work"), "Work"));
        },
        |mut host| {
            let heading = shown(&mut host, "sidebar-heading-pinned");
            let french = rust_i18n::t!("PINNED", locale = "fr");
            assert_ne!(french, "PINNED", "the catalogs translate the heading");
            assert_eq!(text(&heading, "name"), french);
            let one = rust_i18n::t!("counts.items.one", locale = "fr", count = 1);
            assert_eq!(text(&heading, "description"), one);
            let list = keyed(&host.tree(), "sidebar-list")
                .expect("the list")
                .clone();
            assert_eq!(text(&list, "name"), "", "the list is unnamed");
        },
    );
}

#[test]
fn hiding_the_sidebar_with_the_keyboard_in_it_gives_the_keyboard_to_the_view() {
    hosted(
        MODULE,
        "hiding_the_sidebar_with_the_keyboard_in_it_gives_the_keyboard_to_the_view",
        |mut host| {
            let folder = fixture();
            opened(folder.path(), &mut host);
            shown(&mut host, "sidebar-place-home");
            press(&mut host, Key::Left, Mods::default());
            assert_eq!(focused(&host.tree()).as_deref(), Some("sidebar-place-home"));

            let ctrl = Mods {
                ctrl: true,
                cmd: true,
                ..Mods::default()
            };
            for _ in [Step::Rail, Step::Hidden] {
                press(&mut host, Key::Text("b".to_owned()), ctrl);
            }
            idle(&mut host);

            assert_eq!(host.app().sidebar.state.width.shown(), Step::Hidden);
            let holder = focused(&host.tree());
            assert!(
                holder
                    .as_deref()
                    .is_some_and(|key| key.starts_with(crate::columns::VIEW)),
                "the view has the keyboard: {holder:?}"
            );
        },
    );
}

#[test]
fn dismissing_a_right_clicked_sidebar_menu_or_its_dialog_returns_focus_to_the_row() {
    hosted(
        MODULE,
        "dismissing_a_right_clicked_sidebar_menu_or_its_dialog_returns_focus_to_the_row",
        |mut host| {
            let folder = fixture();
            opened(folder.path(), &mut host);
            shown(&mut host, "sidebar-place-network");

            right_click(&mut host, "sidebar-place-network");
            let connect = menu_lists(
                &mut host,
                &[
                    "Open in New Tab",
                    "Connect to server…",
                    "Unpin",
                    "Properties",
                ],
                "Connect to server…",
            );
            press(&mut host, Key::Escape, Mods::default());
            idle(&mut host);
            assert_eq!(
                focused(&host.tree()).as_deref(),
                Some("sidebar-place-network")
            );

            // Return focus to the files first, then right-click Network and cancel Connect to server.
            press(&mut host, Key::Right, Mods::default());
            assert!(
                focused(&host.tree())
                    .as_deref()
                    .is_some_and(|key| key.starts_with(crate::columns::VIEW))
            );
            right_click(&mut host, "sidebar-place-network");
            menu_lists(
                &mut host,
                &[
                    "Open in New Tab",
                    "Connect to server…",
                    "Unpin",
                    "Properties",
                ],
                "Connect to server…",
            );
            click(&mut host, &connect);
            idle(&mut host);
            press(&mut host, Key::Escape, Mods::default());
            idle(&mut host);
            assert_eq!(
                focused(&host.tree()).as_deref(),
                Some("sidebar-place-network")
            );
        },
    );
}

#[test]
fn unpin_gives_the_keyboard_to_the_sidebars_first_row() {
    hosted(
        MODULE,
        "unpin_gives_the_keyboard_to_the_sidebars_first_row",
        |mut host| {
            let folder = fixture();
            opened(folder.path(), &mut host);
            for (row, menu) in [
                (
                    "sidebar-place-trash",
                    &["Open in New Tab", "Unpin", "Properties"][..],
                ),
                (
                    "sidebar-place-network",
                    &[
                        "Open in New Tab",
                        "Connect to server…",
                        "Unpin",
                        "Properties",
                    ][..],
                ),
            ] {
                shown(&mut host, row);
                right_click(&mut host, row);
                let unpin = menu_lists(&mut host, menu, "Unpin");
                click(&mut host, &unpin);
                idle(&mut host);
                assert_eq!(
                    focused(&host.tree()).as_deref(),
                    Some("sidebar-place-home"),
                    "after {row}'s Unpin"
                );
            }
        },
    );
}

#[test]
fn sidebar_focus_toggles_between_sidebar_and_previous_control_and_reveals_hidden_sidebar() {
    hosted(
        MODULE,
        "sidebar_focus_toggles_between_sidebar_and_previous_control_and_reveals_hidden_sidebar",
        |mut host| {
            let folder = fixture();
            opened(folder.path(), &mut host);
            shown(&mut host, "sidebar-place-home");

            let ctrl_shift = Mods {
                ctrl: true,
                shift: true,
                ..Mods::default()
            };
            let focus_sidebar = |host: &mut Offscreen| {
                press(host, Key::Text("B".to_owned()), ctrl_shift);
            };

            // From the file list, Ctrl+Shift+B focuses the sidebar and toggles back.
            host.runtime()
                .update(|_, tx| tx.focus(crate::columns::VIEW, true));
            idle(&mut host);
            focus_sidebar(&mut host);
            assert_eq!(focused(&host.tree()).as_deref(), Some("sidebar-place-home"));
            focus_sidebar(&mut host);
            assert_eq!(focused(&host.tree()).as_deref(), Some(crate::columns::VIEW));

            // From a header button, Ctrl+Shift+B remembers and restores that button.
            host.runtime()
                .update(|_, tx| tx.focus("header-search", true));
            idle(&mut host);
            focus_sidebar(&mut host);
            assert_eq!(focused(&host.tree()).as_deref(), Some("sidebar-place-home"));
            focus_sidebar(&mut host);
            assert_eq!(focused(&host.tree()).as_deref(), Some("header-search"));

            // In default mode, Ctrl+Shift+B reveals a hidden sidebar and focuses it.
            let ctrl = Mods {
                ctrl: true,
                ..Mods::default()
            };
            for _ in [Step::Rail, Step::Hidden] {
                press(&mut host, Key::Text("b".to_owned()), ctrl);
            }
            assert_eq!(host.app().sidebar.state.width.shown(), Step::Hidden);
            host.runtime()
                .update(|_, tx| tx.focus(crate::columns::VIEW, true));
            idle(&mut host);

            focus_sidebar(&mut host);
            assert_eq!(host.app().sidebar.state.width.shown(), Step::Full);
            assert!(
                host.run_until(PATIENCE, |h| {
                    focused(&h.tree()).as_deref() == Some("sidebar-place-home")
                }),
                "revealed sidebar takes keyboard focus"
            );

            // In 10xer mode, Ctrl+Shift+B toggles focus when shown, but leaves a hidden sidebar hidden.
            host.runtime().update(|app: &mut App, _| {
                crate::shell::saved(app).change(|saved| saved.tenxer_mode = true);
                crate::shell::live_keys(app).follow(crate::shell::preferences(app));
            });
            idle(&mut host);
            focus_sidebar(&mut host);
            assert_eq!(focused(&host.tree()).as_deref(), Some(crate::columns::VIEW));
            focus_sidebar(&mut host);
            assert_eq!(focused(&host.tree()).as_deref(), Some("sidebar-place-home"));
            focus_sidebar(&mut host);
            assert_eq!(focused(&host.tree()).as_deref(), Some(crate::columns::VIEW));

            host.runtime().update(|app: &mut App, _| {
                app.sidebar.state.width.choose(Step::Hidden);
            });
            idle(&mut host);
            focus_sidebar(&mut host);
            assert_eq!(
                host.app().sidebar.state.width.shown(),
                Step::Hidden,
                "10xer mode keeps a hidden sidebar hidden on Ctrl+Shift+B"
            );
            assert_eq!(focused(&host.tree()).as_deref(), Some(crate::columns::VIEW));
        },
    );
}

#[test]
fn keep_arrows_in_file_list_blocks_left_to_sidebar_in_columns_list_and_icons() {
    hosted(
        MODULE,
        "keep_arrows_in_file_list_blocks_left_to_sidebar_in_columns_list_and_icons",
        |mut host| {
            let folder = fixture();
            opened(folder.path(), &mut host);
            shown(&mut host, "sidebar-place-home");

            let ctrl = Mods {
                ctrl: true,
                ..Mods::default()
            };
            let modes = [
                ("1", crate::columns::VIEW),
                ("2", crate::icons::VIEW),
                ("3", crate::list::VIEW),
            ];

            // Enable Keep arrows in file list via Ctrl+\.
            press(&mut host, Key::Text("\\".to_owned()), ctrl);
            assert!(crate::shell::preferences(host.app()).arrow_navigation_scoped);

            for (digit, view_key) in modes {
                press(&mut host, Key::Text(digit.to_owned()), ctrl);
                assert!(host.run_until(PATIENCE, |h| {
                    crate::shell::view_focus(h.app()) == Some(view_key)
                }));
                host.runtime().update(move |_, tx| tx.focus(view_key, true));
                idle(&mut host);
                press(&mut host, Key::Home, Mods::default());
                press(&mut host, Key::Left, Mods::default());
                assert_eq!(
                    focused(&host.tree()).as_deref(),
                    Some(view_key),
                    "Left stays in {view_key} while arrow_navigation_scoped is true"
                );
            }

            // Toggle off via Ctrl+\ and verify Left enters the sidebar again.
            press(&mut host, Key::Text("\\".to_owned()), ctrl);
            assert!(!crate::shell::preferences(host.app()).arrow_navigation_scoped);
            press(&mut host, Key::Left, Mods::default());
            assert_eq!(
                focused(&host.tree()).as_deref(),
                Some("sidebar-place-home"),
                "Left reaches the sidebar once arrow_navigation_scoped is disabled"
            );
        },
    );
}

#[test]
fn hiding_sidebar_from_sibling_window_closes_open_sidebar_menu() {
    hosted(
        MODULE,
        "hiding_sidebar_from_sibling_window_closes_open_sidebar_menu",
        |mut host| {
            let folder = fixture();
            opened(folder.path(), &mut host);
            shown(&mut host, "sidebar-place-home");

            right_click(&mut host, "sidebar-place-home");
            menu_lists(
                &mut host,
                &["Open in New Tab", "Unpin", "Customize…", "Properties"],
                "Properties",
            );
            assert!(host.app().sidebar.menu.is_open());

            let mut sibling = crate::shell::share_settings(host.app());
            sibling.change(|saved| saved.sidebar_expanded = false);
            let synced = host.run_until(PATIENCE, |h| {
                h.app().sidebar.state.width.shown() == Step::Hidden
            });
            assert!(synced, "sibling window hiding sidebar syncs to this window");
            assert!(
                !host.app().sidebar.menu.is_open(),
                "open sidebar context menu must close when a sibling window hides the sidebar"
            );
        },
    );
}

#[test]
fn reordering_pins_shows_error_dialog_and_preserves_order_when_bookmarks_cannot_be_saved() {
    use std::os::unix::fs::PermissionsExt;

    struct RestorePermissions(PathBuf);
    impl Drop for RestorePermissions {
        fn drop(&mut self) {
            let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o755));
        }
    }

    hosted_after(
        MODULE,
        "reordering_pins_shows_error_dialog_and_preserves_order_when_bookmarks_cannot_be_saved",
        || {
            std::fs::create_dir_all(home().join("work")).expect("work folder");
            std::fs::create_dir_all(home().join("notes")).expect("notes folder");
            seed_pins(&format!(
                "{}{}",
                pin(&home().join("work"), "Work"),
                pin(&home().join("notes"), "Notes")
            ));
        },
        |mut host| {
            let work_key = super::pin_key(&Location::local(home().join("work")));
            let notes_key = super::pin_key(&Location::local(home().join("notes")));
            let [x, y, w, h] = bounds(&mut host, &work_key);
            let [_, notes_y, _, notes_h] = bounds(&mut host, &notes_key);

            let file = bookmarks_file();
            let original = std::fs::read_to_string(&file).expect("seeded bookmarks");
            let dir = file.parent().expect("gtk-3.0").to_path_buf();
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555))
                .expect("read-only gtk-3.0");
            let _restore = RestorePermissions(dir);

            drag(
                &mut host,
                (x + w / 2.0, y + h / 2.0),
                (x + w / 2.0, notes_y + notes_h + 1.0),
            );

            let dialog_shown = host.run_until(PATIENCE, |host| {
                let tree = host.tree();
                !all(&tree, &|node| {
                    text(node, "role") == "dialog"
                        && text(node, "name") == "Unable to update pinned folders"
                })
                .is_empty()
            });
            assert!(
                dialog_shown,
                "pin drag-reorder must show Unable to update pinned folders error dialog on save failure"
            );
            let shown_pins: Vec<&str> = host
                .app()
                .sidebar
                .pins
                .iter()
                .map(|(_, name)| name.as_str())
                .collect();
            assert_eq!(
                shown_pins,
                ["Work", "Notes"],
                "displayed pin order must stay unchanged when reorder fails to save"
            );
            assert_eq!(
                std::fs::read_to_string(&file).expect("bookmarks still readable"),
                original
            );
        },
    );
}

fn entry_centre(host: &mut Offscreen, name: &str) -> (f32, f32) {
    let elements = host.runtime().elements();
    let [x, y, w, h] = elements
        .iter()
        .find(|el| !el.exiting && el.text.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("missing file entry `{name}`"))
        .visible;
    (x + w.min(24.0) / 2.0, y + h / 2.0)
}

fn drag_to(host: &mut Offscreen, from: (f32, f32), to: (f32, f32), release: bool) {
    host.runtime().pointer_move(from.0, from.1);
    host.turn();
    host.runtime().pointer_down(from.0, from.1);
    host.turn();
    for step in 1..=10 {
        let k = step as f32 / 10.0;
        let x = from.0 + (to.0 - from.0) * k;
        let y = from.1 + (to.1 - from.1) * k;
        host.runtime().pointer_move(x, y);
        host.turn();
    }
    if release {
        host.runtime().pointer_up(to.0, to.1);
        host.turn();
    }
    idle(host);
}

fn has_mounted(host: &mut Offscreen, key: &str) -> bool {
    host.runtime()
        .elements()
        .iter()
        .any(|el| !el.exiting && el.key.as_deref() == Some(key))
}

#[test]
fn zero_pins_folder_drag_into_blank_sidebar_space_highlights_and_pins_in_full_and_rail() {
    hosted(
        MODULE,
        "zero_pins_folder_drag_into_blank_sidebar_space_highlights_and_pins_in_full_and_rail",
        |mut host| {
            let dir = fixture();
            let root = dir.path();
            opened(root, &mut host);
            shown(&mut host, "sidebar-place-home");
            assert!(
                keyed(&host.tree(), "sidebar-heading-pinned").is_none(),
                "zero pins must keep PINNED hidden at rest"
            );

            // Drop 80 pt below places (well below the revealed PINNED heading) in Full mode.
            let [px, py, pw, ph] = bounds(&mut host, "sidebar-places");
            let blank_full = (px + pw / 2.0, py + ph + 80.0);
            let from = entry_centre(&mut host, "documents");
            drag_to(&mut host, from, blank_full, false);

            shown(&mut host, "sidebar-heading-pinned");
            let [_, hy, _, hh] = bounds(&mut host, "sidebar-heading-pinned");
            assert!(
                blank_full.1 >= hy + hh + 35.0,
                "drop target must sit well below PINNED heading (heading bottom {}, target y {})",
                hy + hh,
                blank_full.1
            );
            assert_eq!(
                host.app().sidebar.drop_over(),
                Some(&(DropSite::Gap(0), DropHover::Accepting)),
                "hovering blank space below empty PINNED must activate Gap(0)"
            );
            assert!(
                has_mounted(&mut host, "line"),
                "hovering blank space below empty PINNED must show the insertion line"
            );

            host.runtime().pointer_up(blank_full.0, blank_full.1);
            host.turn();
            idle(&mut host);

            let documents = Location::local(root.join("documents"));
            let pinned = host.run_until(PATIENCE, |h| {
                h.app().sidebar.visible_pins() == vec![documents.clone()]
            });
            assert!(
                pinned,
                "releasing folder in blank space below empty PINNED must pin it; pins={:?}",
                host.app().sidebar.visible_pins()
            );
            shown(&mut host, &super::pin_key(&documents));

            // Clear pins and verify Rail mode pins from blank space below PINNED too.
            glib::MainContext::default().spawn_local(async move {
                bookmarks::update(|_| Some(Vec::new()))
                    .await
                    .expect("clear bookmarks");
            });
            let cleared = host.run_until(PATIENCE, |h| h.app().sidebar.visible_pins().is_empty());
            assert!(cleared, "pins cleared before rail check");
            host.runtime()
                .update(|app: &mut App, _| app.sidebar.state.width.choose(Step::Rail));
            idle(&mut host);

            let [rx, ry, rw, rh] = bounds(&mut host, "sidebar-places");
            let blank_rail = (rx + rw / 2.0, ry + rh + 80.0);
            let from = entry_centre(&mut host, "archive");
            // Cross drag slop in the file listing, then jump directly into blank rail space in a
            // single move to verify the revealed PINNED drop zone activates without extra motion.
            host.runtime().pointer_move(from.0, from.1);
            host.turn();
            host.runtime().pointer_down(from.0, from.1);
            host.turn();
            host.runtime().pointer_move(from.0 - 12.0, from.1);
            host.turn();
            host.runtime().pointer_move(blank_rail.0, blank_rail.1);
            host.turn();
            idle(&mut host);
            assert_eq!(
                host.app().sidebar.drop_over(),
                Some(&(DropSite::Gap(0), DropHover::Accepting)),
                "rail mode: jumping directly into blank space below empty PINNED must activate Gap(0)"
            );
            host.runtime().pointer_up(blank_rail.0, blank_rail.1);
            host.turn();
            idle(&mut host);

            let archive = Location::local(root.join("archive"));
            let rail_pinned = host.run_until(PATIENCE, |h| {
                h.app().sidebar.visible_pins() == vec![archive.clone()]
            });
            assert!(
                rail_pinned,
                "rail mode: releasing folder in blank space below empty PINNED must pin it"
            );
        },
    );
}

#[test]
fn zero_pins_plain_file_drag_into_blank_sidebar_space_does_not_highlight_or_pin() {
    hosted(
        MODULE,
        "zero_pins_plain_file_drag_into_blank_sidebar_space_does_not_highlight_or_pin",
        |mut host| {
            let dir = fixture();
            let root = dir.path();
            opened(root, &mut host);
            shown(&mut host, "sidebar-place-home");

            let [px, py, pw, ph] = bounds(&mut host, "sidebar-places");
            let blank = (px + pw / 2.0, py + ph + 80.0);
            let from = entry_centre(&mut host, "todo.txt");
            // Cross drag slop in the file listing, then jump directly into blank sidebar space.
            host.runtime().pointer_move(from.0, from.1);
            host.turn();
            host.runtime().pointer_down(from.0, from.1);
            host.turn();
            host.runtime().pointer_move(from.0 - 12.0, from.1);
            host.turn();
            host.runtime().pointer_move(blank.0, blank.1);
            host.turn();
            idle(&mut host);

            assert_eq!(
                host.app().sidebar.drop_over(),
                Some(&(DropSite::Gap(0), DropHover::Rejecting)),
                "plain file drag entering blank empty PINNED area must land as Rejecting on Gap(0)"
            );
            assert_eq!(
                host.app().sidebar.state.gap_verdict(),
                PinVerdict::Refused,
                "Gap(0) must keep the Refused verdict after transitioning from Background"
            );
            assert!(
                !has_mounted(&mut host, "line"),
                "plain file drag must not render a pin insertion line"
            );

            // Nudging inside the blank area must keep Gap(0) Rejecting and never flip to Accepting.
            let nudged = (blank.0, blank.1 + 12.0);
            host.runtime().pointer_move(nudged.0, nudged.1);
            host.turn();
            idle(&mut host);
            assert_eq!(
                host.app().sidebar.drop_over(),
                Some(&(DropSite::Gap(0), DropHover::Rejecting)),
                "nudging a plain file inside blank empty PINNED area must stay Rejecting"
            );
            assert_eq!(
                host.app().sidebar.state.gap_verdict(),
                PinVerdict::Refused,
                "nudging must preserve PinVerdict::Refused"
            );
            assert!(
                !has_mounted(&mut host, "line"),
                "nudging a plain file must never flash a pin insertion line"
            );

            host.runtime().pointer_up(nudged.0, nudged.1);
            host.turn();
            idle(&mut host);
            host.run_until(std::time::Duration::from_millis(200), |_| false);
            assert!(
                host.app().sidebar.visible_pins().is_empty(),
                "plain file dropped below empty PINNED must not be pinned"
            );
            assert!(
                root.join("todo.txt").exists(),
                "refused pin drop must leave source file intact"
            );
        },
    );
}

#[test]
fn zero_pins_with_devices_drops_into_device_row_and_pins_below_pinned_heading() {
    hosted(
        MODULE,
        "zero_pins_with_devices_drops_into_device_row_and_pins_below_pinned_heading",
        |mut host| {
            let dir = fixture();
            let root = dir.path();
            let usb_root = home().join("media-usb");
            std::fs::create_dir_all(&usb_root).expect("usb mount dir");
            opened(root, &mut host);
            shown(&mut host, "sidebar-place-home");

            let usb_for_seed = usb_root.clone();
            host.runtime().update(move |app: &mut App, _| {
                super::devices::seed_menu_devices_for_test(
                    app,
                    vec![(
                        "USB Drive",
                        super::devices::DeviceMenuInfo {
                            id: "usb".into(),
                            root: Some(Location::local(&usb_for_seed)),
                            lock: None,
                            release: None,
                            can_mount: false,
                            can_format: false,
                            can_label: false,
                            has_properties: true,
                            network: false,
                            can_disconnect: false,
                            pending: false,
                        },
                    )],
                );
            });
            idle(&mut host);
            shown(&mut host, "sidebar-device-usb");

            // Dropping a folder onto the device row moves it into the device rather than pinning.
            let from = entry_centre(&mut host, "documents");
            let [px, py, pw, ph] = bounds(&mut host, "sidebar-places");
            drag_to(&mut host, from, (px + pw / 2.0, py + ph + 20.0), false);
            let [dx, dy, dw, dh] = bounds(&mut host, "sidebar-device-usb");
            let usb_mid = (dx + dw / 2.0, dy + dh / 2.0);
            host.runtime().pointer_move(usb_mid.0, usb_mid.1);
            host.turn();
            idle(&mut host);
            assert_eq!(
                host.app().sidebar.drop_over(),
                Some(&(
                    DropSite::Item(ItemId::Device("usb".into())),
                    DropHover::Accepting
                )),
                "moving onto the DEVICES row must target the device, not Gap(0)"
            );
            host.runtime().pointer_up(usb_mid.0, usb_mid.1);
            host.turn();
            idle(&mut host);
            let moved = host.run_until(PATIENCE, |_| usb_root.join("documents").is_dir());
            assert!(
                moved,
                "folder dropped on DEVICES row must move into the device"
            );
            assert!(
                host.app().sidebar.visible_pins().is_empty(),
                "dropping on DEVICES row must not pin"
            );

            // Dropping another folder in the revealed empty PINNED drop zone above DEVICES pins it.
            let from = entry_centre(&mut host, "archive");
            drag_to(&mut host, from, (px + pw / 2.0, py + ph + 20.0), false);
            let [hx, hy, hw, hh] = bounds(&mut host, "sidebar-heading-pinned");
            let pin_zone = (hx + hw / 2.0, hy + hh + 20.0);
            host.runtime().pointer_move(pin_zone.0, pin_zone.1);
            host.turn();
            idle(&mut host);
            assert_eq!(
                host.app().sidebar.drop_over(),
                Some(&(DropSite::Gap(0), DropHover::Accepting)),
                "hovering below empty PINNED above DEVICES must activate Gap(0)"
            );
            host.runtime().pointer_up(pin_zone.0, pin_zone.1);
            host.turn();
            idle(&mut host);

            let archive = Location::local(root.join("archive"));
            let pinned = host.run_until(PATIENCE, |h| {
                h.app().sidebar.visible_pins() == vec![archive.clone()]
            });
            assert!(
                pinned,
                "dropping below empty PINNED above DEVICES must pin the folder"
            );
        },
    );
}

#[test]
fn update_notice_keeps_identical_height_between_full_and_rail_across_text_sizes() {
    use strata_desktop::{
        services::{BuildKind, InstallRequest, ReleaseMetadata, UpdateMethod},
        settings::TextSize,
    };

    hosted(
        MODULE,
        "update_notice_keeps_identical_height_between_full_and_rail_across_text_sizes",
        |mut host| {
            super::update_notice::seed_for_test(Some(crate::settings_dialog::AvailableUpdate {
                release: ReleaseMetadata {
                    version: "9.5.0".to_owned(),
                    url: "https://github.com/lgse/strata/releases/tag/v9.5.0".to_owned(),
                    notes: String::new(),
                    note_blocks: Vec::new(),
                    kind: BuildKind::Stable,
                    tag: "v9.5.0".to_owned(),
                    published_at: None,
                    commit: None,
                },
                install: InstallRequest {
                    tag: "v9.5.0".to_owned(),
                    asset_name: "strata-9.5.0-x86_64.tar.gz".to_owned(),
                    advertised_url:
                        "https://github.com/lgse/strata/releases/download/v9.5.0/strata-9.5.0-x86_64.tar.gz"
                            .to_owned(),
                },
                method: UpdateMethod::InPlace,
            }));
            host.turn();
            idle(&mut host);

            for size in [8u32, 13, 24, 32, 48] {
                host.runtime().update(move |app: &mut App, _| {
                    crate::shell::saved(app).change(|saved| saved.text_size = TextSize::new(size));
                    crate::shell::follow_look(app);
                    app.sidebar.state.width.choose(Step::Full);
                });
                host.turn();
                idle(&mut host);
                let [_, full_y, _, full_h] = bounds(&mut host, super::update_notice::KEY);

                host.runtime().update(|app: &mut App, _| {
                    app.sidebar.state.width.choose(Step::Rail);
                });
                host.turn();
                idle(&mut host);
                let [_, rail_y, _, rail_h] = bounds(&mut host, super::update_notice::KEY);

                assert!(
                    full_h >= 38.0,
                    "Full update notice height must stay >= 38.0 at text_size={size}, got {full_h}"
                );
                if size >= 24 {
                    assert!(
                        full_h > 38.0,
                        "Full update notice should grow past 38.0 at text_size={size}, got {full_h}"
                    );
                }
                assert_eq!(
                    rail_h, full_h,
                    "Rail update notice height ({rail_h}) must match Full ({full_h}) at text_size={size}"
                );
                assert_eq!(
                    rail_y, full_y,
                    "Rail update notice y ({rail_y}) must match Full ({full_y}) at text_size={size}"
                );
            }
        },
    );
}

fn pin_names(host: &Offscreen) -> Vec<String> {
    host.app()
        .sidebar
        .listed
        .pins
        .iter()
        .map(|pin| pin.label.clone())
        .collect()
}

fn seed_three_pins() {
    for name in ["documents", "archive", "projects"] {
        std::fs::create_dir_all(home().join(name)).expect("pinned folder");
    }
    seed_pins(&format!(
        "{}{}{}",
        pin(&home().join("documents"), "documents"),
        pin(&home().join("archive"), "archive"),
        pin(&home().join("projects"), "projects"),
    ));
}

fn drag_pin_to_order(
    host: &mut Offscreen,
    source_key: &str,
    target_key: &str,
    after: bool,
    expected: &[&str],
) {
    let [sx, sy, sw, sh] = bounds(host, source_key);
    let [_, ty, _, th] = bounds(host, target_key);
    let drop_y = if after { ty + th + 1.0 } else { ty + th * 0.1 };
    drag(
        host,
        (sx + sw / 2.0, sy + sh / 2.0),
        (sx + sw / 2.0, drop_y),
    );
    assert!(
        host.run_until(PATIENCE, |h| pin_names(h) == expected),
        "expected pins {expected:?}; got {:?}",
        pin_names(host)
    );
    idle(host);
}

#[test]
fn drag_reordering_pins_keeps_keyboard_focus_and_activation_on_moved_pin() {
    hosted_after(
        MODULE,
        "drag_reordering_pins_keeps_keyboard_focus_and_activation_on_moved_pin",
        seed_three_pins,
        |mut host| {
            let docs = Location::local(home().join("documents"));
            let archive = Location::local(home().join("archive"));
            let projects = Location::local(home().join("projects"));
            let docs_key = super::pin_key(&docs);
            let archive_key = super::pin_key(&archive);
            let projects_key = super::pin_key(&projects);
            let archive_item = ItemId::Pin(super::places::pin_id(&archive));

            for key in [&docs_key, &archive_key, &projects_key] {
                shown(&mut host, key);
            }

            // Drag archive (index 1) above documents (index 0): focus follows archive.
            drag_pin_to_order(
                &mut host,
                &archive_key,
                &docs_key,
                false,
                &["archive", "documents", "projects"],
            );
            assert_eq!(focused(&host.tree()).as_deref(), Some(archive_key.as_str()));

            // Arrow navigation and Enter operate from archive's new slot (index 0).
            press(&mut host, Key::Down, Mods::default());
            assert_eq!(focused(&host.tree()).as_deref(), Some(docs_key.as_str()));
            press(&mut host, Key::Up, Mods::default());
            assert_eq!(focused(&host.tree()).as_deref(), Some(archive_key.as_str()));
            press(&mut host, Key::Enter, Mods::default());
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().active_location().as_ref() == Some(&archive)
            }));
            assert_eq!(host.app().sidebar.current.as_ref(), Some(&archive_item));

            // Drag archive (index 0) below projects (index 2): focus and current stay on archive.
            drag_pin_to_order(
                &mut host,
                &archive_key,
                &projects_key,
                true,
                &["documents", "projects", "archive"],
            );
            assert_eq!(focused(&host.tree()).as_deref(), Some(archive_key.as_str()));
            assert_eq!(host.app().sidebar.current.as_ref(), Some(&archive_item));

            // Arrow navigation from index 2 reaches projects, and Enter re-opens archive.
            press(&mut host, Key::Up, Mods::default());
            assert_eq!(
                focused(&host.tree()).as_deref(),
                Some(projects_key.as_str())
            );
            press(&mut host, Key::Enter, Mods::default());
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().active_location().as_ref() == Some(&projects)
            }));
            let focus_projects = projects_key.clone();
            host.runtime()
                .update(move |_, tx| tx.focus(focus_projects, true));
            idle(&mut host);
            press(&mut host, Key::Down, Mods::default());
            assert_eq!(focused(&host.tree()).as_deref(), Some(archive_key.as_str()));
            press(&mut host, Key::Enter, Mods::default());
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().active_location().as_ref() == Some(&archive)
            }));
        },
    );
}

#[test]
fn external_pin_reorder_preserves_focus_on_unchanged_focused_pin() {
    hosted_after(
        MODULE,
        "external_pin_reorder_preserves_focus_on_unchanged_focused_pin",
        || {
            std::fs::create_dir_all(home().join("documents")).expect("documents folder");
            std::fs::create_dir_all(home().join("archive")).expect("archive folder");
            seed_pins(&format!(
                "{}{}",
                pin(&home().join("documents"), "documents"),
                pin(&home().join("archive"), "archive"),
            ));
        },
        |mut host| {
            let docs_key = super::pin_key(&Location::local(home().join("documents")));
            let archive_key = super::pin_key(&Location::local(home().join("archive")));
            shown(&mut host, &docs_key);
            shown(&mut host, &archive_key);

            let focus_docs = docs_key.clone();
            host.runtime()
                .update(move |_, tx| tx.focus(focus_docs, true));
            idle(&mut host);
            assert_eq!(focused(&host.tree()).as_deref(), Some(docs_key.as_str()));

            let reordered = format!(
                "{}{}",
                pin(&home().join("archive"), "archive"),
                pin(&home().join("documents"), "documents"),
            );
            glib::MainContext::default().spawn_local(async move {
                bookmarks::update(move |_| Some(reordered.clone().into_bytes()))
                    .await
                    .expect("bookmarks updated");
            });
            assert!(host.run_until(PATIENCE, |h| pin_names(h) == ["archive", "documents"]));
            idle(&mut host);
            assert_eq!(
                focused(&host.tree()).as_deref(),
                Some(docs_key.as_str()),
                "external bookmark reorder must keep focus on documents instead of index 0"
            );
        },
    );
}
