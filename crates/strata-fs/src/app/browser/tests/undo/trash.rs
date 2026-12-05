// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn trash_undo_lifecycle_cross_browser_history_cap_permanent_delete_and_retry() {
    let (browser, other) = (operating_browser(), operating_browser());

    // Pending trash undo reports locations until claimed, can be undone from another browser once, and survives permanent delete.
    let trashed = trash_report(&browser);
    browser.delete(vec![fixture_entry("/fixture/draft.txt")], true);
    assert_eq!(browser.pending_undo_trash(), Some(vec![trashed]));
    assert!(other.undo_last_trash() && !browser.undo_last_trash());
    assert_eq!(browser.pending_undo_trash(), None);

    // History cap drops oldest entry once full.
    let numbered = |i| trash_undo(vec![loc(&format!("/fixture/{i}.txt"))]);
    for i in 0..=MAX_UNDO_HISTORY {
        push_pending_undo(numbered(i));
    }
    assert_eq!(
        PENDING_UNDO.with(|p| p.borrow().history.len()),
        MAX_UNDO_HISTORY
    );
    assert_eq!(pending_undo_entry(), Some(numbered(MAX_UNDO_HISTORY)));

    // Partial/failed trash undo keeps remaining items retryable.
    let (first, second) = (loc("/fixture/first.txt"), loc("/fixture/second.txt"));
    fail_replay_after(trash_undo(vec![first.clone(), second.clone()]), &first);
    assert_eq!(pending_undo_entry(), Some(trash_undo(vec![second.clone()])));
    let (generation, retry) = claim_pending_undo(None).expect("ok");
    assert_eq!(retry, trash_undo(vec![second]));
    finish_undo(generation, true);
}

#[test]
fn partial_trash_undo_reselects_only_restored_siblings_without_following_navigation() {
    let folder = Location::local("/fixture");
    let here = Location::local("/fixture/a.txt");
    let failed = Location::local("/fixture/b.txt");
    let elsewhere = Location::local("/other/c.txt");
    for leave_and_return in [false, true] {
        let browser = operating_browser();
        browser.navigate(folder.clone());
        let events = Rc::new(RefCell::new(Vec::new()));
        let log = events.clone();
        browser.observe(move |e| log.borrow_mut().push(e.clone()));
        let (request_id, emit) = start_replay(
            &browser,
            trash_undo(vec![here.clone(), failed.clone(), elsewhere.clone()]),
            OperationSetup::Restoration,
        );
        if leave_and_return {
            browser.navigate(Location::local("/other"));
            browser.navigate(folder.clone());
        }
        emit(OperationEvent::RestoreCompletedWithErrors {
            request_id,
            restored_locations: Vec::new(),
            restored: vec![here.clone(), elsewhere.clone()],
            message: "one restore failed".into(),
        });
        let events = events.borrow();
        let selection = events.iter().find_map(|event| match event {
            BrowserEvent::RestorationFinished { reselect, .. } => Some(reselect.as_slice()),
            _ => None,
        });
        let expected = if leave_and_return {
            &[][..]
        } else {
            std::slice::from_ref(&here)
        };
        assert_eq!(selection, Some(expected));
    }
}
