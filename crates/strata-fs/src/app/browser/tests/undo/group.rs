// SPDX-License-Identifier: MIT

use super::*;

fn start_group(browser: &Rc<Browser>, created: &Location, moves: Vec<MoveRecord>) {
    push_pending_undo(UndoEntry::Copy(vec![created.clone()]));
    browser.expect_group_folder(created.clone());
    push_pending_undo(UndoEntry::Move(moves));
}

#[test]
fn group_undo_folding_boundaries_cleanup_interruption_and_retention() {
    let browser = operating_browser();
    let created = loc("/fixture/new folder");
    let moves = |f: &str| {
        vec![
            move_rec("/fixture/report.txt", &format!("{f}/report.txt")),
            move_rec("/fixture/notes.txt", &format!("{f}/notes.txt")),
        ]
    };
    let ren = UndoEntry::Rename(RenameRecord {
        original: created.clone(),
        current: loc("/fixture/grouped"),
        native_name: OsString::from("new folder"),
        display_name: "new folder".into(),
        is_hidden: false,
    });

    start_group(&browser, &created, moves("/fixture/new folder"));
    assert_eq!(
        pending_undo_entry(),
        Some(UndoEntry::Group {
            folder: created.clone(),
            records: moves("/fixture/new folder")
        })
    );
    push_pending_undo(ren.clone());
    assert_eq!(
        pending_undo_entry(),
        Some(UndoEntry::Group {
            folder: loc("/fixture/grouped"),
            records: moves("/fixture/grouped")
        })
    );

    // Dismissing gesture leaves rename separate; unrelated move does not fold.
    let rep = move_rec("/fixture/report.txt", "/fixture/new folder/report.txt");
    start_group(&browser, &created, vec![rep.clone()]);
    browser.clear_group_folder();
    push_pending_undo(ren.clone());
    assert_eq!(pending_undo_entry(), Some(ren));

    let unrelated = move_rec("/fixture/report.txt", "/fixture/archive/report.txt");
    start_group(&browser, &created, vec![unrelated.clone()]);
    assert_eq!(pending_undo_entry(), Some(UndoEntry::Move(vec![unrelated])));
    let (g, _) = claim_pending_undo(None).expect("ok");
    finish_undo(g, true);
    assert_eq!(
        pending_undo_entry(),
        Some(UndoEntry::Copy(vec![created.clone()]))
    );

    // Undo cleans up created folder; failed/cancelled cleanup leaves folder undoable as Copy.
    reset_undo();
    forget_requests(&UNDO_MOVE_REQUESTS);
    forget_requests(&UNDO_MOVE_CLEANUPS);
    forget_requests(&UNDO_MOVE_NAMES);
    start_group(&browser, &created, vec![rep]);
    let (g, recs) = browser.pending_undo_group().expect("ok");
    assert!(browser.undo_group(g, undo_move_items(recs.clone())));
    assert_eq!(requests_in(&UNDO_MOVE_REQUESTS), [recs]);
    assert_eq!(requests_in(&UNDO_MOVE_CLEANUPS), [vec![created]]);
    assert_eq!(requests_in(&UNDO_MOVE_NAMES), [NameMode::Keep]);
    assert!(pending_undo_entry().is_none() && peek_replay(true).is_none());

    let folder = loc("/fixture/grouped");
    let rec = move_rec("/fixture/report.txt", "/fixture/grouped/report.txt");
    for cancelled in [false, true] {
        let entry = UndoEntry::Group {
            folder: folder.clone(),
            records: vec![rec.clone()],
        };
        let (id, emit) = start_replay(&browser, entry, OperationSetup::MoveBack);
        emit(if cancelled {
            OperationEvent::Cancelled {
                request_id: id,
                result: CancelledOperation {
                    completed: vec![rec.current.clone()],
                    ..Default::default()
                },
            }
        } else {
            op_tfail(id, vec![rec.current.clone()], "e")
        });
        assert_eq!(
            pending_undo_entry(),
            Some(UndoEntry::Copy(vec![folder.clone()]))
        );
        assert!(undo_pending_copy(&browser));
    }

    // Skipped item suppresses folder cleanup; retain_folder keeps it; discard_group_keep_folder leaves Copy.
    for (retain, exp) in [(false, Vec::new()), (true, vec![folder.clone()])] {
        forget_requests(&UNDO_MOVE_CLEANUPS);
        push_pending_undo(UndoEntry::Group {
            folder: folder.clone(),
            records: vec![
                rec.clone(),
                move_rec("/fixture/other.txt", "/fixture/grouped/other.txt"),
            ],
        });
        let (g, _) = browser.pending_undo_group().expect("ok");
        assert!(if retain {
            browser.undo_group_retaining_folder(g, undo_move_items([rec.clone()]))
        } else {
            browser.undo_group(g, undo_move_items([rec.clone()]))
        });
        assert_eq!(requests_in(&UNDO_MOVE_CLEANUPS), [exp]);
    }
    push_pending_undo(UndoEntry::Group {
        folder: folder.clone(),
        records: vec![move_rec("/fixture/gone.txt", "/fixture/grouped/gone.txt")],
    });
    let (g, _) = browser.pending_undo_group().expect("ok");
    browser.discard_group_keep_folder(false, g);
    assert_eq!(pending_undo_entry(), Some(UndoEntry::Copy(vec![folder])));
}
