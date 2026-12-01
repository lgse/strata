// SPDX-License-Identifier: MIT

use super::*;

#[derive(Clone, Copy)]
enum LeftSelection<'a> {
    /// The cursor the folder's load placed on its first folder, `art`.
    LoadCursor,
    Cleared,
    Names(&'a [&'a str]),
}

struct ReturningSelection<'a> {
    case: &'a str,
    selected: LeftSelection<'a>,
    opens: Option<&'a str>,
    kept: &'a [&'a str],
}

const OPEN_PATH: &[&str] = &["/fx/docs", "/fx/docs/inner"];

fn returning_selections() -> [ReturningSelection<'static>; 6] {
    let case = |case, selected, opens, kept| ReturningSelection {
        case,
        selected,
        opens,
        kept,
    };
    [
        case(
            "load cursor on a folder",
            LeftSelection::LoadCursor,
            None,
            &[],
        ),
        case("empty selection", LeftSelection::Cleared, None, &[]),
        case(
            "open child still selected",
            LeftSelection::Names(&["docs"]),
            None,
            OPEN_PATH,
        ),
        case(
            "open child among several",
            LeftSelection::Names(&["docs", "pics"]),
            None,
            OPEN_PATH,
        ),
        case(
            "several without the open child",
            LeftSelection::Names(&["art", "pics"]),
            None,
            &[],
        ),
        case(
            "another folder selected",
            LeftSelection::Names(&["pics"]),
            Some("/fx/pics"),
            &[],
        ),
    ]
}

/// `/fx` with `docs` and its `inner` open as child columns and `/fx` active.
fn columns_with_open_child() -> (Rc<Browser>, Rc<FolderTree>) {
    let (browser, _, tree) = folder_browser(FolderTree::with(&[
        ("/fx", &["art", "docs", "pics"]),
        ("/fx/docs", &["inner"]),
    ]));
    let loaded = |depth: usize| {
        browser
            .column_snapshot(depth)
            .is_some_and(|snapshot| !snapshot.loading)
    };
    browser.navigate(Location::local("/fx"));
    pump_until(|| loaded(0));
    browser.show_child(0, Location::local("/fx/docs"));
    pump_until(|| loaded(1));
    browser.show_child(1, Location::local("/fx/docs/inner"));
    pump_until(|| loaded(2));
    browser.set_active_column(0);
    (browser, tree)
}

fn open_children(browser: &Browser) -> Vec<Location> {
    (1..)
        .map_while(|depth| browser.location_at(depth))
        .collect()
}

#[test]
fn returning_columns_reopen_only_the_child_the_selection_holds() {
    for ReturningSelection {
        case,
        selected,
        opens,
        kept,
    } in returning_selections()
    {
        let (browser, _) = columns_with_open_child();
        match selected {
            LeftSelection::LoadCursor => {
                assert!(browser.selection_is_load_cursor(), "{case}");
            }
            LeftSelection::Cleared => assert!(browser.clear_active_selection(), "{case}"),
            LeftSelection::Names(names) => {
                let names: Vec<String> = names.iter().map(|name| (*name).to_owned()).collect();
                assert!(browser.select_entries_by_name_at(0, &names), "{case}");
            }
        }
        let history = browser.back_locations().len();

        let reopened = browser.follow_selection_on_return(true);

        assert_eq!(
            reopened,
            opens.map(|path| (0, Location::local(path))),
            "{case}"
        );
        let kept: Vec<_> = kept.iter().map(|path| Location::local(*path)).collect();
        assert_eq!(open_children(&browser), kept, "{case}");
        assert_eq!(
            browser.active_depth(),
            Some(0),
            "{case}: the parent stays active"
        );
        assert_eq!(
            browser.back_locations().len(),
            history,
            "{case}: closing the stale child adds no history"
        );
    }
}

#[test]
fn returning_columns_leave_a_validating_navigation_alone() {
    let (browser, tree) = columns_with_open_child();
    assert!(browser.clear_active_selection());
    tree.hold_validation.set(true);
    let share = tree_location("smb://host/share");
    browser.navigate_location(share.clone(), true);
    assert!(browser.pending_navigation_generation().is_some());

    assert_eq!(browser.follow_selection_on_return(true), None);

    assert_eq!(
        open_children(&browser),
        OPEN_PATH
            .iter()
            .map(|path| Location::local(*path))
            .collect::<Vec<_>>(),
        "the stale child waits for the navigation"
    );
    tree.answer_validation(&share);
    assert_eq!(
        browser.active_location(),
        Some(share),
        "the validated navigation still opens"
    );
}

#[test]
fn returning_columns_wait_for_a_reloading_column_to_restore_its_selection() {
    let (browser, tree) = columns_with_open_child();
    assert!(browser.select_entries_by_name_at(0, &["docs".to_owned()]));
    tree.held.set(true);
    browser.reload_active();
    let loading = || {
        browser
            .column_snapshot(0)
            .is_some_and(|snapshot| snapshot.loading)
    };
    assert!(loading());

    assert_eq!(browser.follow_selection_on_return(true), None);

    tree.release();
    pump_until(|| !loading());
    let selected = browser.selected_positions(0);
    assert_eq!(
        selected
            .iter()
            .filter_map(|position| browser.entry_at(0, *position))
            .map(|entry| entry.location)
            .collect::<Vec<_>>(),
        vec![Location::local("/fx/docs")],
    );
    assert_eq!(
        open_children(&browser),
        OPEN_PATH
            .iter()
            .map(|path| Location::local(*path))
            .collect::<Vec<_>>(),
        "the selected child stays open through the reload"
    );
}

fn open_path() -> Vec<Location> {
    OPEN_PATH
        .iter()
        .map(|path| Location::local(*path))
        .collect()
}

fn wait_loaded(browser: &Browser, depth: usize) {
    pump_until(|| {
        browser
            .column_snapshot(depth)
            .is_some_and(|snapshot| !snapshot.loading)
    });
}

#[test]
fn unmirrored_unchanged_round_trip_preserves_an_open_child_column() {
    for (case, selected) in [
        ("other folder selected", LeftSelection::Names(&["art"])),
        ("load cursor on another folder", LeftSelection::LoadCursor),
        ("empty selection", LeftSelection::Cleared),
        (
            "multiple without the open child",
            LeftSelection::Names(&["art", "pics"]),
        ),
    ] {
        let (browser, _) = columns_with_open_child();
        match selected {
            LeftSelection::LoadCursor => assert!(browser.selection_is_load_cursor(), "{case}"),
            LeftSelection::Cleared => assert!(browser.clear_active_selection(), "{case}"),
            LeftSelection::Names(names) => {
                let names: Vec<String> = names.iter().map(|name| (*name).to_owned()).collect();
                assert!(browser.select_entries_by_name_at(0, &names), "{case}");
            }
        }
        let history = browser.back_locations().len();

        // Leaving Columns once covers Columns -> List -> Columns and Columns -> List -> Icons -> Columns.
        browser.leave_columns();
        let reopened = browser.follow_selection_on_return(false);

        assert_eq!(reopened, None, "{case}");
        assert_eq!(open_children(&browser), open_path(), "{case}");
        assert_eq!(browser.active_depth(), Some(0), "{case}");
        assert_eq!(browser.back_locations().len(), history, "{case}");
    }
}

#[test]
fn unmirrored_return_truncates_when_selection_or_location_changed_while_away() {
    enum AwayChange {
        DifferentFolder,
        Cleared,
        ChangedAndBack,
        NavigatedAway,
    }
    for (case, change) in [
        ("changed to another folder", AwayChange::DifferentFolder),
        ("cleared selection", AwayChange::Cleared),
        ("changed and restored selection", AwayChange::ChangedAndBack),
        ("navigated away", AwayChange::NavigatedAway),
    ] {
        let (browser, _) = columns_with_open_child();
        assert!(browser.select_entries_by_name_at(0, &["art".to_owned()]));
        browser.leave_columns();

        match change {
            AwayChange::DifferentFolder => {
                assert!(browser.select_entries_by_name_at(0, &["pics".to_owned()]));
            }
            AwayChange::Cleared => {
                assert!(browser.clear_active_selection());
            }
            AwayChange::ChangedAndBack => {
                assert!(browser.select_entries_by_name_at(0, &["pics".to_owned()]));
                assert!(browser.select_entries_by_name_at(0, &["art".to_owned()]));
            }
            AwayChange::NavigatedAway => {
                browser.navigate(Location::local("/fx/pics"));
                wait_loaded(&browser, 0);
            }
        }

        let reopened = browser.follow_selection_on_return(false);

        assert_eq!(reopened, None, "{case}");
        assert_eq!(open_children(&browser), Vec::<Location>::new(), "{case}");
    }
}

#[test]
fn unmirrored_return_truncates_when_the_open_child_left_the_listing() {
    for (case, replace_with_file) in [
        ("deleted from listing", false),
        ("replaced by a file", true),
    ] {
        let (browser, tree) = columns_with_open_child();
        assert!(browser.select_entries_by_name_at(0, &["art".to_owned()]));
        browser.leave_columns();

        if replace_with_file {
            let mut entries = tree
                .listings
                .borrow()
                .get(&Location::local("/fx"))
                .cloned()
                .unwrap_or_default();
            if let Some(docs) = entries
                .iter_mut()
                .find(|entry| entry.location == Location::local("/fx/docs"))
            {
                docs.kind = EntryKind::File;
            }
            tree.listings
                .borrow_mut()
                .insert(Location::local("/fx"), entries);
        } else {
            tree.list("/fx", &["art", "pics"]);
        }
        browser.reload_active();
        wait_loaded(&browser, 0);

        let reopened = browser.follow_selection_on_return(false);

        assert_eq!(reopened, None, "{case}");
        assert_eq!(open_children(&browser), Vec::<Location>::new(), "{case}");
        assert_eq!(browser.active_depth(), Some(0), "{case}");
    }
}

#[test]
fn unmirrored_return_preserves_a_relocated_open_child_column() {
    let (browser, tree) = columns_with_open_child();
    assert!(browser.select_entries_by_name_at(0, &["art".to_owned()]));
    browser.leave_columns();

    tree.list("/fx", &["art", "notes", "pics"]);
    tree.list("/fx/notes", &["inner"]);
    let moved = FileEntry {
        kind: EntryKind::Directory,
        ..super::location_input::listing_file(Location::local("/fx/notes"), "notes", false)
    };
    browser.publish_rename(&Location::local("/fx/docs"), moved);
    wait_loaded(&browser, 1);
    wait_loaded(&browser, 2);

    let reopened = browser.follow_selection_on_return(false);

    assert_eq!(reopened, None);
    assert_eq!(
        open_children(&browser),
        vec![
            Location::local("/fx/notes"),
            Location::local("/fx/notes/inner"),
        ]
    );
    assert_eq!(browser.active_depth(), Some(0));
}

#[test]
fn mirrored_return_still_follows_selection_after_leaving_columns_unchanged() {
    let (browser, _) = columns_with_open_child();
    assert!(browser.select_entries_by_name_at(0, &["art".to_owned()]));
    browser.leave_columns();

    let reopened = browser.follow_selection_on_return(true);

    assert_eq!(reopened, Some((0, Location::local("/fx/art"))));
    assert_eq!(open_children(&browser), Vec::<Location>::new());
    assert_eq!(browser.active_depth(), Some(0));
}
