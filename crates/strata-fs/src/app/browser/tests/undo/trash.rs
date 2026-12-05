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
