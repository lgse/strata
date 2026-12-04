// SPDX-License-Identifier: MIT

use super::*;

fn columns_with_open_child() -> (Rc<Browser>, Rc<FolderTree>) {
    let (browser, _, tree) = folder_browser(FolderTree::with(&[
        ("/fx", &["art", "docs", "pics"]),
        ("/fx/docs", &["inner"]),
    ]));
    browser.navigate(loc("/fx"));
    browser.show_child(0, loc("/fx/docs"));
    browser.show_child(1, loc("/fx/docs/inner"));
    browser.set_active_column(0);
    (browser, tree)
}

fn open_children(browser: &Browser) -> Vec<Location> {
    (1..).map_while(|d| browser.location_at(d)).collect()
}

#[test]
fn mirrored_and_unmirrored_return_behavior() {
    let open = [loc("/fx/docs"), loc("/fx/docs/inner")];

    // Mirrored return reopens only selected child and leaves pending validation/reload alone.
    for (names, opens, keeps) in [
        (&[][..], None, false),
        (&["docs", "pics"], None, true),
        (&["pics"], Some("/fx/pics"), false),
    ] {
        let (browser, _) = columns_with_open_child();
        if names.is_empty() {
            assert!(browser.clear_active_selection());
        } else {
            let owned: Vec<_> = names.iter().map(|s| (*s).to_owned()).collect();
            assert!(browser.select_entries_by_name_at(0, &owned));
        }
        let hist = browser.back_locations().len();
        assert_eq!(
            browser.follow_selection_on_return(true),
            opens.map(|p| (0, loc(p)))
        );
        assert_eq!(
            open_children(&browser),
            if keeps { open.as_slice() } else { &[] }
        );
        assert_eq!(browser.back_locations().len(), hist);
    }

    let (browser, tree) = columns_with_open_child();
    assert!(browser.clear_active_selection());
    tree.hold_validation.set(true);
    let share = uri("smb://host/share");
    browser.navigate_location(share.clone(), true);
    assert_eq!(browser.follow_selection_on_return(true), None);
    assert_eq!(open_children(&browser), open);
    tree.answer_validation(&share);
    assert_eq!(browser.active_location(), Some(share));

    let (browser, tree) = columns_with_open_child();
    assert!(browser.select_entries_by_name_at(0, &["docs".into()]));
    tree.held.set(true);
    browser.reload_active();
    assert_eq!(browser.follow_selection_on_return(true), None);
    tree.release();
    wait_loaded(&browser, 0);
    assert_eq!(open_children(&browser), open);

    // Unmirrored return preserves unchanged or relocated open child, truncates on selection/location/removal changes.
    let (browser, _) = columns_with_open_child();
    assert!(browser.select_entries_by_name_at(0, &["art".into()]));
    browser.leave_columns();
    assert_eq!(browser.follow_selection_on_return(false), None);
    assert_eq!(open_children(&browser), open);

    for case in ["changed", "navigated", "removed"] {
        let (browser, tree) = columns_with_open_child();
        assert!(browser.select_entries_by_name_at(0, &["art".into()]));
        browser.leave_columns();
        match case {
            "changed" => assert!(browser.clear_active_selection()),
            "navigated" => {
                browser.navigate(loc("/fx/pics"));
                wait_loaded(&browser, 0);
            }
            _ => {
                tree.list("/fx", &["art", "pics"]);
                browser.reload_active();
                wait_loaded(&browser, 0);
            }
        }
        assert_eq!(browser.follow_selection_on_return(false), None, "{case}");
        assert!(open_children(&browser).is_empty(), "{case}");
    }

    let (browser, tree) = columns_with_open_child();
    assert!(browser.select_entries_by_name_at(0, &["art".into()]));
    browser.leave_columns();
    tree.list("/fx", &["art", "notes", "pics"]);
    tree.list("/fx/notes", &["inner"]);
    browser.publish_rename(&loc("/fx/docs"), directory_entry("/fx/notes"));
    assert_eq!(browser.follow_selection_on_return(false), None);
    assert_eq!(
        open_children(&browser),
        [loc("/fx/notes"), loc("/fx/notes/inner")]
    );
}
