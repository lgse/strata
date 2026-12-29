// SPDX-License-Identifier: MIT

use std::{collections::HashSet, rc::Rc};

use rune::{Key, KeyEvent};
use strata_components::progress_dock::{EndKind, IMMEDIATE_ITEMS, OpId, Placement};
use strata_core::model::{FileEntry, Location};
use strata_fs::{
    services::{CancelledOperation, OperationEvent, OperationRequestId, RestoreTrashItem},
    test_support::operations::HeldOperations,
};
use strata_kit::icons::IconName;

use super::{a11y_node, dir_entry, dock, dock_op, dock_op_for, file_entries, last_op};
use crate::{
    App, error_dialog,
    host::offscreen::Offscreen,
    shell,
    test_support::{hosted, send_key},
};

const MODULE: &str = "transfer::tests::deletion_dock";

fn start_delete(
    host: &mut Offscreen,
    trash: bool,
    entries: Vec<FileEntry>,
) -> (OperationRequestId, OpId) {
    if trash {
        host.app().browser().delete(entries, false);
    } else {
        host.app().browser().delete_permanently(entries, false);
    }
    let req = last_op(host);
    host.step_virtual(0.0);
    let op = dock_op_for(host, shell::tabs::shown_tab(host.app()), req);
    (req, op)
}

fn assert_complete(host: &mut Offscreen, op_id: OpId) {
    let op = dock_op(host, op_id).expect("completed");
    assert_eq!(
        (op.title(), op.ended(), op.shown.icon),
        (
            "Deletion complete",
            Some(EndKind::Complete),
            Some(IconName::Check)
        )
    );
    assert!(a11y_node(host, &format!("dock-card-{op_id}-complete")).is_some());
}

#[test]
fn docked_deletion_progress_completion_cancel_fast_fail_and_restore() {
    hosted(
        MODULE,
        "docked_deletion_progress_completion_cancel_fast_fail_and_restore",
        run_deletion_dock,
    );
}

fn run_deletion_dock(mut host: Offscreen) {
    let temp = tempfile::tempdir().expect("tempdir");
    let held = Rc::new(HeldOperations::default());
    host.app().browser().set_operation_provider(held.clone());
    host.step_virtual(0.0);

    // 1. Multi-item Trash & Permanent deletions show destination, ignore DeleteEntriesRemoved, complete, auto-dismiss.
    for (trash, dest) in [(true, "→ Trash"), (false, "Permanent deletion")] {
        let entries = file_entries(temp.path(), IMMEDIATE_ITEMS);
        let locs: Vec<Location> = entries.iter().map(|e| e.location.clone()).collect();
        let (req, op_id) = start_delete(&mut host, trash, entries);
        let op = dock_op(&host, op_id).expect("op");
        assert_eq!(
            (op.spec.placement, op.spec.destination.as_deref()),
            (Placement::Dock, Some(dest))
        );

        held.emit(
            req,
            OperationEvent::DeleteProgress {
                request_id: req,
                completed: 4,
                total: IMMEDIATE_ITEMS,
                deleted_locations: Vec::new(),
            },
        );
        host.step_virtual(0.3);
        held.emit(
            req,
            OperationEvent::DeleteEntriesRemoved {
                request_id: req,
                removed: 500,
            },
        );
        host.step_virtual(0.3);
        let op = dock_op(&host, op_id).expect("op");
        assert_eq!((&*op.live.meta.get(), &*op.live.percent.get()), ("", "25%"));

        held.emit(
            req,
            OperationEvent::Deleted {
                request_id: req,
                locations: locs,
            },
        );
        host.step_virtual(0.0);
        assert_complete(&mut host, op_id);
        host.step_virtual(5.6);
        assert!(dock_op(&host, op_id).is_none());
    }

    // 2. Single-item reveals after 350ms, shows DeleteEntriesRemoved, completes; cancel ignores late events & removes card.
    let folder = dir_entry(&temp.path().join("many_del"));
    let (req, op_id) = start_delete(&mut host, false, vec![folder.clone()]);
    host.step_virtual(0.4);
    held.emit(
        req,
        OperationEvent::DeleteEntriesRemoved {
            request_id: req,
            removed: 1_234,
        },
    );
    host.step_virtual(0.0);
    assert_eq!(
        &*dock_op(&host, op_id).expect("op").live.meta.get(),
        "1,234 items deleted"
    );
    held.emit(
        req,
        OperationEvent::Deleted {
            request_id: req,
            locations: vec![folder.location.clone()],
        },
    );
    host.step_virtual(0.0);
    assert_complete(&mut host, op_id);
    host.step_virtual(5.6);

    let (req, op_id) = start_delete(&mut host, false, vec![folder.clone()]);
    host.step_virtual(0.4);
    held.emit(
        req,
        OperationEvent::DeleteEntriesRemoved {
            request_id: req,
            removed: 10,
        },
    );
    host.step_virtual(0.0);
    host.runtime().update(move |app, tx| {
        assert!(app.progress_dock.ops.dock.cancel(op_id, tx));
        dock::cancel_op(app, op_id);
    });
    host.step_virtual(0.0);
    held.emit(
        req,
        OperationEvent::DeleteEntriesRemoved {
            request_id: req,
            removed: 99,
        },
    );
    host.step_virtual(0.3);
    assert_eq!(
        &*dock_op(&host, op_id).expect("op").live.meta.get(),
        "10 items deleted"
    );
    let res = CancelledOperation {
        completed: Vec::new(),
        failed: Vec::new(),
        not_attempted: vec![folder.location],
        affected_locations: HashSet::new(),
    };
    held.emit(
        req,
        OperationEvent::Cancelled {
            request_id: req,
            result: res,
        },
    );
    host.step_virtual(0.0);
    assert!(
        dock_op(&host, op_id).is_none()
            && error_dialog::shown_details(host.app()).map(|d| d.2) == Some("Operation cancelled")
    );
    send_key(&mut host, KeyEvent::from(Key::Escape));
    host.step_virtual(0.0);

    // 3. Fast (<350ms) and failed removals never show a complete card.
    let fast = dir_entry(&temp.path().join("fast.txt"));
    let (f_req, f_op) = start_delete(&mut host, true, vec![fast.clone()]);
    assert!(!dock_op(&host, f_op).expect("op").revealed());
    held.emit(
        f_req,
        OperationEvent::Deleted {
            request_id: f_req,
            locations: vec![fast.location],
        },
    );
    host.step_virtual(0.0);
    assert!(host.app().progress_dock.ops.dock.is_empty());

    let (fail_req, fail_op) =
        start_delete(&mut host, false, file_entries(temp.path(), IMMEDIATE_ITEMS));
    held.emit(
        fail_req,
        OperationEvent::Failed {
            request_id: fail_req,
            message: "Permission denied".into(),
            password_failure: None,
        },
    );
    host.step_virtual(0.0);
    assert!(
        dock_op(&host, fail_op).is_none()
            && error_dialog::shown_details(host.app()).map(|d| d.2)
                == Some("Unable to complete operation")
    );
    send_key(&mut host, KeyEvent::from(Key::Escape));
    host.step_virtual(0.0);

    // 4. Trash restore docks, names where its items return, and leaves no card.
    let items: Vec<RestoreTrashItem> = file_entries(temp.path(), IMMEDIATE_ITEMS)
        .into_iter()
        .enumerate()
        .map(|(i, entry)| RestoreTrashItem {
            entry,
            destination: temp.path().join(format!("r-{i:02}")),
        })
        .collect();
    let returns_to = format!("→ {}", temp.path().display());
    let locs: Vec<Location> = items.iter().map(|i| i.entry.location.clone()).collect();
    host.app().browser().restore(items);
    let r_req = host
        .app()
        .browser()
        .last_started_operation()
        .expect("restore");
    host.step_virtual(0.0);
    let r_op = host
        .app()
        .progress_dock
        .ops
        .foreground_op_id(shell::tabs::shown_tab(host.app()))
        .expect("fg");
    let op = dock_op(&host, r_op).expect("op");
    assert_eq!(
        (op.spec.placement, op.spec.destination.as_deref()),
        (Placement::Dock, Some(returns_to.as_str()))
    );
    host.runtime().update(|app: &mut App, tx| {
        crate::commands::run(app, "empty-trash", crate::commands::On::Focus, tx);
    });
    host.step_virtual(0.0);
    assert_eq!(
        error_dialog::shown_details(host.app()).map(|d| d.2),
        Some("Another operation is active")
    );
    send_key(&mut host, KeyEvent::from(Key::Escape));
    host.step_virtual(0.0);
    held.emit(
        r_req,
        OperationEvent::RestoreProgress {
            request_id: r_req,
            completed: 4,
            total: IMMEDIATE_ITEMS,
            restored_location: None,
        },
    );
    host.step_virtual(0.3);
    assert_eq!(&*dock_op(&host, r_op).expect("op").live.status.get(), "25%");
    held.emit(
        r_req,
        OperationEvent::Restored {
            request_id: r_req,
            locations: locs,
            restored: Vec::new(),
        },
    );
    host.step_virtual(0.0);
    assert!(host.app().progress_dock.ops.dock.is_empty());
}
