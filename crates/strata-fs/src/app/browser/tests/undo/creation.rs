// SPDX-License-Identifier: MIT

use super::*;
use crate::{services::TypedPath, test_support::operations::HeldOperations};

fn tp(path: &str, new_item: bool) -> TypedPath {
    TypedPath::parse(path, false, new_item).expect("ok")
}

#[test]
fn created_items_and_typed_placements_record_combined_undo_entries() {
    let browser = operating_browser();
    forget_requests(&UNDO_COPY_REQUESTS);
    browser.create_new_folder(loc("/fixture"));
    assert!(undo_pending_copy(&browser));
    assert_eq!(
        requests_in(&UNDO_COPY_REQUESTS),
        [vec![loc("/fixture/new folder")]]
    );

    // A template copy is named after the template and undone like New File.
    forget_requests(&UNDO_COPY_REQUESTS);
    forget_requests(&CREATE_FILE_TEMPLATES);
    let events = observe_events(&browser);
    let template = loc("/templates/Report.docx");
    browser.create_from_template(loc("/fixture"), template.clone());
    browser.create_from_template(loc("/fixture"), loc("/"));
    assert_eq!(
        requests_in(&CREATE_FILE_TEMPLATES),
        [Some(template.clone())]
    );
    assert!(
        has_ev!(events, BrowserEvent::EntryCreated { location } if *location == loc("/fixture/Report.docx"))
    );
    assert!(has_ev!(events, BrowserEvent::OperationFailed { .. }));
    assert!(undo_pending_copy(&browser));
    assert_eq!(
        requests_in(&UNDO_COPY_REQUESTS),
        [vec![loc("/fixture/Report.docx")]]
    );

    for (use_path, expected) in [
        (false, loc("/fixture/notes.txt")),
        (true, loc("/fixture/docs")),
    ] {
        forget_requests(&UNDO_COPY_REQUESTS);
        let events = observe_events(&browser);
        browser.create_new_file(loc("/fixture"));
        if use_path {
            let req = browser.place_entry(
                fixture_entry("/fixture/new file"),
                tp("docs/today.txt", true),
                true,
            );
            assert!(
                has_ev!(events, BrowserEvent::RenameCompleted { request_id } if Some(*request_id) == req)
            );
        } else {
            browser.name_new_item(fixture_entry("/fixture/new file"), "notes.txt".into());
        }
        assert!(undo_pending_copy(&browser));
        assert_eq!(requests_in(&UNDO_COPY_REQUESTS), [vec![expected]]);
    }
    assert_eq!(
        requests_in(&CREATE_FILE_TEMPLATES),
        [Some(template), None, None]
    );

    // Placing existing item into new folders -> Group undo + ItemRelocated.
    let events = observe_events(&browser);
    browser.place_entry(
        fixture_entry("/fixture/report.txt"),
        tp("a/b/report.txt", false),
        false,
    );
    assert_eq!(
        pending_undo_entry(),
        Some(UndoEntry::Group {
            folder: loc("/fixture/a"),
            records: vec![move_rec("/fixture/report.txt", "/fixture/a/b/report.txt")],
        })
    );
    assert!(has_ev!(
        events,
        BrowserEvent::ItemRelocated { from, to, .. }
            if *from == loc("/fixture/report.txt") && *to == loc("/fixture/a/b/report.txt")
    ));

    // Failed path naming preserves created file undo; placing into existing folder records Move undo.
    browser.create_new_file(loc("/fixture"));
    let ops = Rc::new(HeldOperations::default());
    browser.set_operation_provider(ops.clone());
    let events = observe_events(&browser);
    let req = browser
        .place_entry(
            fixture_entry("/fixture/new file"),
            tp("todo.txt/today.txt", true),
            true,
        )
        .expect("ok");
    ops.emit(req, op_failed(req, "not a folder"));
    assert!(has_ev!(events, BrowserEvent::RenameFailed { request_id: Some(id), .. } if *id == req));
    assert_eq!(
        pending_undo_entry(),
        Some(UndoEntry::Copy(vec![loc("/fixture/new file")]))
    );

    let req = browser
        .place_entry(
            fixture_entry("/fixture/todo.txt"),
            tp("kept/todo.txt", false),
            false,
        )
        .expect("ok");
    ops.emit(
        req,
        OperationEvent::EntryPlaced {
            request_id: req,
            placed: vec![loc("/fixture/kept/todo.txt")],
        },
    );
    assert_eq!(
        pending_undo_entry(),
        Some(UndoEntry::Move(vec![move_rec(
            "/fixture/todo.txt",
            "/fixture/kept/todo.txt"
        )]))
    );
}
