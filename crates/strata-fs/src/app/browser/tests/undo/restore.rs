// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn restores_record_only_restored_locations_unless_performed_by_trash_undo() {
    let browser = operating_browser();
    let restored = loc("/fixture/report.txt");
    let mut te = fixture_entry("/fixture/report.txt");
    te.location = uri("trash:///report.txt");
    browser.restore(vec![RestoreTrashItem {
        entry: te,
        destination: PathBuf::from("/fixture/report.txt"),
    }]);
    assert_eq!(
        pending_undo_entry(),
        Some(UndoEntry::Copy(vec![restored.clone()]))
    );

    let cases: [fn(OperationRequestId, Location) -> OperationEvent; 3] = [
        |id, r| op_restored(id, vec![uri("trash:///report.txt")], vec![r]),
        |id, r| OperationEvent::RestoreCompletedWithErrors {
            request_id: id,
            restored_locations: vec![uri("trash:///report.txt")],
            restored: vec![r],
            message: "e".into(),
        },
        |id, r| OperationEvent::Cancelled {
            request_id: id,
            result: CancelledOperation {
                completed: vec![r],
                not_attempted: vec![loc("/fixture/b.txt")],
                ..Default::default()
            },
        },
    ];
    for make in cases {
        let (id, emit) = start_operation(&browser, OperationSetup::Restoration);
        emit(make(id, restored.clone()));
        assert_eq!(
            pending_undo_entry(),
            Some(UndoEntry::Copy(vec![restored.clone()]))
        );
    }

    reset_undo();
    let (id, emit) = start_replay(
        &browser,
        trash_undo(vec![restored.clone()]),
        OperationSetup::Restoration,
    );
    emit(op_restored(id, Vec::new(), vec![restored]));
    assert_eq!(pending_undo_entry(), None);
}
