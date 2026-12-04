// SPDX-License-Identifier: MIT

use super::*;
use crate::test_support::operations::HeldOperations;

#[test]
fn archive_compression_extraction_and_replacement_undo_rules() {
    let browser = operating_browser();
    browser.compress(
        vec![fixture_entry("/fixture/report.txt")],
        loc("/fixture"),
        "report.zip".into(),
        TransferConflict::FailIfExists,
        ArchiveFormat::Zip,
        None,
    );
    assert_eq!(
        pending_undo_entry(),
        Some(UndoEntry::Copy(vec![loc("/fixture/report.zip")]))
    );

    for (first, created, expected) in [
        (
            Some("readme.txt"),
            vec![loc("/fixture/readme.txt")],
            Some(UndoEntry::Copy(vec![loc("/fixture/readme.txt")])),
        ),
        (None, Vec::new(), None),
    ] {
        let ops = Rc::new(HeldOperations::default());
        let b = Browser::new(Rc::new(FakeFileSource));
        b.set_operation_provider(ops.clone());
        reset_undo();
        b.extract(
            fixture_entry("/fixture/archive.zip"),
            loc("/fixture"),
            false,
            None,
        );
        let id = b.last_started_operation().expect("ok");
        ops.emit(
            id,
            OperationEvent::Extracted {
                request_id: id,
                first_name: first.map(Into::into),
                created,
            },
        );
        assert_eq!(pending_undo_entry(), expected);
    }

    let (archive, original) = (loc("/fixture/report.zip"), folder_identity(42, 1));
    for cancel in [false, true] {
        forget_requests(&UNDO_MERGE_REQUESTS);
        let (id, emit) = start_operation(&browser, OperationSetup::Archive);
        if cancel {
            browser.cancel_file_operation();
        }
        let placed = PlacedSnapshot::new(());
        emit(OperationEvent::Compressed {
            request_id: id,
            archive_name: "report.zip".into(),
            archive: archive.clone(),
            original: Some(ReplacedOriginal::Trashed(Some(original))),
            placed: Some(placed.clone()),
        });
        let (g, c, o) = browser.pending_undo_merge().expect("ok");
        assert!(c.is_empty() && o == [archive.clone()] && browser.undo_merge(g, c, o));
        assert_eq!(
            requests_in(&UNDO_MERGE_REQUESTS),
            [(
                Vec::new(),
                vec![archive.clone()],
                HashMap::from([(archive.clone(), original)]),
                HashMap::from([(archive.clone(), placed)])
            )]
        );
    }

    let (id, emit) = start_operation(&browser, OperationSetup::Archive);
    emit(OperationEvent::Compressed {
        request_id: id,
        archive_name: "report.zip".into(),
        archive,
        original: Some(ReplacedOriginal::Deleted),
        placed: None,
    });
    assert_eq!(pending_undo_entry(), None);
}
