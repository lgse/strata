// SPDX-License-Identifier: MIT

use rune::{Key, KeyEvent, Mods, Tx};
use strata_core::model::Location;

use crate::{
    App,
    host::offscreen::Offscreen,
    shell,
    test_support::{
        PATIENCE, fixture, send_key,
        view::{self, hosted_in, hosted_with},
    },
};

const MODULE: &str = "pane_header::nav::tests";

fn idle(host: &mut Offscreen) {
    while host.turn() {
        host.runtime().settle_all();
    }
}

fn focused_key(host: &mut Offscreen) -> Option<String> {
    let mut key = None;
    host.runtime()
        .update(|_: &mut App, tx: &mut Tx| key = tx.focused().map(str::to_owned));
    idle(host);
    key
}

fn focus_visible(host: &mut Offscreen) -> bool {
    let mut visible = false;
    host.runtime()
        .update(|_: &mut App, tx: &mut Tx| visible = tx.focus_visible());
    idle(host);
    visible
}

fn press(host: &mut Offscreen, key: Key, mods: Mods) {
    send_key(host, KeyEvent { key, mods });
    idle(host);
}

fn tap(host: &mut Offscreen, key: Key) {
    press(host, key, Mods::default());
}

fn tap_char(host: &mut Offscreen, ch: &str) {
    tap(host, Key::Text(ch.to_owned()));
}

fn shift() -> Mods {
    Mods {
        shift: true,
        ..Mods::default()
    }
}

fn ctrl() -> Mods {
    Mods {
        ctrl: true,
        cmd: true,
        ..Mods::default()
    }
}

fn wait_sidebar(host: &mut Offscreen) {
    assert!(
        host.run_until(PATIENCE, |h| {
            !view::all(&h.tree(), &|node| node["key"] == "sidebar-place-home").is_empty()
        }),
        "sidebar should mount"
    );
    idle(host);
}

fn open_folder(host: &mut Offscreen, path: &std::path::Path, expect_entry: Option<&str>) {
    let location = Location::local(path);
    host.app().open(location.clone());
    assert!(
        host.run_until(PATIENCE, |h| {
            h.app().browser().active_location().as_ref() == Some(&location)
                && match expect_entry {
                    Some(name) => view::drawn(h).iter().any(|drawn| drawn == name),
                    None => h
                        .app()
                        .browser()
                        .column_entry_counts(0)
                        .is_some_and(|counts| counts.total == 0),
                }
        }),
        "folder {} should load",
        path.display()
    );
    idle(host);
}

fn focus_view(host: &mut Offscreen, key: &'static str) {
    host.runtime()
        .update(move |_: &mut App, tx: &mut Tx| tx.focus(key, false));
    idle(host);
}

fn selected_names(host: &Offscreen) -> Vec<String> {
    host.app()
        .browser()
        .selected_entries()
        .into_iter()
        .map(|entry| entry.display_name)
        .collect()
}

fn assert_single_pane_header_navigation(mode: &'static str, expected: &[&str], name: &str) {
    hosted_in(MODULE, mode, name, |mut host| {
        let folder = fixture();
        let sub = folder.path().join("documents");
        open_folder(&mut host, &sub, Some("notes.txt"));
        wait_sidebar(&mut host);

        host.app().browser().select(0, 0);
        idle(&mut host);
        focus_view(&mut host, mode);
        let before_selection = selected_names(&host);
        assert!(!before_selection.is_empty());

        // Up from row 0 skips disabled Back/Forward and lands on Parent folder with focus ring.
        tap(&mut host, Key::Up);
        assert_eq!(focused_key(&mut host).as_deref(), Some(expected[0]));
        assert!(
            focus_visible(&mut host),
            "{mode}: keyboard entry shows focus ring"
        );

        // Right traverses every enabled header control and stops at the rightmost one.
        for &key in &expected[1..] {
            tap(&mut host, Key::Right);
            assert_eq!(focused_key(&mut host).as_deref(), Some(key));
        }
        tap(&mut host, Key::Right);
        assert_eq!(focused_key(&mut host).as_deref(), expected.last().copied());

        // Down returns focus to the listing without altering selection.
        tap(&mut host, Key::Down);
        assert_eq!(focused_key(&mut host).as_deref(), Some(mode));
        assert_eq!(selected_names(&host), before_selection);

        // Up back into header, then Left from leftmost control enters the sidebar.
        tap(&mut host, Key::Up);
        assert_eq!(focused_key(&mut host).as_deref(), Some(expected[0]));
        tap(&mut host, Key::Left);
        assert!(
            focused_key(&mut host)
                .as_deref()
                .is_some_and(|key| key.starts_with("sidebar-")),
            "{mode}: Left from leftmost header control should enter sidebar"
        );

        // Open filter (Ctrl+F), Shift+Tab into Filter button, then Down enters the filter field.
        focus_view(&mut host, mode);
        press(&mut host, Key::Command('f'), ctrl());
        let field_key = focused_key(&mut host).expect("filter field focused");
        assert!(field_key.ends_with("-field"), "{mode}: {field_key}");
        press(&mut host, Key::Tab, shift());
        assert_eq!(focused_key(&mut host).as_deref(), expected.last().copied());
        tap(&mut host, Key::Down);
        assert_eq!(focused_key(&mut host).as_deref(), Some(field_key.as_str()));
        tap(&mut host, Key::Escape);

        // Navigating to another folder enables Back; Up from row 0 now lands on Back.
        open_folder(&mut host, folder.path(), Some("readme.md"));
        host.app().browser().select(0, 0);
        idle(&mut host);
        focus_view(&mut host, mode);
        tap(&mut host, Key::Up);
        let expected_back = format!("{mode}-back");
        assert_eq!(
            focused_key(&mut host).as_deref(),
            Some(expected_back.as_str())
        );
    });
}

#[test]
fn up_left_right_down_in_list_header_and_sidebar() {
    assert_single_pane_header_navigation(
        "list",
        &[
            "list-up",
            "list-sort",
            "list-refresh",
            "list-columns-button",
            "list-filter",
        ],
        "up_left_right_down_in_list_header_and_sidebar",
    );
}

#[test]
fn up_left_right_down_in_icons_header_and_sidebar() {
    assert_single_pane_header_navigation(
        "icons",
        &[
            "icons-up",
            "icons-refresh",
            "icons-thumbnail-size",
            "icons-sort-direction",
            "icons-sort",
            "icons-filter",
        ],
        "up_left_right_down_in_icons_header_and_sidebar",
    );
}

#[test]
fn columns_up_header_arrows_across_columns_sidebar_and_down_preserving_selection() {
    hosted_in(
        MODULE,
        "columns",
        "columns_up_header_arrows_across_columns_sidebar_and_down_preserving_selection",
        |mut host| {
            let folder = fixture();
            open_folder(&mut host, folder.path(), Some("documents"));
            wait_sidebar(&mut host);

            // Select "documents" (index 1 in fixture) and enter it so two columns are open.
            host.app().browser().select(0, 1);
            idle(&mut host);
            focus_view(&mut host, "columns");
            tap(&mut host, Key::Right);
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().browser().active_depth() == Some(1)
                        && view::drawn(h).iter().any(|name| name == "notes.txt")
                }),
                "child column should open"
            );
            idle(&mut host);

            let col1_close = {
                let col1_key = host
                    .app()
                    .columns
                    .column_key(1)
                    .expect("column 1 key exists");
                strata_components::columns::keys::close(&col1_key)
            };
            let col1_before = selected_names(&host);
            assert!(!col1_before.is_empty());

            // Up from row 0 in column 1 enters column 1's leftmost header control with focus ring.
            tap(&mut host, Key::Up);
            assert_eq!(focused_key(&mut host).as_deref(), Some("columns-refresh-1"));
            assert!(focus_visible(&mut host));

            // Right traverses column 1's header controls including Close and stops at the end.
            for expected in [
                "columns-sort-direction-1",
                "columns-sort-1",
                "columns-filter-1",
                col1_close.as_str(),
            ] {
                tap(&mut host, Key::Right);
                assert_eq!(focused_key(&mut host).as_deref(), Some(expected));
            }
            tap(&mut host, Key::Right);
            assert_eq!(focused_key(&mut host).as_deref(), Some(col1_close.as_str()));

            // Down returns to column 1 listing without altering selection.
            tap(&mut host, Key::Down);
            assert_eq!(focused_key(&mut host).as_deref(), Some("columns"));
            assert_eq!(host.app().browser().active_depth(), Some(1));
            assert_eq!(selected_names(&host), col1_before);

            // Up into column 1 header, then Left crosses into column 0's rightmost control.
            tap(&mut host, Key::Up);
            assert_eq!(focused_key(&mut host).as_deref(), Some("columns-refresh-1"));
            tap(&mut host, Key::Left);
            assert_eq!(focused_key(&mut host).as_deref(), Some("columns-filter-0"));

            // Right from column 0's rightmost control crosses back into column 1's leftmost control.
            tap(&mut host, Key::Right);
            assert_eq!(focused_key(&mut host).as_deref(), Some("columns-refresh-1"));

            // Step Left across column 0's header controls and from its leftmost control into sidebar.
            for expected in [
                "columns-filter-0",
                "columns-sort-0",
                "columns-sort-direction-0",
                "columns-refresh-0",
            ] {
                tap(&mut host, Key::Left);
                assert_eq!(focused_key(&mut host).as_deref(), Some(expected));
            }
            tap(&mut host, Key::Left);
            assert!(
                focused_key(&mut host)
                    .as_deref()
                    .is_some_and(|key| key.starts_with("sidebar-")),
                "Left from root column's leftmost header control should enter sidebar"
            );

            // Return from sidebar, enter column 1 header, step Left to column 0 header, then Down:
            // column 0 becomes active and keeps its existing selection ("documents").
            tap(&mut host, Key::Right);
            assert_eq!(focused_key(&mut host).as_deref(), Some("columns"));
            assert_eq!(host.app().browser().active_depth(), Some(1));
            tap(&mut host, Key::Up);
            tap(&mut host, Key::Left);
            assert_eq!(focused_key(&mut host).as_deref(), Some("columns-filter-0"));
            tap(&mut host, Key::Down);
            assert_eq!(focused_key(&mut host).as_deref(), Some("columns"));
            assert_eq!(host.app().browser().active_depth(), Some(0));
            assert_eq!(selected_names(&host), vec!["documents".to_owned()]);
        },
    );
}

fn assert_empty_folder_up(mode: &'static str, expected: &'static str, name: &str) {
    hosted_in(MODULE, mode, name, |mut host| {
        let empty = tempfile::tempdir().expect("empty folder");
        open_folder(&mut host, empty.path(), None);
        focus_view(&mut host, mode);

        tap(&mut host, Key::Up);
        assert_eq!(
            focused_key(&mut host).as_deref(),
            Some(expected),
            "{mode}: Up in empty folder should enter header"
        );
        tap(&mut host, Key::Down);
        assert_eq!(
            focused_key(&mut host).as_deref(),
            Some(mode),
            "{mode}: Down from header should return to empty listing"
        );
    });
}

#[test]
fn empty_folder_up_reaches_header_in_columns() {
    assert_empty_folder_up(
        "columns",
        "columns-refresh-0",
        "empty_folder_up_reaches_header_in_columns",
    );
}

#[test]
fn empty_folder_up_reaches_header_in_icons() {
    assert_empty_folder_up(
        "icons",
        "icons-up",
        "empty_folder_up_reaches_header_in_icons",
    );
}

#[test]
fn empty_folder_up_reaches_header_in_list() {
    assert_empty_folder_up("list", "list-up", "empty_folder_up_reaches_header_in_list");
}

fn assert_keep_arrows_in_file_list(mode: &'static str, name: &str) {
    hosted_with(
        MODULE,
        mode,
        "arrow_navigation_scoped = true\n".to_owned(),
        name,
        |mut host| {
            assert!(shell::preferences(host.app()).arrow_navigation_scoped);
            let folder = fixture();
            open_folder(&mut host, folder.path(), Some("readme.md"));
            host.app().browser().select(0, 0);
            idle(&mut host);
            focus_view(&mut host, mode);

            tap(&mut host, Key::Up);
            assert_eq!(
                focused_key(&mut host).as_deref(),
                Some(mode),
                "{mode}: Up at row 0 must stay in file list when arrow_navigation_scoped = true"
            );

            // Empty folder also keeps Up in the file list when arrow_navigation_scoped = true.
            let empty = tempfile::tempdir().expect("empty folder");
            open_folder(&mut host, empty.path(), None);
            focus_view(&mut host, mode);
            tap(&mut host, Key::Up);
            assert_eq!(
                focused_key(&mut host).as_deref(),
                Some(mode),
                "{mode}: Up in empty folder must stay in file list when arrow_navigation_scoped = true"
            );

            // Shift+Tab in Columns still reaches column header buttons even with arrow_navigation_scoped = true.
            if mode == "columns" {
                press(&mut host, Key::Tab, shift());
                assert_eq!(focused_key(&mut host).as_deref(), Some("columns-filter-0"));
            }
        },
    );
}

#[test]
fn keep_arrows_in_file_list_blocks_up_to_header_in_columns() {
    assert_keep_arrows_in_file_list(
        "columns",
        "keep_arrows_in_file_list_blocks_up_to_header_in_columns",
    );
}

#[test]
fn keep_arrows_in_file_list_blocks_up_to_header_in_icons() {
    assert_keep_arrows_in_file_list(
        "icons",
        "keep_arrows_in_file_list_blocks_up_to_header_in_icons",
    );
}

#[test]
fn keep_arrows_in_file_list_blocks_up_to_header_in_list() {
    assert_keep_arrows_in_file_list(
        "list",
        "keep_arrows_in_file_list_blocks_up_to_header_in_list",
    );
}

#[test]
fn columns_shift_tab_and_tab_traverse_open_filter_and_header_buttons() {
    hosted_in(
        MODULE,
        "columns",
        "columns_shift_tab_and_tab_traverse_open_filter_and_header_buttons",
        |mut host| {
            let folder = fixture();
            open_folder(&mut host, folder.path(), Some("documents"));
            wait_sidebar(&mut host);

            // Open child column 1 so Close button is also present.
            host.app().browser().select(0, 1);
            idle(&mut host);
            focus_view(&mut host, "columns");
            tap(&mut host, Key::Right);
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().active_depth() == Some(1)
                    && view::drawn(h).iter().any(|name| name == "notes.txt")
            }));
            idle(&mut host);

            let col1_close = {
                let col1_key = host.app().columns.column_key(1).expect("column 1 key");
                strata_components::columns::keys::close(&col1_key)
            };

            // Tab from "columns" leaves the strip rather than stepping into header buttons.
            tap(&mut host, Key::Tab);
            let after_tab = focused_key(&mut host);
            assert!(
                after_tab
                    .as_deref()
                    .is_some_and(|key| !key.starts_with("columns")),
                "Tab from columns listing should leave the strip, got {after_tab:?}"
            );

            // Shift+Tab from "columns" steps backward through column 1's header controls, then leaves before strip.
            focus_view(&mut host, "columns");
            for expected in [
                col1_close.as_str(),
                "columns-filter-1",
                "columns-sort-1",
                "columns-sort-direction-1",
                "columns-refresh-1",
            ] {
                press(&mut host, Key::Tab, shift());
                assert_eq!(focused_key(&mut host).as_deref(), Some(expected));
            }
            press(&mut host, Key::Tab, shift());
            let before_strip = focused_key(&mut host);
            assert!(
                before_strip
                    .as_deref()
                    .is_some_and(|key| !key.starts_with("columns")),
                "Shift+Tab past first column header control should leave before strip, got {before_strip:?}"
            );

            // Forward Tab from columns-refresh-1 walks every header button and returns to "columns".
            focus_view(&mut host, "columns");
            tap(&mut host, Key::Up);
            assert_eq!(focused_key(&mut host).as_deref(), Some("columns-refresh-1"));
            for expected in [
                "columns-sort-direction-1",
                "columns-sort-1",
                "columns-filter-1",
                col1_close.as_str(),
                "columns",
            ] {
                tap(&mut host, Key::Tab);
                assert_eq!(focused_key(&mut host).as_deref(), Some(expected));
            }

            // Open column 1's filter, move to listing, and verify Shift+Tab visits filter field then header buttons.
            press(&mut host, Key::Command('f'), ctrl());
            let field_key = focused_key(&mut host).expect("column filter field focused");
            assert!(field_key.ends_with("-field"), "got {field_key}");
            tap(&mut host, Key::Tab);
            assert_eq!(focused_key(&mut host).as_deref(), Some("columns"));

            press(&mut host, Key::Tab, shift());
            assert_eq!(focused_key(&mut host).as_deref(), Some(field_key.as_str()));

            press(&mut host, Key::Tab, shift());
            assert_eq!(focused_key(&mut host).as_deref(), Some(col1_close.as_str()));
            assert!(
                crate::filter::is_open(host.app()),
                "moving into the filtered column's header must keep the filter open"
            );

            // Down from the header button enters the open filter field.
            tap(&mut host, Key::Down);
            assert_eq!(focused_key(&mut host).as_deref(), Some(field_key.as_str()));

            // Shift+Tab all the way past the first header button leaves the column and closes the filter.
            for expected in [
                col1_close.as_str(),
                "columns-filter-1",
                "columns-sort-1",
                "columns-sort-direction-1",
                "columns-refresh-1",
            ] {
                press(&mut host, Key::Tab, shift());
                assert_eq!(focused_key(&mut host).as_deref(), Some(expected));
            }
            press(&mut host, Key::Tab, shift());
            assert!(
                host.run_until(PATIENCE, |h| !crate::filter::is_open(h.app())),
                "leaving the filtered column via Shift+Tab should close its filter"
            );
        },
    );
}

fn assert_hjkl_header_nav(
    mode: &'static str,
    first: &'static str,
    second: &'static str,
    name: &str,
) {
    hosted_with(
        MODULE,
        mode,
        "type_to_search = false\n".to_owned(),
        name,
        |mut host| {
            let folder = fixture();
            let sub = folder.path().join("documents");
            open_folder(&mut host, &sub, Some("notes.txt"));
            host.app().browser().select(0, 0);
            idle(&mut host);
            focus_view(&mut host, mode);
            let before = selected_names(&host);

            // `k` at row 0 enters the header; `l` steps right; `h` steps left; `j` returns to listing.
            tap_char(&mut host, "k");
            assert_eq!(focused_key(&mut host).as_deref(), Some(first));
            tap_char(&mut host, "l");
            assert_eq!(focused_key(&mut host).as_deref(), Some(second));
            tap_char(&mut host, "h");
            assert_eq!(focused_key(&mut host).as_deref(), Some(first));
            tap_char(&mut host, "j");
            assert_eq!(focused_key(&mut host).as_deref(), Some(mode));
            assert_eq!(selected_names(&host), before);
        },
    );
}

#[test]
fn hjkl_when_type_to_search_disabled_navigates_headers_in_columns() {
    assert_hjkl_header_nav(
        "columns",
        "columns-refresh-0",
        "columns-sort-direction-0",
        "hjkl_when_type_to_search_disabled_navigates_headers_in_columns",
    );
}

#[test]
fn hjkl_when_type_to_search_disabled_navigates_headers_in_icons() {
    assert_hjkl_header_nav(
        "icons",
        "icons-up",
        "icons-refresh",
        "hjkl_when_type_to_search_disabled_navigates_headers_in_icons",
    );
}

#[test]
fn hjkl_when_type_to_search_disabled_navigates_headers_in_list() {
    assert_hjkl_header_nav(
        "list",
        "list-up",
        "list-sort",
        "hjkl_when_type_to_search_disabled_navigates_headers_in_list",
    );
}

fn assert_tenxer_mode_header_behavior(mode: &'static str, name: &str) {
    hosted_with(
        MODULE,
        mode,
        "tenxer_mode = true\n".to_owned(),
        name,
        |mut host| {
            let folder = fixture();
            open_folder(&mut host, folder.path(), Some("readme.md"));
            host.app().browser().select(0, 0);
            idle(&mut host);
            focus_view(&mut host, mode);

            tap(&mut host, Key::Up);
            assert_eq!(focused_key(&mut host).as_deref(), Some(mode));
            tap_char(&mut host, "k");
            assert_eq!(focused_key(&mut host).as_deref(), Some(mode));

            // Focusing a top-bar button still runs tenxer_header shortcuts (`j` returns to listing).
            host.runtime().update(|_: &mut App, tx: &mut Tx| {
                tx.focus("header-sidebar-toggle", true);
            });
            idle(&mut host);
            assert_eq!(
                focused_key(&mut host).as_deref(),
                Some("header-sidebar-toggle")
            );
            tap_char(&mut host, "j");
            assert_eq!(focused_key(&mut host).as_deref(), Some(mode));
        },
    );
}

#[test]
fn tenxer_mode_keeps_arrows_in_listing_in_columns() {
    assert_tenxer_mode_header_behavior("columns", "tenxer_mode_keeps_arrows_in_listing_in_columns");
}

#[test]
fn tenxer_mode_keeps_arrows_in_listing_in_icons() {
    assert_tenxer_mode_header_behavior("icons", "tenxer_mode_keeps_arrows_in_listing_in_icons");
}

#[test]
fn tenxer_mode_keeps_arrows_in_listing_in_list() {
    assert_tenxer_mode_header_behavior("list", "tenxer_mode_keeps_arrows_in_listing_in_list");
}
