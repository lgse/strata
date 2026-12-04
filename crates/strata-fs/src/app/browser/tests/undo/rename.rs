// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn rename_undo_recording_lifo_failure_metadata_and_unlisted_relocation() {
    let browser = operating_browser();
    let entry = fixture_entry("/fixture/original.txt");

    browser.rename(entry.clone(), "renamed.txt".into());
    assert_eq!(pending_undo_entry(), Some(rename_undo_entry()));

    let prev = trash_undo(vec![loc("/fixture/previous.txt")]);
    push_pending_undo(prev.clone());
    assert!(browser.rename(entry.clone(), "bad/name".into()).is_none());
    for outcome in [
        ForwardRenameOutcome::Failed,
        ForwardRenameOutcome::Cancelled,
    ] {
        FORWARD_RENAME_OUTCOME.with(|o| o.set(Some(outcome)));
        browser.rename(entry.clone(), "renamed.txt".into());
        assert_eq!(pending_undo_entry(), Some(prev.clone()));
    }

    // Stale generation rejected; mixed LIFO stack unwinds in order; failed/cancelled undo stays retryable.
    push_pending_undo(rename_undo_entry());
    let (stale, _, _) = browser.pending_undo_rename().expect("ok");
    push_pending_undo(trash_undo(vec![loc("/fixture/newer.txt")]));
    assert!(!browser.undo_rename(stale));

    reset_undo();
    forget_requests(&UNDO_RENAME_REQUESTS);
    browser.delete(vec![fixture_entry("/fixture/trashed.txt")], false);
    transfer_one(&browser, "/fixture/archive", "/fixture/moved.txt", true);
    transfer_one(&browser, "/fixture/archive", "/fixture/copied.txt", false);
    browser.rename(entry, "renamed.txt".into());
    assert!(
        undo_pending_rename(&browser)
            && undo_pending_copy(&browser)
            && undo_pending_move(&browser)
            && browser.undo_last_trash()
    );
    assert_eq!(
        requests_in(&UNDO_RENAME_REQUESTS),
        [(loc("/fixture/renamed.txt"), loc("/fixture/original.txt"))]
    );
    assert_eq!(pending_undo_entry(), None);

    for cancel in [false, true] {
        let exp = rename_undo_entry();
        let (id, emit) = start_replay(&browser, exp.clone(), OperationSetup::Plain);
        emit(if cancel {
            op_cancelled(id)
        } else {
            op_failed(id, "occupied")
        });
        assert_eq!(pending_undo_entry(), Some(exp));
    }

    // Rename undo preserves updated current metadata, and avoids stale splice when unlisted after refresh.
    for refresh_before_undo in [false, true] {
        let browser = Browser::new(Rc::new(WatchingFileSource {
            notify: Rc::default(),
        }));
        browser.set_operation_provider(Rc::new(ImmediateOperationProvider));
        let parent = loc("/fixture");
        browser.navigate(parent.clone());
        let orig = directory_entry("/fixture/original");
        let cur = loc("/fixture/renamed");
        browser.handle_directory_change(0, &parent, DirectoryChange::Upsert(orig.clone()));
        browser.descend(0, orig.location.clone());
        browser.rename(orig.clone(), "renamed".into());
        let mut updated = browser.entry_at_location(&cur).expect("ok");
        updated.size = MetadataValue::Known(99);
        updated.modified_unix_seconds = MetadataValue::Known(2);
        updated.mode = MetadataValue::Known(0o640);
        browser.handle_directory_change(0, &parent, DirectoryChange::Upsert(updated));
        if refresh_before_undo {
            browser.refresh_column(0);
        }
        let events = observe_events(&browser);
        assert!(undo_pending_rename(&browser));
        if refresh_before_undo {
            assert!(browser.entry_at_location(&orig.location).is_none());
            assert_eq!(browser.location_at(1), Some(orig.location));
            assert!(!has_ev!(events, BrowserEvent::EntriesSpliced { .. }));
        } else {
            let r = browser.entry_at_location(&orig.location).expect("ok");
            assert_eq!(r.size, MetadataValue::Known(99));
            assert_eq!(r.modified_unix_seconds, MetadataValue::Known(2));
            assert_eq!(r.mode, MetadataValue::Known(0o640));
        }
    }
}
