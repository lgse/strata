// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn copy_undo_records_actual_destinations_preserves_prior_stack_and_handles_partial_cancels() {
    let browser = operating_browser();
    let trashed = trash_report(&browser);

    for (dest, pasted_at) in [
        (loc("/fixture/archive"), loc("/fixture/note.txt")),
        (uri("admin:///srv/a"), uri("admin:///srv/a/n.txt")),
    ] {
        let (id, emit) = start_operation(&browser, OperationSetup::Copy(dest));
        emit(op_pasted(id, vec![pasted_at]));
        assert_eq!(
            pending_undo_entry(),
            Some(trash_undo(vec![trashed.clone()]))
        );
    }

    forget_requests(&UNDO_COPY_REQUESTS);
    transfer_one(&browser, "/fixture/archive", "/fixture/note.txt", false);
    assert!(!browser.undo_last_trash() && undo_pending_copy(&browser));
    assert_eq!(
        requests_in(&UNDO_COPY_REQUESTS),
        [vec![loc("/fixture/archive/note.txt")]]
    );
    assert_eq!(pending_undo_entry(), Some(trash_undo(vec![trashed])));
    assert!(browser.undo_last_trash() && pending_undo_entry().is_none());

    forget_requests(&UNDO_COPY_REQUESTS);
    let (generated, replaced) = (
        loc("/fixture/report (1).txt"),
        loc("/fixture/archive/note.txt"),
    );
    let (id, emit) = start_operation(&browser, OperationSetup::Copy(loc("/fixture")));
    emit(op_progress(id, 1, Some(generated.clone())));
    emit(op_progress(id, 2, Some(replaced.clone())));
    emit(op_pasted(
        id,
        vec![loc("/fixture/report.txt"), loc("/fixture/note.txt")],
    ));
    assert!(undo_pending_copy(&browser));
    assert_eq!(
        requests_in(&UNDO_COPY_REQUESTS),
        [vec![generated, replaced]]
    );

    let (first, second) = (loc("/fixture/archive/a.txt"), loc("/fixture/archive/b.txt"));
    let (id, emit) = start_operation(&browser, OperationSetup::Copy(loc("/fixture/archive")));
    emit(op_progress(id, 1, Some(first.clone())));
    emit(OperationEvent::Cancelled {
        request_id: id,
        result: CancelledOperation {
            completed: vec![loc("/fixture/a.txt")],
            not_attempted: vec![loc("/fixture/b.txt")],
            ..Default::default()
        },
    });
    assert_eq!(
        pending_undo_entry(),
        Some(UndoEntry::Copy(vec![first.clone()]))
    );
    fail_replay_after(UndoEntry::Copy(vec![first.clone(), second.clone()]), &first);
    assert_eq!(pending_undo_entry(), Some(UndoEntry::Copy(vec![second])));
}

#[test]
fn copy_undo_keeps_recorded_order_of_the_destinations_still_present() {
    use crate::app::browser::undo::{push_pending_undo, retain_replay_locations};

    let browser = operating_browser();
    let recorded = ["a", "b", "c", "d"].map(|name| loc(&format!("/fixture/dest/{name}.txt")));
    push_pending_undo(UndoEntry::Copy(recorded.to_vec()));
    let (generation, _) = browser.pending_undo_copy().expect("ok");

    let present = [
        recorded[3].clone(),
        loc("/fixture/dest/unrecorded.txt"),
        recorded[1].clone(),
    ];
    retain_replay_locations(false, generation, &present);

    assert_eq!(
        pending_undo_entry(),
        Some(UndoEntry::Copy(vec![
            recorded[1].clone(),
            recorded[3].clone()
        ]))
    );
}
