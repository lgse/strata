// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn filesystem_notifications_splice_without_focus_and_fall_back_on_rescan() {
    let notify = Rc::new(RefCell::new(None::<WatchCallback>));
    let browser = Browser::new(Rc::new(WatchingFileSource {
        notify: notify.clone(),
    }));
    let events = observe_events(&browser);
    browser.navigate(loc("/fixture"));
    browser.move_selection(1);
    events.borrow_mut().clear();

    let cb = notify.borrow().clone().expect("ok");
    cb(DirectoryChange::Upsert(FileEntry {
        size: MetadataValue::Known(4),
        modified_unix_seconds: MetadataValue::Known(1),
        ..fixture_entry("/fixture/added")
    }));
    assert!(
        has_ev!(events, BrowserEvent::EntriesSpliced { depth: 0, splices, .. } if splices.len() == 1 && splices[0].entries.len() == 1)
    );
    assert!(!has_ev!(
        events,
        BrowserEvent::FocusChanged { .. }
            | BrowserEvent::SelectionSetChanged { .. }
            | BrowserEvent::ColumnReloaded { .. }
    ));
    events.borrow_mut().clear();
    cb(DirectoryChange::Rescan);
    assert!(has_ev!(events, BrowserEvent::ColumnReloaded { depth: 0 }));

    // Background removal in parent column & upsert in active column never request focus or reset selection.
    let browser = Browser::new(Rc::new(FakeFileSource));
    let parent = loc("/fixture");
    browser.navigate(parent.clone());
    browser.handle_directory_change(0, &parent, DirectoryChange::Upsert(batch_entry("moved")));
    browser.preview(0, 0);
    let events = observe_events(&browser);
    browser.handle_directory_change(0, &parent, DirectoryChange::Remove(loc("/fixture/moved")));
    assert_eq!(
        (
            browser.active_depth(),
            browser.column_snapshot(0).expect("ok").selected_positions
        ),
        (Some(1), vec![0])
    );
    assert!(has_ev!(
        events,
        BrowserEvent::EntriesSpliced { depth: 0, .. }
    ));
    assert!(!has_ev!(
        events,
        BrowserEvent::SelectionSetChanged { .. } | BrowserEvent::FocusChanged { .. }
    ));

    browser.set_active_column(0);
    events.borrow_mut().clear();
    browser.handle_directory_change(0, &parent, DirectoryChange::Upsert(batch_entry("beta")));
    assert!(has_ev!(
        events,
        BrowserEvent::EntriesSpliced { depth: 0, .. }
    ));
    assert!(!has_ev!(
        events,
        BrowserEvent::SelectionSetChanged { .. } | BrowserEvent::FocusChanged { .. }
    ));
}
