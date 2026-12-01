// SPDX-License-Identifier: MIT

use super::*;
use crate::services::{RenameCause, RenamedItem, TransferReport};

fn ren(req: &str, saved: &str, cause: RenameCause) -> RenamedItem {
    RenamedItem {
        requested: loc(&format!("/fixture/archive/folder/{req}")),
        saved_as: loc(&format!("/fixture/archive/folder/{saved}")),
        cause,
    }
}

fn ren_ev(request_id: OperationRequestId, renamed: Vec<RenamedItem>) -> OperationEvent {
    OperationEvent::ItemsReported {
        request_id,
        report: TransferReport {
            renamed,
            ..Default::default()
        },
    }
}

fn assert_merge_reverts(browser: &Rc<Browser>, placed: HashMap<Location, PlacedSnapshot>) {
    let (g, c, o) = browser.pending_undo_merge().expect("ok");
    assert!(browser.undo_merge(g, c.clone(), o.clone()));
    assert_eq!(
        requests_in(&UNDO_MERGE_REQUESTS),
        [(c, o, HashMap::new(), placed)]
    );
}

#[test]
fn merge_undo_recording_renames_mixed_pastes_cancellation_partial_and_kept_items() {
    let browser = operating_browser();
    forget_requests(&UNDO_MERGE_REQUESTS);
    let src = loc("/fixture/folder");
    let (created, over) = (
        loc("/fixture/archive/folder/in.txt"),
        loc("/fixture/archive/folder/sh.txt"),
    );
    let placed = placed_at(&[&created, &over]);
    let placed_ev = |id, source: &Location, overwritten, placed| OperationEvent::Merged {
        request_id: id,
        source: source.clone(),
        created: Vec::new(),
        overwritten,
        placed,
    };
    let (id, emit) = start_operation(&browser, OperationSetup::Copy(loc("/fixture/archive")));
    emit(merged(id, &src, vec![created.clone()], vec![over.clone()]));
    emit(placed_ev(id, &src, Vec::new(), placed.clone()));
    emit(op_pasted(id, vec![src.clone()]));
    assert_eq!(
        pending_undo_entry(),
        Some(merge_undo(
            vec![created],
            vec![over.clone()],
            placed.clone()
        ))
    );
    assert_merge_reverts(&browser, placed);
    assert_eq!(pending_undo_entry(), None);

    // Saved-as and chained Invalid+Alias renames (in either order) undo under final name.
    let fixed = ren("a:b", "a_b", RenameCause::Invalid);
    let alias = ren("a_b", "a_b (1)", RenameCause::Alias);
    for order in [
        vec![fixed.clone(), alias.clone()],
        vec![alias, fixed.clone()],
    ] {
        let browser = operating_browser();
        let shown = Rc::new(RefCell::new(Vec::new()));
        let obs = shown.clone();
        browser.observe(move |e| {
            if let BrowserEvent::ItemsReported { report } = e {
                obs.borrow_mut().push(report.clone());
            }
        });
        let (id, emit) = start_operation(&browser, OperationSetup::Copy(loc("/fixture/archive")));
        emit(merged(id, &src, vec![fixed.saved_as.clone()], Vec::new()));
        emit(ren_ev(id, order));
        emit(op_pasted(id, vec![src.clone()]));
        assert_eq!(
            pending_undo_entry(),
            Some(merge_undo(
                vec![loc("/fixture/archive/folder/a_b (1)")],
                Vec::new(),
                HashMap::new()
            ))
        );
        assert_eq!(
            *shown.borrow(),
            [TransferReport {
                renamed: vec![ren("a:b", "a_b (1)", RenameCause::Invalid)],
                ..Default::default()
            }]
        );
    }

    // Mixed plain copy + merge produces one merge undo; replaced single copy uses merge undo.
    let (copied, report) = (
        loc("/fixture/archive/report.txt"),
        loc("/fixture/report.txt"),
    );
    let placed = placed_at(&[&copied]);
    let (id, emit) = start_operation(&browser, OperationSetup::Copy(loc("/fixture/archive")));
    emit(op_progress(id, 1, Some(copied.clone())));
    emit(placed_ev(id, &report, Vec::new(), placed.clone()));
    emit(merged(
        id,
        &src,
        vec![loc("/fixture/archive/folder/in.txt")],
        vec![over.clone()],
    ));
    emit(op_pasted(id, vec![report.clone(), src.clone()]));
    assert_eq!(
        pending_undo_entry(),
        Some(merge_undo(
            vec![copied.clone(), loc("/fixture/archive/folder/in.txt")],
            vec![over.clone()],
            placed.clone()
        ))
    );

    forget_requests(&UNDO_MERGE_REQUESTS);
    let (id, emit) = start_operation(&browser, OperationSetup::Copy(loc("/fixture/archive")));
    emit(op_progress(id, 1, Some(copied.clone())));
    emit(placed_ev(id, &report, vec![copied.clone()], placed.clone()));
    emit(op_pasted(id, vec![report]));
    assert_eq!(
        pending_undo_entry(),
        Some(merge_undo(Vec::new(), vec![copied], placed.clone()))
    );
    assert_merge_reverts(&browser, placed);

    // Cancelled merge records staged originals; partial replay preserves un-reverted originals/placed; retried keeps created.
    let (id, emit) = start_operation(&browser, OperationSetup::Copy(loc("/fixture/archive")));
    emit(merged(id, &src, Vec::new(), vec![over.clone()]));
    emit(OperationEvent::Cancelled {
        request_id: id,
        result: CancelledOperation {
            failed: vec![src],
            not_attempted: vec![loc("/fixture/second")],
            ..Default::default()
        },
    });
    assert_eq!(
        pending_undo_entry(),
        Some(merge_undo(Vec::new(), vec![over], HashMap::new()))
    );

    let (first, second) = (loc("/fixture/archive/a.txt"), loc("/fixture/archive/b.txt"));
    let orig = HashMap::from([(second.clone(), folder_identity(42, 1))]);
    let placed = placed_at(&[&second]);
    fail_replay_after(
        UndoEntry::Merge {
            created: vec![first.clone()],
            overwritten: vec![second.clone()],
            originals: orig.clone(),
            placed: placed.clone(),
        },
        &first,
    );
    assert_eq!(
        pending_undo_entry(),
        Some(UndoEntry::Merge {
            created: Vec::new(),
            overwritten: vec![second],
            originals: orig,
            placed
        })
    );

    let created = loc("/fixture/archive/c.txt");
    let entry = merge_undo(vec![created.clone()], Vec::new(), placed_at(&[&created]));
    push_pending_undo(entry.clone());
    let (g, _) = claim_pending_undo(None).expect("ok");
    retain_replay_merge_items(false, g, &[created], &[]);
    finish_undo(g, false);
    assert_eq!(pending_undo_entry(), Some(entry));

    // Kept items stay out of undo history and out of ItemRemoved events.
    let (kept, cut, earlier) = (
        loc("/fixture/archive/kept.txt"),
        loc("/fixture/archive/cut.txt"),
        trash_undo(vec![loc("/fixture/earlier.txt")]),
    );
    for (cancelled, items, expected) in [
        (false, vec![kept.clone()], earlier.clone()),
        (
            true,
            vec![kept.clone(), cut.clone()],
            merge_undo(vec![cut.clone()], Vec::new(), HashMap::new()),
        ),
    ] {
        reset_undo();
        let browser = operating_browser();
        let events = observe_events(&browser);
        push_pending_undo(earlier.clone());
        let (id, emit) = start_replay(
            &browser,
            merge_undo(items, Vec::new(), HashMap::new()),
            OperationSetup::Restoration,
        );
        emit(OperationEvent::ItemKept {
            request_id: id,
            location: kept.clone(),
        });
        emit(if cancelled {
            OperationEvent::Cancelled {
                request_id: id,
                result: CancelledOperation {
                    failed: vec![kept.clone()],
                    not_attempted: vec![cut.clone()],
                    ..Default::default()
                },
            }
        } else {
            OperationEvent::CompletedWithErrors {
                request_id: id,
                deleted_locations: Vec::new(),
                retryable_locations: Vec::new(),
                has_non_retryable_failures: true,
                message: "k".into(),
                blocker: None,
            }
        });
        assert_eq!(pending_undo_entry(), Some(expected));
        assert!(!has_ev!(events, BrowserEvent::ItemRemoved { location, .. } if *location == kept));
    }
}
