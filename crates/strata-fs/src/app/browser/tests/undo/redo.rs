// SPDX-License-Identifier: MIT

use super::*;

fn assert_stacks(undo: Option<UndoEntry>, redo: Option<UndoEntry>) {
    assert_eq!((pending_undo_entry(), pending_redo_entry()), (undo, redo));
}

#[test]
fn undo_redo_round_trips_partial_replays_and_failures() {
    // Trash undo -> redo updates identity across browsers; new operation clears redo.
    let (browser, other) = (operating_browser(), operating_browser());
    let events = observe_events(&browser);
    let report = loc("/fixture/report.txt");
    let (first, second) = (folder_identity(41, 1), folder_identity(42, 2));
    let set_id = |id| {
        TRASHED_IDENTITIES.with(|t| t.replace(HashMap::from([(report.clone(), id)])));
        UndoEntry::Trash {
            locations: vec![report.clone()],
            originals: HashMap::from([(report.clone(), id)]),
        }
    };
    let deleted = set_id(first);
    trash_report(&browser);
    assert!(browser.undo_last_trash());
    assert_stacks(None, Some(deleted));
    let (g, locs) = other.pending_redo_trash().expect("ok");
    forget_requests(&UNDO_COPY_REQUESTS);
    let redone = set_id(second);
    assert!(other.redo_trash(g, locs));
    TRASHED_IDENTITIES.with(|t| t.borrow_mut().clear());
    assert_stacks(Some(redone), None);
    assert_eq!(requests_in(&UNDO_COPY_REQUESTS), [vec![report.clone()]]);
    assert_eq!(
        location_changes(&events.borrow()),
        [
            LocationChange::Removed(report.clone(), Some(first)),
            LocationChange::Restored(report.clone(), None),
        ]
    );
    assert!(browser.undo_last_trash() && pending_redo_entry().is_some());
    browser.delete(vec![fixture_entry("/fixture/note.txt")], false);
    assert_stacks(Some(trash_undo(vec![loc("/fixture/note.txt")])), None);

    // Move undo -> redo uses NameMode::Keep then Fix; copy & rename round-trip.
    let events = observe_events(&browser);
    forget_requests(&UNDO_MOVE_NAMES);
    transfer_one(&browser, "/fixture/archive", "/fixture/report.txt", true);
    let rec = move_rec("/fixture/report.txt", "/fixture/archive/report.txt");
    assert!(undo_pending_move(&browser));
    let (g, recs) = browser.pending_redo_move().expect("ok");
    forget_requests(&UNDO_MOVE_REQUESTS);
    assert!(browser.redo_move(g, undo_move_items(recs)));
    assert_stacks(Some(UndoEntry::Move(vec![rec.clone()])), None);
    assert_eq!(
        location_changes(&events.borrow()),
        [
            relocated(&rec.original, &rec.current),
            relocated(&rec.current, &rec.original),
            relocated(&rec.original, &rec.current),
        ]
    );
    assert_eq!(
        requests_in(&UNDO_MOVE_NAMES),
        [NameMode::Keep, NameMode::Fix]
    );

    transfer_one(&browser, "/fixture/archive", "/fixture/report.txt", false);
    let copy = UndoEntry::Copy(vec![loc("/fixture/archive/report.txt")]);
    assert!(undo_pending_copy(&browser));
    let (g, locs) = browser.pending_redo_copy().expect("ok");
    assert!(browser.redo_copy(g, locs));
    assert_stacks(Some(copy), None);

    let ren = rename_undo_entry();
    push_pending_undo(ren.clone());
    assert!(undo_pending_rename(&browser));
    let (g, _, _) = browser.pending_redo_rename().expect("ok");
    forget_requests(&UNDO_RENAME_REQUESTS);
    assert!(browser.redo_rename(g));
    assert_stacks(Some(ren), None);
    assert_eq!(
        requests_in(&UNDO_RENAME_REQUESTS),
        [(loc("/fixture/original.txt"), loc("/fixture/renamed.txt"))]
    );

    // Move replay tracks replaced identity per step; partial copy undo redoes completed; failed undo offers no redo.
    let staged = |id| {
        UndoEntry::Move(vec![MoveRecord {
            replaced: id,
            ..rec.clone()
        }])
    };
    let (id1, id2, id3) = (
        folder_identity(41, 1),
        folder_identity(42, 2),
        folder_identity(43, 3),
    );
    let replay = |redo: bool, trashed: Option<(&Location, ItemIdentity)>, moved: &Location| {
        let claim = claim_replay(redo, None).expect("ok");
        let id = browser.begin_operation();
        browser.transfer_operation.set(Some(true));
        browser.replay_claim(redo).replace(Some(claim));
        let emit = browser.operation_callback(id, false, HashSet::new());
        if let Some((l, identity)) = trashed {
            emit(op_trashed(id, l.clone(), identity));
        }
        emit(op_pasted(id, vec![moved.clone()]));
    };
    reset_undo();
    push_pending_undo(staged(Some(id1)));
    replay(false, Some((&rec.original, id2)), &rec.current);
    assert_stacks(None, Some(staged(Some(id2))));
    replay(true, Some((&rec.current, id3)), &rec.original);
    assert_stacks(Some(staged(Some(id3))), None);
    replay(false, None, &rec.current);
    assert_stacks(None, Some(staged(None)));

    let (a, b) = (loc("/fixture/a.txt"), loc("/fixture/b.txt"));
    for (locs, deleted, exp_u, exp_r) in [
        (
            vec![a.clone(), b.clone()],
            vec![a.clone()],
            Some(UndoEntry::Copy(vec![b])),
            Some(UndoEntry::Copy(vec![a.clone()])),
        ),
        (
            vec![a.clone()],
            vec![a.clone()],
            None,
            Some(UndoEntry::Copy(vec![a])),
        ),
    ] {
        reset_undo();
        let (id, emit) = start_replay(&browser, UndoEntry::Copy(locs), OperationSetup::Plain);
        emit(OperationEvent::CompletedWithErrors {
            request_id: id,
            deleted_locations: deleted,
            retryable_locations: Vec::new(),
            has_non_retryable_failures: true,
            message: "e".into(),
            blocker: None,
        });
        assert_stacks(exp_u, exp_r);
    }
    for entry in [trash_undo(vec![report]), rename_undo_entry()] {
        let (id, emit) = start_replay(&browser, entry.clone(), OperationSetup::Plain);
        emit(op_failed(id, "e"));
        assert_stacks(Some(entry), None);
    }
}
