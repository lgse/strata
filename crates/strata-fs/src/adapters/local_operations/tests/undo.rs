// SPDX-License-Identifier: MIT

mod fixed_names;
mod moves;
mod renames;
mod replacements;

use rustix::io::Errno;

use super::fs_quirks::{Op, Preset, Support, skips_malformed_name_on_fuse};
use super::*;
use crate::services::{KeptCause, RenameCause, RenameRequest, RenamedItem};

fn inode(path: &Path) -> u64 {
    std::os::unix::fs::MetadataExt::ino(&fs::symlink_metadata(path).expect("exists"))
}

fn record(orig: &Path, cur: &Path) -> MoveRecord {
    MoveRecord {
        original: Location::local(orig),
        current: Location::local(cur),
        renamed: vec![],
        replaced: None,
    }
}

fn fail_if_exists(record: MoveRecord) -> UndoMoveItem {
    UndoMoveItem {
        record,
        conflict: TransferConflict::FailIfExists,
    }
}

fn undo_request(id: u64, items: Vec<UndoMoveItem>) -> UndoMoveRequest {
    UndoMoveRequest {
        names: NameMode::Keep,
        cleanup_locations: vec![],
        id: OperationRequestId(id),
        items,
    }
}

fn paste1(dest: &Path, src: &Path, conflict: TransferConflict, mv: bool) -> Vec<OperationEvent> {
    let item = PasteItem {
        source: Location::local(src),
        conflict,
        target_name: None,
    };
    run_paste(PasteRequest {
        id: OperationRequestId(1590),
        destination: Location::local(dest),
        items: vec![item],
        move_sources: mv,
        link_sources: false,
    })
}

fn start_undo_move_observing(
    req: UndoMoveRequest,
    observe: impl Fn(&OperationEvent) + 'static,
) -> (LoadHandle, Rc<RefCell<Vec<OperationEvent>>>) {
    let ev = Rc::new(RefCell::new(Vec::new()));
    let em = ev.clone();
    let op = LocalOperationProvider.undo_move(
        req,
        Rc::new(move |e| {
            observe(&e);
            em.borrow_mut().push(e);
        }),
    );
    (op, ev)
}

fn undo_move(req: UndoMoveRequest) -> Vec<OperationEvent> {
    let (_op, ev) = start_undo_move_observing(req, |_| {});
    drive_until_transfer_settles(&ev);
    ev.take()
}

fn undo_rename(id: u64, current: &Path, original: &Path) -> Vec<OperationEvent> {
    let req = UndoRenameRequest {
        id: OperationRequestId(id),
        current: Location::local(current),
        original: Location::local(original),
    };
    settle(|emit| LocalOperationProvider.undo_rename(req, emit))
}

fn failure(events: &[OperationEvent]) -> String {
    match events {
        [OperationEvent::Failed { message, .. }] => message.clone(),
        other => panic!("expected failure: {other:?}"),
    }
}

fn completed_before_failing(events: &[OperationEvent]) -> &[Location] {
    match events.last() {
        Some(OperationEvent::TransferFailed {
            completed_locations,
            ..
        }) => completed_locations,
        other => panic!("expected TransferFailed: {other:?}"),
    }
}

fn assert_pasted(events: &[OperationEvent], row: &str) {
    assert!(
        matches!(events.last(), Some(OperationEvent::Pasted { .. })),
        "{row}: {events:?}"
    );
}

fn cancelled_outcome(events: &[OperationEvent]) -> (Vec<Location>, Vec<Location>, Vec<Location>) {
    let Some(OperationEvent::Cancelled { result, .. }) = events.last() else {
        panic!("expected Cancelled: {events:?}");
    };
    (
        result.completed.clone(),
        result.failed.clone(),
        result.not_attempted.clone(),
    )
}

fn drive_cancelled_undo(req: UndoMoveRequest, cancel: CancelFromMain) -> Vec<OperationEvent> {
    let (load, ev) = start_undo_move_observing(req, |_| {});
    let mut op = Some(load);
    let (ctx, dl) = (
        glib::MainContext::default(),
        Instant::now() + Duration::from_secs(20),
    );
    while !ev.borrow().iter().any(transfer_settled) {
        assert!(Instant::now() < dl);
        cancel.serve(|| drop(op.take()));
        ctx.iteration(false);
        thread::sleep(Duration::from_millis(1));
    }
    assert!(cancel.served());
    ev.take()
}
