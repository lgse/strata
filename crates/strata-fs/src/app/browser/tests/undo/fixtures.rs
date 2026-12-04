// SPDX-License-Identifier: MIT

use std::thread::LocalKey;

use super::*;

pub(super) fn operating_browser() -> Rc<Browser> {
    let browser = Browser::new(Rc::new(FakeFileSource));
    browser.set_operation_provider(Rc::new(ImmediateOperationProvider));
    browser
}

pub(super) fn requests_in<T: Clone>(req: &'static LocalKey<RefCell<Vec<T>>>) -> Vec<T> {
    req.with(|r| r.borrow().clone())
}

pub(super) fn forget_requests<T>(req: &'static LocalKey<RefCell<Vec<T>>>) {
    req.with(|r| r.borrow_mut().clear());
}

pub(super) fn trash_report(browser: &Rc<Browser>) -> Location {
    browser.delete(vec![fixture_entry("/fixture/report.txt")], false);
    loc("/fixture/report.txt")
}

pub(super) fn transfer_one(browser: &Rc<Browser>, dest: &str, src: &str, moving: bool) {
    browser.transfer(loc(dest), vec![paste_item(loc(src))], moving, true);
}

pub(super) fn undo_move_items(records: impl IntoIterator<Item = MoveRecord>) -> Vec<UndoMoveItem> {
    records
        .into_iter()
        .map(|record| UndoMoveItem {
            record,
            conflict: TransferConflict::FailIfExists,
        })
        .collect()
}

pub(super) fn undo_pending_copy(b: &Rc<Browser>) -> bool {
    let (g, locs) = b.pending_undo_copy().expect("ok");
    b.undo_copy(g, locs)
}

pub(super) fn undo_pending_move(b: &Rc<Browser>) -> bool {
    let (g, recs) = b.pending_undo_move().expect("ok");
    b.undo_move(g, undo_move_items(recs))
}

pub(super) fn undo_pending_rename(b: &Rc<Browser>) -> bool {
    let (g, _, _) = b.pending_undo_rename().expect("ok");
    b.undo_rename(g)
}

pub(super) fn rename_undo_entry() -> UndoEntry {
    let e = fixture_entry("/fixture/original.txt");
    UndoEntry::Rename(RenameRecord {
        original: e.location,
        current: loc("/fixture/renamed.txt"),
        native_name: e.native_name,
        display_name: e.display_name,
        is_hidden: e.is_hidden,
    })
}

pub(super) fn merge_undo(
    created: Vec<Location>,
    overwritten: Vec<Location>,
    placed: HashMap<Location, PlacedSnapshot>,
) -> UndoEntry {
    UndoEntry::Merge {
        created,
        overwritten,
        originals: HashMap::new(),
        placed,
    }
}

pub(super) enum OperationSetup {
    Plain,
    Copy(Location),
    Move(Location),
    MoveBack,
    Restoration,
    Archive,
}

pub(super) type StartedOperation = (OperationRequestId, OperationEmit);

fn start(
    browser: &Rc<Browser>,
    setup: OperationSetup,
    claim: Option<(u64, UndoEntry)>,
) -> StartedOperation {
    let id = browser.begin_operation();
    match setup {
        OperationSetup::Plain => {}
        OperationSetup::Copy(dest) => {
            browser.transfer_operation.set(Some(false));
            browser.transfer_destination.replace(Some(dest));
        }
        OperationSetup::Move(dest) => {
            browser.transfer_operation.set(Some(true));
            browser.transfer_destination.replace(Some(dest));
        }
        OperationSetup::MoveBack => browser.transfer_operation.set(Some(true)),
        OperationSetup::Restoration => browser.restoration_operation.set(true),
        OperationSetup::Archive => browser.archive_operation.set(true),
    }
    if let Some(claim) = claim {
        browser.undo_claim.replace(Some(claim));
    }
    (id, browser.operation_callback(id, false, HashSet::new()))
}

pub(super) fn start_operation(b: &Rc<Browser>, setup: OperationSetup) -> StartedOperation {
    start(b, setup, None)
}

pub(super) fn start_replay(
    b: &Rc<Browser>,
    entry: UndoEntry,
    setup: OperationSetup,
) -> StartedOperation {
    push_pending_undo(entry);
    let claim = claim_pending_undo(None).expect("ok");
    start(b, setup, Some(claim))
}

pub(super) fn fail_replay_after(entry: UndoEntry, completed: &Location) {
    push_pending_undo(entry);
    let (g, _) = claim_pending_undo(None).expect("ok");
    mark_replay_item_completed(false, g, completed);
    finish_undo(g, false);
}

pub(super) fn merged(
    request_id: OperationRequestId,
    source: &Location,
    created: Vec<Location>,
    overwritten: Vec<Location>,
) -> OperationEvent {
    OperationEvent::Merged {
        request_id,
        source: source.clone(),
        created,
        overwritten,
        placed: HashMap::new(),
    }
}

pub(super) fn placed_at(locations: &[&Location]) -> HashMap<Location, PlacedSnapshot> {
    locations
        .iter()
        .map(|l| ((*l).clone(), PlacedSnapshot::new(())))
        .collect()
}
