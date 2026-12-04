// SPDX-License-Identifier: MIT

use super::*;
use crate::services::{KeptCause, KeptItem, RenameCause, RenamedItem, SpecialKind, TransferReport};

fn archived() -> MoveRecord {
    move_rec("/fixture/report.txt", "/fixture/archive/report.txt")
}

fn move_undo_after(
    events: impl FnOnce(OperationRequestId) -> Vec<OperationEvent>,
) -> Option<UndoEntry> {
    let browser = operating_browser();
    let (id, emit) = start_operation(&browser, OperationSetup::Move(loc("/fixture/archive")));
    for ev in events(id) {
        emit(ev);
    }
    pending_undo_entry()
}

fn ren(req: &str, saved: &str, cause: RenameCause) -> RenamedItem {
    RenamedItem {
        requested: loc(&format!("/fixture/archive/{req}")),
        saved_as: loc(&format!("/fixture/archive/{saved}")),
        cause,
    }
}

#[test]
fn move_undo_lifecycle_stale_claims_partial_replays_and_targets() {
    let browser = operating_browser();
    transfer_one(&browser, "/fixture", "/fixture/report.txt", true);
    assert_eq!(pending_undo_entry(), None);

    forget_requests(&UNDO_MOVE_REQUESTS);
    transfer_one(&browser, "/fixture/archive", "/fixture/report.txt", true);
    assert_eq!(
        pending_undo_entry(),
        Some(UndoEntry::Move(vec![archived()]))
    );
    let (g, recs) = browser.pending_undo_move().expect("ok");
    assert!(browser.undo_move(g, undo_move_items(recs.clone())));
    assert_eq!(requests_in(&UNDO_MOVE_REQUESTS), [recs]);
    assert!(pending_undo_entry().is_none() && !browser.undo_last_trash());

    // Stale generation claim rejected.
    push_pending_undo(UndoEntry::Move(vec![archived()]));
    let (stale, _) = peek_replay(false).expect("ok");
    push_pending_undo(trash_undo(vec![loc("/fixture/note.txt")]));
    assert!(!browser.undo_move(stale, undo_move_items([archived()])));
    assert!(browser.undo_last_trash());

    // Partial failure & pre-excluded item retention.
    let (first, second) = (
        move_rec("/fixture/a.txt", "/fixture/archive/a.txt"),
        move_rec("/fixture/b.txt", "/fixture/archive/b.txt"),
    );
    let (id, emit) = start_replay(
        &browser,
        UndoEntry::Move(vec![first.clone(), second.clone()]),
        OperationSetup::MoveBack,
    );
    emit(op_tfail(id, vec![first.current.clone()], "e"));
    assert_eq!(
        pending_undo_entry(),
        Some(UndoEntry::Move(vec![second.clone()]))
    );

    let skipped = move_rec("/fixture/s.txt", "/fixture/archive/s.txt");
    push_pending_undo(UndoEntry::Move(vec![
        skipped,
        first.clone(),
        second.clone(),
    ]));
    let (g, _) = claim_pending_undo(None).expect("ok");
    retain_replay_move_items(false, g, &undo_move_items([first.clone(), second.clone()]));
    mark_replay_item_completed(false, g, &first.current);
    finish_undo(g, false);
    assert_eq!(pending_undo_entry(), Some(UndoEntry::Move(vec![second])));

    // Undoing a move emits empty moved_locations so pending cut is untouched.
    let events = observe_events(&browser);
    let rec = archived();
    let (id, emit) = start_replay(
        &browser,
        UndoEntry::Move(vec![rec.clone()]),
        OperationSetup::MoveBack,
    );
    emit(op_pasted(id, vec![rec.current]));
    assert!(
        has_ev!(events, BrowserEvent::TransferFinished { moved_locations } if moved_locations.is_empty())
    );

    // Keep-both target, chained nested renames, replaced identity, merged exclusion, and kept_out_of_undo.
    let (src, kept_both) = (
        loc("/fixture/report.txt"),
        loc("/fixture/archive/report (1).txt"),
    );
    assert_eq!(
        move_undo_after(|id| vec![
            op_moved(id, src.clone(), kept_both, false),
            op_pasted(id, vec![src.clone()])
        ]),
        Some(UndoEntry::Move(vec![move_rec(
            "/fixture/report.txt",
            "/fixture/archive/report (1).txt"
        )]))
    );

    let Some(UndoEntry::Move(recs)) = move_undo_after(|id| {
        vec![
            op_moved(
                id,
                loc("/fixture/pro:ject"),
                loc("/fixture/archive/project"),
                false,
            ),
            OperationEvent::ItemsReported {
                request_id: id,
                report: TransferReport {
                    renamed: vec![
                        ren("project/x:y", "project/x_y", RenameCause::Invalid),
                        ren("project/x_y/c_d", "project/x_y/c_d (1)", RenameCause::Alias),
                        ren("notes/e?f", "notes/e_f", RenameCause::Invalid),
                        ren("elsewhere/g:h", "elsewhere/g_h", RenameCause::Invalid),
                        ren("project/x_y/c:d", "project/x_y/c_d", RenameCause::Invalid),
                    ],
                    ..Default::default()
                },
            },
            op_pasted(id, vec![loc("/fixture/pro:ject"), loc("/fixture/notes")]),
        ]
    }) else {
        panic!("expected move undo");
    };
    let got: Vec<_> = recs.into_iter().map(|r| (r.original, r.renamed)).collect();
    assert_eq!(
        got,
        [
            (
                loc("/fixture/pro:ject"),
                vec![
                    ren("project/x:y", "project/x_y", RenameCause::Invalid),
                    ren(
                        "project/x_y/c:d",
                        "project/x_y/c_d (1)",
                        RenameCause::Invalid
                    ),
                ]
            ),
            (
                loc("/fixture/notes"),
                vec![ren("notes/e?f", "notes/e_f", RenameCause::Invalid)]
            ),
        ]
    );

    let identity = folder_identity(41, 1);
    let mut rec = archived();
    rec.replaced = Some(identity);
    assert_eq!(
        move_undo_after(|id| vec![
            op_trashed(id, rec.current.clone(), identity),
            op_pasted(id, vec![rec.original.clone()])
        ]),
        Some(UndoEntry::Move(vec![rec]))
    );
    let msrc = loc("/fixture/folder");
    assert_eq!(
        move_undo_after(|id| vec![
            merged(
                id,
                &msrc,
                vec![loc("/fixture/archive/folder/in.txt")],
                vec![loc("/fixture/archive/folder/shared.txt")]
            ),
            op_pasted(id, vec![msrc.clone(), loc("/fixture/report.txt")]),
        ]),
        Some(UndoEntry::Move(vec![archived()]))
    );

    let (zeta, alpha) = (loc("/fixture/zeta"), loc("/fixture/alpha"));
    for (left, cause, moving, exp_kept) in [
        (
            &["/fixture/alpha/a.txt", "/fixture/zeta/z.txt"][..],
            KeptCause::Changed,
            vec![zeta.clone(), alpha.clone()],
            vec![zeta, alpha],
        ),
        (
            &["/fixture/link"],
            KeptCause::Skipped(SpecialKind::Symlink),
            Vec::new(),
            Vec::new(),
        ),
    ] {
        let browser = operating_browser();
        let shown = Rc::new(RefCell::new(Vec::new()));
        let obs = shown.clone();
        browser.observe(move |e| {
            if let BrowserEvent::ItemsReported { report } = e {
                obs.borrow_mut().push(report.kept_out_of_undo.clone());
            }
        });
        let (id, emit) = start_operation(&browser, OperationSetup::Move(loc("/fixture/archive")));
        let kept = left
            .iter()
            .map(|p| KeptItem {
                location: loc(p),
                cause: cause.clone(),
            })
            .collect();
        emit(OperationEvent::ItemsReported {
            request_id: id,
            report: TransferReport {
                kept,
                ..Default::default()
            },
        });
        let mut locs = moving;
        locs.push(loc("/fixture/report.txt"));
        emit(op_pasted(id, locs));
        assert_eq!(
            pending_undo_entry(),
            Some(UndoEntry::Move(vec![archived()]))
        );
        assert_eq!(*shown.borrow(), [exp_kept]);
    }
}
