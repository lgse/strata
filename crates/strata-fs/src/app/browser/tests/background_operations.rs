// SPDX-License-Identifier: MIT

use super::*;
use crate::services::{PlacedSnapshot, RenameCause, RenamedItem, TransferReport};
use crate::test_support::operations::{HeldOperations, entry, operation_event};

fn held_browser() -> (Rc<Browser>, Rc<HeldOperations>) {
    let browser = Browser::new(Rc::new(FakeFileSource));
    let ops = Rc::new(HeldOperations::default());
    browser.set_operation_provider(ops.clone());
    (browser, ops)
}

fn copy(browser: &Rc<Browser>, name: &str) -> OperationRequestId {
    browser.transfer(
        loc("/fixture/destination"),
        vec![paste_item(loc(&format!("/fixture/{name}")))],
        false,
        false,
    );
    browser.last_started_operation().expect("ok")
}

fn complete_copy(ops: &HeldOperations, id: OperationRequestId, created: Location) {
    ops.emit(id, op_progress(id, 1, Some(created.clone())));
    ops.emit(id, op_pasted(id, vec![created]));
}

fn renamed(name: &str) -> TransferReport {
    TransferReport {
        renamed: vec![RenamedItem {
            requested: loc(&format!("/fixture/destination/folder/{name}")),
            saved_as: loc(&format!("/fixture/destination/folder/{name} (1)")),
            cause: RenameCause::Alias,
        }],
        ..Default::default()
    }
}

fn reported(events: &[BrowserEvent]) -> Vec<(usize, &TransferReport)> {
    events
        .iter()
        .enumerate()
        .filter_map(|(i, e)| match operation_event(e) {
            BrowserEvent::ItemsReported { report }
            | BrowserEvent::OperationFailed { report, .. }
            | BrowserEvent::OperationCancelled { report, .. }
            | BrowserEvent::OperationCompletedWithErrors { report, .. }
                if !report.is_empty() =>
            {
                Some((i, report))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn parked_operations_cancellation_foreground_isolation_and_undo_preservation() {
    // 1. Cancellation before handle installation works; background completion keeps foreground alive.
    let (browser, ops) = held_browser();
    let weak = Rc::downgrade(&browser);
    ops.before_return.replace(Some(Rc::new(move |id| {
        let b = weak.upgrade().expect("ok");
        assert!(b.background_file_operation(id));
        b.cancel_operation(id);
    })));
    copy(&browser, "input.txt");
    let id = browser.last_started_operation().expect("ok");
    assert!(ops.cancelled(id));
    ops.before_return.take();
    copy(&browser, "next.txt");
    assert_eq!(browser.last_started_operation(), Some(id));
    ops.emit(id, op_cancelled(id));
    assert!(!browser.has_background_operations());

    let (browser, ops) = held_browser();
    let first = copy(&browser, "first.txt");
    assert!(browser.background_file_operation(first));
    let second = copy(&browser, "second.txt");
    let events = observe_events(&browser);
    complete_copy(&ops, first, loc("/fixture/destination/first.txt"));
    assert!(browser.is_current_operation(second) && !ops.cancelled(second));
    let count = events.borrow().len();
    ops.emit(first, op_failed(first, "Late"));
    assert_eq!(events.borrow().len(), count);
    ops.emit(second, op_failed(second, "Foreground"));
    assert!(
        has_ev!(events, BrowserEvent::OperationFailed { message, .. } if message == "Foreground")
    );

    // 2. Background copies preserve partial redo/undo claims, survive MAX_UNDO_HISTORY pressure, and keep grouped undo.
    reset_undo();
    let (browser, ops) = held_browser();
    let bg = copy(&browser, "bg.txt");
    assert!(browser.background_file_operation(bg));
    let recs = vec![
        move_rec("/fixture/a.txt", "/fixture/moved/a.txt"),
        move_rec("/fixture/b.txt", "/fixture/moved/b.txt"),
    ];
    push_pending_redo(UndoEntry::Move(recs.clone()));
    let (gen_id, replay) = claim_replay(true, None).expect("ok");
    let fg = browser.begin_operation();
    browser.transfer_operation.set(Some(true));
    browser.redo_claim.replace(Some((gen_id, replay)));
    let finish = browser.operation_callback(fg, false, HashSet::new());
    complete_copy(&ops, bg, loc("/fixture/destination/bg.txt"));
    finish(OperationEvent::Cancelled {
        request_id: fg,
        result: CancelledOperation {
            completed: vec![recs[0].original.clone()],
            not_attempted: vec![recs[1].original.clone()],
            ..Default::default()
        },
    });
    assert_eq!(
        pending_undo_entry(),
        Some(UndoEntry::Move(vec![recs[0].clone()]))
    );
    assert_eq!(
        pending_redo_entry(),
        Some(UndoEntry::Move(vec![recs[1].clone()]))
    );

    reset_undo();
    let (done, rest) = (loc("/fixture/a.txt"), loc("/fixture/b.txt"));
    push_pending_undo(UndoEntry::Copy(vec![done.clone(), rest.clone()]));
    let (gen_id, _) = claim_pending_undo(None).expect("ok");
    mark_replay_item_completed(false, gen_id, &done);
    for i in 0..=MAX_UNDO_HISTORY {
        let id = copy(&browser, &format!("bg-{i}.txt"));
        assert!(browser.background_file_operation(id));
        complete_copy(&ops, id, loc(&format!("/fixture/destination/bg-{i}.txt")));
    }
    assert_eq!(
        completed_replay_items(false, gen_id),
        Some(UndoEntry::Copy(vec![done]))
    );
    finish_undo(gen_id, false);
    PENDING_UNDO.with(|p| {
        let kept = UndoEntry::Copy(vec![rest.clone()]);
        assert!(
            p.borrow()
                .history
                .iter()
                .any(|e| e.generation == gen_id && e.entry == kept && !e.claimed)
        );
    });

    for before in [true, false] {
        reset_undo();
        let id = copy(&browser, "bg.txt");
        assert!(browser.background_file_operation(id));
        let folder = loc("/fixture/group");
        push_pending_undo(UndoEntry::Copy(vec![folder.clone()]));
        if before {
            browser.expect_group_folder(folder.clone());
        }
        complete_copy(&ops, id, loc("/fixture/destination/bg.txt"));
        if !before {
            browser.expect_group_folder(folder.clone());
        }
        let recs = vec![move_rec("/fixture/input.txt", "/fixture/group/input.txt")];
        push_pending_undo(UndoEntry::Move(recs.clone()));
        assert_eq!(
            pending_undo_entry(),
            Some(UndoEntry::Group {
                folder,
                records: recs
            })
        );
    }
}

#[test]
fn parked_deletions_transfer_reports_and_background_merge_undo() {
    // 1. Parked deletions respect permanent flag & flush only their own deferred changes.
    for permanent in [false, true] {
        reset_undo();
        let (browser, ops) = held_browser();
        let deleted = loc("/fixture/deleted.txt");
        browser.delete(vec![entry(deleted.clone())], permanent);
        let id = browser.last_started_operation().expect("ok");
        assert!(browser.background_file_operation(id));
        let fg = copy(&browser, "other.txt");
        let events = observe_events(&browser);
        let trashed = (!permanent).then(|| folder_identity(7, 1));
        if let Some(identity) = trashed {
            ops.emit(id, op_trashed(id, deleted.clone(), identity));
        }
        ops.emit(id, op_deleted(id, vec![deleted.clone()]));
        assert!(browser.is_current_operation(fg));
        assert_eq!(
            location_changes(&events.borrow()),
            [LocationChange::Removed(deleted.clone(), trashed)]
        );
        let exp = trashed.map(|i| UndoEntry::Trash {
            locations: vec![deleted.clone()],
            originals: HashMap::from([(deleted, i)]),
        });
        assert_eq!(pending_undo_entry(), exp);
    }

    let (browser, ops) = held_browser();
    let watched = loc("/fixture");
    let (removed, remaining) = (batch_entry("removed"), batch_entry("remaining"));
    {
        let mut s = browser.state.borrow_mut();
        s.navigate(watched.clone(), RequestId(1));
        let _ = s.apply_batch(RequestId(1), vec![removed.clone(), remaining.clone()]);
        let _ = s.finish(RequestId(1), false, None, None);
    }
    browser.delete(vec![removed.clone()], false);
    let bg = browser.last_started_operation().expect("ok");
    browser.handle_directory_change(
        0,
        &watched,
        DirectoryChange::Remove(removed.location.clone()),
    );
    assert!(browser.background_file_operation(bg));
    assert_eq!(browser.column_snapshot(0).expect("ok").count, 1);
    browser.delete(vec![remaining.clone()], false);
    let fg = browser.last_started_operation().expect("ok");
    browser.handle_directory_change(
        0,
        &watched,
        DirectoryChange::Remove(remaining.location.clone()),
    );
    ops.emit(bg, op_deleted(bg, vec![removed.location]));
    assert_eq!(browser.column_snapshot(0).expect("ok").count, 1);
    ops.emit(fg, op_deleted(fg, vec![remaining.location]));
    assert_eq!(browser.column_snapshot(0).expect("ok").count, 0);

    // 2. Transfer reports coalesce and publish once after end (inline on error, after TransferCompleted on paste).
    type End = fn(OperationRequestId) -> OperationEvent;
    let cases: [(bool, End, bool); 2] = [
        (false, |id| op_pasted(id, Vec::new()), false),
        (true, |id| op_failed(id, "F"), true),
    ];
    for (bg, terminal, carries) in cases {
        let (browser, ops) = held_browser();
        let events = observe_events(&browser);
        let id = copy(&browser, "folder");
        let emit_rep = |report| {
            ops.emit(
                id,
                OperationEvent::ItemsReported {
                    request_id: id,
                    report,
                },
            )
        };
        emit_rep(renamed("Makefile"));
        if bg {
            assert!(browser.background_file_operation(id));
        }
        emit_rep(renamed("README"));
        let mut again = renamed("README (1)");
        again.renamed[0].saved_as = loc("/fixture/destination/folder/README (2)");
        again.renamed[0].cause = RenameCause::Taken;
        emit_rep(again.clone());
        assert!(reported(&events.borrow()).is_empty());
        ops.emit(id, terminal(id));
        let ev = events.borrow();
        let mut exp = renamed("Makefile");
        let mut rm = renamed("README");
        rm.renamed[0].saved_as = again.renamed[0].saved_as.clone();
        exp.extend(rm);
        let reps = reported(&ev);
        assert_eq!(reps.iter().map(|(_, r)| *r).collect::<Vec<_>>(), [&exp]);
        let ended = ev.iter().position(|e| {
            matches!(
                operation_event(e),
                BrowserEvent::TransferCompleted | BrowserEvent::OperationFailed { .. }
            )
        });
        assert!(if carries {
            ended.is_none() || ended == Some(reps[0].0)
        } else {
            ended < Some(reps[0].0)
        });
    }

    // 3. Background merge records placed snapshots, originals, and saved-as renames for undo.
    reset_undo();
    let (browser, ops) = held_browser();
    let id = copy(&browser, "folder");
    let (created, r_src, r_dst, over) = (
        loc("/fixture/destination/folder/new.txt"),
        loc("/fixture/destination/folder/makefile"),
        loc("/fixture/destination/folder/makefile (1)"),
        loc("/fixture/destination/folder/notes.txt"),
    );
    let placed = HashMap::from([
        (created.clone(), PlacedSnapshot::new(())),
        (over.clone(), PlacedSnapshot::new(())),
    ]);
    let orig = folder_identity(7, 1);
    assert!(browser.background_file_operation(id));
    ops.emit(id, op_trashed(id, over.clone(), orig));
    let merge = |created, overwritten, placed| OperationEvent::Merged {
        request_id: id,
        source: loc("/fixture/folder"),
        created,
        overwritten,
        placed,
    };
    ops.emit(
        id,
        merge(
            vec![created.clone(), r_src],
            vec![over.clone()],
            HashMap::new(),
        ),
    );
    ops.emit(id, merge(Vec::new(), Vec::new(), placed.clone()));
    ops.emit(
        id,
        OperationEvent::ItemsReported {
            request_id: id,
            report: renamed("makefile"),
        },
    );
    ops.emit(id, op_pasted(id, Vec::new()));
    assert_eq!(
        pending_undo_entry(),
        Some(UndoEntry::Merge {
            created: vec![created, r_dst],
            overwritten: vec![over.clone()],
            originals: HashMap::from([(over, orig)]),
            placed,
        })
    );
}
