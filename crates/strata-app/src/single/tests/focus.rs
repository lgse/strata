// SPDX-License-Identifier: MIT

use std::path::Path;

use rune::{Key, Mods};
use serde_json::Value;
use strata_core::model::Location;

use super::{Case, ICONS, LIST, MODULE};
use crate::{
    commands::{self, On},
    host::offscreen::Offscreen,
    shell::{
        self,
        tabs::{self, shown_tab, tab_browser},
    },
    test_support::{
        PATIENCE, fixture,
        view::{all, field, hosted_in, idle, open, press},
    },
};

fn alt() -> Mods {
    Mods {
        alt: true,
        ..Mods::default()
    }
}

fn ctrl() -> Mods {
    Mods {
        ctrl: true,
        ..Mods::default()
    }
}

fn focused_key(host: &mut Offscreen) -> Option<String> {
    let mut key = None;
    host.runtime()
        .update(|_, tx| key = tx.focused().map(str::to_owned));
    idle(host);
    key
}

fn focus_key(host: &mut Offscreen, key: &'static str) {
    host.runtime().update(move |_, tx| tx.focus(key, true));
    idle(host);
}

fn focus_dynamic(host: &mut Offscreen, key: String) {
    host.runtime().update(move |_, tx| tx.focus(key, true));
    idle(host);
}

fn click_key(host: &mut Offscreen, key: &str) {
    idle(host);
    let elements = host.runtime().elements();
    let target = elements
        .iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("element {key:?} is drawn"));
    let [x, y, w, h] = target.visible;
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    host.runtime().pointer_move(cx, cy);
    host.runtime().pointer_down(cx, cy);
    host.turn();
    host.runtime().pointer_up(cx, cy);
    idle(host);
}

fn wait_location(host: &mut Offscreen, expected: &Location, after: &str) {
    let reached = host.run_until(PATIENCE, |host| {
        host.app().browser().active_location().as_ref() == Some(expected)
            && host
                .app()
                .browser()
                .column_snapshot(0)
                .is_some_and(|snapshot| !snapshot.loading)
    });
    assert!(
        reached,
        "after {after}, expected {expected:?}, got {:?}",
        host.app().browser().active_location()
    );
    idle(host);
}

fn wait_key_shown(host: &mut Offscreen, key: &str) {
    let shown = host.run_until(PATIENCE, |host| {
        host.elements()
            .iter()
            .any(|el| !el.exiting && el.key.as_deref() == Some(key))
    });
    assert!(shown, "element {key:?} did not appear");
    idle(host);
}

fn is_disabled(host: &Offscreen, key: &str) -> bool {
    let tree = host.tree();
    fn find<'a>(node: &'a Value, key: &str) -> Option<&'a Value> {
        if node["key"] == key {
            return Some(node);
        }
        node["children"]
            .as_array()
            .map_or(&[][..], Vec::as_slice)
            .iter()
            .find_map(|child| find(child, key))
    }
    find(&tree, key)
        .and_then(|node| node["states"].as_array())
        .is_some_and(|states| states.iter().any(|state| state == "disabled"))
}

fn crumb_key_named(host: &Offscreen, name: &str) -> String {
    let tree = host.tree();
    let matches = all(&tree, &|node| {
        node["key"]
            .as_str()
            .is_some_and(|key| key.starts_with("location-"))
            && node["name"] == name
    });
    matches
        .first()
        .and_then(|node| node["key"].as_str())
        .unwrap_or_else(|| panic!("breadcrumb named {name:?} not found"))
        .to_owned()
}

fn nested_fixture() -> (tempfile::TempDir, Location, Location, Location) {
    let folder = fixture();
    let nested_path = folder.path().join("documents/nested");
    std::fs::create_dir(&nested_path).expect("nested folder");
    std::fs::write(nested_path.join("leaf.txt"), "leaf").expect("leaf file");
    let root = Location::local(folder.path());
    let docs = Location::local(folder.path().join("documents"));
    let nested = Location::local(&nested_path);
    (folder, root, docs, nested)
}

fn navigate_explicit(host: &mut Offscreen, location: &Location, label: &str) {
    host.app().open(location.clone());
    wait_location(host, location, label);
}

fn type_text(host: &mut Offscreen, typed: &str) {
    for ch in typed.chars() {
        press(host, Key::Text(ch.to_string()), Mods::default());
    }
}

fn back_and_forward_buttons_keep_focus_until_disabled(case: &Case, name: &str) {
    hosted_in(MODULE, case.mode, name, |mut host| {
        let (_folder, root, docs, nested) = nested_fixture();
        let back_key = format!("{}-back", case.mode);
        let forward_key = format!("{}-forward", case.mode);
        let up_key = format!("{}-up", case.mode);

        navigate_explicit(&mut host, &root, "open root");
        navigate_explicit(&mut host, &docs, "open documents");
        navigate_explicit(&mut host, &nested, "open nested");

        // Focusing Back and pressing Space keeps focus on Back while more history remains.
        focus_dynamic(&mut host, back_key.clone());
        assert_eq!(focused_key(&mut host).as_deref(), Some(back_key.as_str()));

        press(&mut host, Key::Text(" ".to_owned()), Mods::default());
        wait_location(&mut host, &docs, "first Space on Back");
        assert_eq!(
            focused_key(&mut host).as_deref(),
            Some(back_key.as_str()),
            "Back keeps focus so repeated Space steps back multiple folders"
        );

        // Pressing Space a second time steps back again; when Back disables at the start of
        // history, Rune hands focus to the next enabled sibling (Forward) instead of stealing
        // focus to the listing.
        press(&mut host, Key::Text(" ".to_owned()), Mods::default());
        wait_location(&mut host, &root, "second Space on Back");
        assert!(is_disabled(&host, &back_key), "Back disabled at start");
        assert_eq!(
            focused_key(&mut host).as_deref(),
            Some(forward_key.as_str()),
            "disabling Back moves focus cleanly to Forward instead of stealing to listing"
        );

        // Pressing Space on the now-focused Forward button keeps focus on Forward while more
        // forward history remains.
        press(&mut host, Key::Text(" ".to_owned()), Mods::default());
        wait_location(&mut host, &docs, "first Space on Forward");
        assert_eq!(
            focused_key(&mut host).as_deref(),
            Some(forward_key.as_str()),
            "Forward keeps focus while more forward history remains"
        );

        // Step to nested, then click Back with the pointer (reproducing live QA BRW-VIEW-26).
        press(&mut host, Key::Text(" ".to_owned()), Mods::default());
        wait_location(&mut host, &nested, "second Space on Forward");
        click_key(&mut host, &back_key);
        wait_location(&mut host, &docs, "pointer click on Back");
        assert_eq!(
            focused_key(&mut host).as_deref(),
            Some(back_key.as_str()),
            "clicking Back must not steal focus onto the listing"
        );

        // Parent button also keeps focus when activated from keyboard.
        focus_dynamic(&mut host, up_key.clone());
        press(&mut host, Key::Enter, Mods::default());
        wait_location(&mut host, &root, "Enter on Up");
        assert_eq!(
            focused_key(&mut host).as_deref(),
            Some(up_key.as_str()),
            "Up button keeps focus across parent navigation"
        );
    });
}

#[test]
fn back_and_forward_buttons_keep_focus_in_icons() {
    back_and_forward_buttons_keep_focus_until_disabled(
        &ICONS,
        "focus::back_and_forward_buttons_keep_focus_in_icons",
    );
}

#[test]
fn back_and_forward_buttons_keep_focus_in_list() {
    back_and_forward_buttons_keep_focus_until_disabled(
        &LIST,
        "focus::back_and_forward_buttons_keep_focus_in_list",
    );
}

fn history_and_parent_preserve_sidebar_and_header_focus(case: &Case, name: &str) {
    hosted_in(MODULE, case.mode, name, |mut host| {
        let (_folder, root, docs, _nested) = nested_fixture();
        navigate_explicit(&mut host, &root, "open root");
        navigate_explicit(&mut host, &docs, "open documents");
        wait_key_shown(&mut host, "sidebar-place-home");

        // Alt+Left, Alt+Right, and Alt+Up with sidebar focused keep focus in the sidebar.
        focus_key(&mut host, "sidebar-place-home");
        press(&mut host, Key::Left, alt());
        wait_location(&mut host, &root, "Alt+Left from sidebar");
        assert_eq!(
            focused_key(&mut host).as_deref(),
            Some("sidebar-place-home"),
            "Alt+Left must preserve sidebar focus"
        );

        press(&mut host, Key::Right, alt());
        wait_location(&mut host, &docs, "Alt+Right from sidebar");
        assert_eq!(
            focused_key(&mut host).as_deref(),
            Some("sidebar-place-home"),
            "Alt+Right must preserve sidebar focus"
        );

        press(&mut host, Key::Up, alt());
        wait_location(&mut host, &root, "Alt+Up from sidebar");
        assert_eq!(
            focused_key(&mut host).as_deref(),
            Some("sidebar-place-home"),
            "Alt+Up must preserve sidebar focus"
        );

        // Alt+Left with a window header button focused preserves header focus.
        navigate_explicit(&mut host, &docs, "re-enter documents");
        focus_key(&mut host, "header-search");
        press(&mut host, Key::Left, alt());
        wait_location(&mut host, &root, "Alt+Left from header button");
        assert_eq!(
            focused_key(&mut host).as_deref(),
            Some("header-search"),
            "Alt+Left must preserve header button focus"
        );
    });
}

#[test]
fn history_and_parent_preserve_sidebar_and_header_focus_in_icons() {
    history_and_parent_preserve_sidebar_and_header_focus(
        &ICONS,
        "focus::history_and_parent_preserve_sidebar_and_header_focus_in_icons",
    );
}

#[test]
fn history_and_parent_preserve_sidebar_and_header_focus_in_list() {
    history_and_parent_preserve_sidebar_and_header_focus(
        &LIST,
        "focus::history_and_parent_preserve_sidebar_and_header_focus_in_list",
    );
}

fn pane_filter_nowhere_and_explicit_visits_focus_listing(case: &Case, name: &str) {
    hosted_in(MODULE, case.mode, name, |mut host| {
        let home = std::path::PathBuf::from(std::env::var_os("HOME").expect("test HOME"));
        std::fs::write(home.join("home_file.txt"), "home").expect("home file");
        let home_loc = Location::local(&home);
        let (folder, root, docs, _nested) = nested_fixture();
        let root_name = root.display_name();

        // 1. Entering a subfolder from the listing focuses the listing.
        open(&mut host, case.shape, folder.path());
        press(&mut host, case.next.clone(), Mods::default());
        press(&mut host, Key::Enter, Mods::default());
        wait_location(&mut host, &docs, "Enter documents from listing");
        assert_eq!(
            focused_key(&mut host).as_deref(),
            Some(case.mode),
            "entering a folder from the listing focuses the listing"
        );

        // 2. History navigation from inside the pane's Ctrl+F filter field focuses the restored listing.
        press(&mut host, Key::Text("f".to_owned()), ctrl());
        let filter_focused = host.run_until(PATIENCE, |host| {
            field(host).is_some_and(|(_, focused)| focused)
        });
        assert!(filter_focused, "Ctrl+F focused the pane filter field");
        assert!(
            focused_key(&mut host)
                .as_deref()
                .is_some_and(|key| key.starts_with("filter-")),
            "focus is on the pane filter field"
        );
        host.runtime().update(|app, tx| {
            commands::run(app, "history-back", On::Focus, tx);
        });
        wait_location(&mut host, &root, "history-back from pane filter field");
        assert_eq!(
            focused_key(&mut host).as_deref(),
            Some(case.mode),
            "history navigation from the pane filter field focuses the restored listing"
        );

        // 3. History navigation with focus nowhere (None) focuses the listing.
        host.runtime().update(|_, tx| tx.blur());
        idle(&mut host);
        assert_eq!(focused_key(&mut host), None, "focus is nowhere");
        press(&mut host, Key::Right, alt());
        wait_location(&mut host, &docs, "Alt+Right from nowhere");
        assert_eq!(
            focused_key(&mut host).as_deref(),
            Some(case.mode),
            "history navigation with focus nowhere focuses the listing"
        );

        // 4. Explicit visit via sidebar click focuses the listing.
        wait_key_shown(&mut host, "sidebar-place-home");
        click_key(&mut host, "sidebar-place-home");
        wait_location(&mut host, &home_loc, "sidebar Home click");
        assert_eq!(
            focused_key(&mut host).as_deref(),
            Some(case.mode),
            "sidebar click focuses the listing"
        );

        // 5. Explicit visit via breadcrumb click focuses the listing.
        navigate_explicit(&mut host, &docs, "open documents for breadcrumb");
        let root_crumb = crumb_key_named(&host, &root_name);
        click_key(&mut host, &root_crumb);
        wait_location(&mut host, &root, "breadcrumb click");
        assert_eq!(
            focused_key(&mut host).as_deref(),
            Some(case.mode),
            "breadcrumb click focuses the listing"
        );

        // 6. Explicit visit via location bar Enter focuses the listing.
        press(&mut host, Key::Text("l".to_owned()), ctrl());
        let editing_loc = host.run_until(PATIENCE, |host| {
            field(host).is_some_and(|(_, focused)| focused)
        });
        assert!(editing_loc, "Ctrl+L focused location bar");
        type_text(&mut host, &docs.display_path());
        press(&mut host, Key::Enter, Mods::default());
        wait_location(&mut host, &docs, "location bar Enter");
        assert_eq!(
            focused_key(&mut host).as_deref(),
            Some(case.mode),
            "location bar Enter focuses the listing"
        );
    });
}

#[test]
fn pane_filter_nowhere_and_explicit_visits_focus_listing_in_icons() {
    pane_filter_nowhere_and_explicit_visits_focus_listing(
        &ICONS,
        "focus::pane_filter_nowhere_and_explicit_visits_focus_listing_in_icons",
    );
}

#[test]
fn pane_filter_nowhere_and_explicit_visits_focus_listing_in_list() {
    pane_filter_nowhere_and_explicit_visits_focus_listing(
        &LIST,
        "focus::pane_filter_nowhere_and_explicit_visits_focus_listing_in_list",
    );
}

fn open_second_tab(host: &mut Offscreen, path: &Path) {
    let target = Location::local(path);
    host.runtime().update({
        let target = target.clone();
        move |app, tx| {
            tabs::open(app, Some(target), 1, tx);
        }
    });
    wait_location(host, &target, "open second tab");
}

fn parked_tab_modal_and_rename_never_lose_focus(case: &Case, name: &str) {
    hosted_in(MODULE, case.mode, name, |mut host| {
        let (folder, root, docs, _nested) = nested_fixture();
        let archive = Location::local(folder.path().join("archive"));

        // 1. A parked/background tab navigating must never steal focus from the active tab.
        open(&mut host, case.shape, folder.path());
        let first_tab = shown_tab(host.app());
        open_second_tab(&mut host, &folder.path().join("archive"));
        wait_key_shown(&mut host, "sidebar-place-home");
        focus_key(&mut host, "sidebar-place-home");

        let parked_browser = tab_browser(host.app(), first_tab)
            .expect("first tab is parked")
            .clone();
        parked_browser.navigate(docs.clone());
        let parked_moved = host.run_until(PATIENCE, |_| {
            parked_browser.active_location().as_ref() == Some(&docs)
                && parked_browser
                    .column_snapshot(0)
                    .is_some_and(|snapshot| !snapshot.loading)
        });
        assert!(parked_moved, "parked tab finished navigating");
        idle(&mut host);
        assert_eq!(
            host.app().browser().active_location().as_ref(),
            Some(&archive),
            "active tab stayed on archive"
        );
        assert_eq!(
            focused_key(&mut host).as_deref(),
            Some("sidebar-place-home"),
            "parked tab navigation must not steal focus from the active tab"
        );

        // 2. An active modal dialog (Settings) must never lose focus to a navigation.
        host.runtime().update(|app, tx| {
            commands::run(app, "settings", On::Focus, tx);
        });
        let modal_open = host.run_until(PATIENCE, |host| shell::modal_open(host.app()));
        assert!(modal_open, "Settings modal opened");
        idle(&mut host);
        let modal_focus = focused_key(&mut host);
        assert_ne!(
            modal_focus.as_deref(),
            Some(case.mode),
            "Settings modal holds focus outside the listing"
        );

        navigate_explicit(&mut host, &root, "navigate while modal is open");
        assert!(shell::modal_open(host.app()), "Settings modal stays open");
        assert_eq!(
            focused_key(&mut host),
            modal_focus,
            "navigation must not steal focus from an open modal dialog"
        );

        press(&mut host, Key::Escape, Mods::default());
        let modal_closed = host.run_until(PATIENCE, |host| !shell::modal_open(host.app()));
        assert!(modal_closed, "Settings modal closed");
        idle(&mut host);

        // 3. An active inline rename (F2) must never lose focus on pane replay/regroup.
        focus_key(&mut host, case.mode);
        press(&mut host, Key::End, Mods::default());
        press(&mut host, Key::Function(2), Mods::default());
        let editing = host.run_until(PATIENCE, |host| {
            field(host).is_some_and(|(text, focused)| focused && text == "todo.txt")
        });
        assert!(editing, "F2 opened focused inline rename editor");
        let rename_focus = focused_key(&mut host);

        host.runtime().update(shell::regroup);
        idle(&mut host);
        assert_eq!(
            field(&host),
            Some(("todo.txt".to_owned(), true)),
            "inline rename stays open and focused through pane rebuild"
        );
        assert_eq!(
            focused_key(&mut host),
            rename_focus,
            "pane rebuild must not steal focus from inline rename"
        );
    });
}

#[test]
fn parked_tab_modal_and_rename_never_lose_focus_in_icons() {
    parked_tab_modal_and_rename_never_lose_focus(
        &ICONS,
        "focus::parked_tab_modal_and_rename_never_lose_focus_in_icons",
    );
}

#[test]
fn parked_tab_modal_and_rename_never_lose_focus_in_list() {
    parked_tab_modal_and_rename_never_lose_focus(
        &LIST,
        "focus::parked_tab_modal_and_rename_never_lose_focus_in_list",
    );
}
