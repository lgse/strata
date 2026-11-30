// SPDX-License-Identifier: MIT

use std::{collections::HashSet, path::Path, rc::Rc};

use rune::{Key, KeyEvent};
use strata_components::progress_dock::{EndKind, IMMEDIATE_ITEMS, OpId, Placement};
use strata_core::model::{EntryKind, FileEntry, Location};
use strata_fs::{
    services::{CancelledOperation, OperationEvent, OperationRequestId, RestoreTrashItem},
    test_support::operations::HeldOperations,
};
use strata_kit::icons::IconName;

use super::{dir_entry, dock};
use crate::{
    error_dialog,
    host::offscreen::Offscreen,
    shell,
    test_support::{hosted, send_key},
};

const MODULE: &str = "transfer::tests::deletion_dock";

fn a11y_node_by_key(host: &Offscreen, key: &str) -> Option<(String, String, Option<String>, bool)> {
    let tree = host.runtime_ref().accessibility_tree();
    tree.nodes
        .iter()
        .find(|(_, node)| node.author_id() == Some(key))
        .map(|(_, node)| {
            (
                node.label().unwrap_or_default().to_owned(),
                node.description().unwrap_or_default().to_owned(),
                node.value().map(ToOwned::to_owned),
                node.is_busy(),
            )
        })
}

fn file_entries(root: &Path, count: usize) -> Vec<FileEntry> {
    (0..count)
        .map(|i| {
            let mut entry = dir_entry(&root.join(format!("item-{i:02}")));
            entry.kind = EntryKind::File;
            entry
        })
        .collect()
}

fn setup_held_host(host: &mut Offscreen) -> Rc<HeldOperations> {
    let held = Rc::new(HeldOperations::default());
    host.app().browser().set_operation_provider(held.clone());
    host.step_virtual(0.0);
    held
}

#[derive(Clone, Copy)]
enum DeleteRoute {
    Trash,
    PermanentLocal,
    PermanentRemote,
}

fn start_delete(
    host: &mut Offscreen,
    route: DeleteRoute,
    entries: Vec<FileEntry>,
) -> (OperationRequestId, OpId) {
    match route {
        DeleteRoute::Trash => host.app().browser().delete(entries, false),
        DeleteRoute::PermanentLocal => host.app().browser().delete_permanently(entries, false),
        DeleteRoute::PermanentRemote => host.app().browser().delete_permanently(entries, true),
    }
    let req_id = host
        .app()
        .browser()
        .last_started_operation()
        .expect("deletion started");
    host.step_virtual(0.0);
    let tab = shell::tabs::shown_tab(host.app());
    let op_id = host
        .app()
        .progress_dock
        .ops
        .dock_op_for_request(tab, req_id)
        .expect("docked deletion op");
    (req_id, op_id)
}

fn assert_complete_card(host: &mut Offscreen, op_id: OpId) {
    let card_key = format!("dock-card-{op_id}");
    let op = host
        .app()
        .progress_dock
        .ops
        .dock
        .op(op_id)
        .expect("completed deletion card stays in dock");
    assert_eq!(op.title(), "Deletion complete");
    assert_eq!(op.ended(), Some(EndKind::Complete));
    assert_eq!(op.shown.icon, Some(IconName::Check));
    assert_eq!(&*op.live.percent.get(), "100%");
    assert!(
        op.shown
            .ended
            .as_ref()
            .is_some_and(|e| e.words.starts_with("closing in")),
        "expected countdown words, got {:?}",
        op.shown.ended
    );
    assert!(a11y_node_by_key(host, &format!("{card_key}-complete")).is_some());
    assert!(a11y_node_by_key(host, &format!("{card_key}-pin")).is_some());
}

#[test]
fn docked_multi_item_deletion_shows_destination_empty_footer_and_complete_card() {
    hosted(
        MODULE,
        "docked_multi_item_deletion_shows_destination_empty_footer_and_complete_card",
        |mut host| {
            let temp = tempfile::tempdir().expect("tempdir");
            let held = setup_held_host(&mut host);

            for (route, expected_dest, expected_desc) in [
                (DeleteRoute::Trash, "→ Trash", "Destination: Trash"),
                (
                    DeleteRoute::PermanentLocal,
                    "Permanent deletion",
                    "Permanent deletion",
                ),
                (
                    DeleteRoute::PermanentRemote,
                    "Deletion without Trash",
                    "Deletion without Trash",
                ),
            ] {
                let entries = file_entries(temp.path(), IMMEDIATE_ITEMS);
                let locations: Vec<Location> = entries.iter().map(|e| e.location.clone()).collect();
                let (req_id, op_id) = start_delete(&mut host, route, entries);

                let op = host
                    .app()
                    .progress_dock
                    .ops
                    .dock
                    .op(op_id)
                    .expect("dock op");
                assert_eq!(op.spec.placement, Placement::Dock);
                assert_eq!(op.spec.destination.as_deref(), Some(expected_dest));
                assert_eq!(
                    op.spec.destination_description.as_deref(),
                    Some(expected_desc)
                );
                assert_eq!(&*op.live.meta.get(), "", "initial footer left is empty");
                assert_eq!(&*op.live.percent.get(), "0%");

                let card_key = format!("dock-card-{op_id}");
                assert_eq!(
                    a11y_node_by_key(&host, &card_key),
                    Some((
                        "Deleting items".to_owned(),
                        expected_desc.to_owned(),
                        None,
                        true,
                    ))
                );

                // Item progress updates percentage without writing "N / M items" into footer meta.
                held.emit(
                    req_id,
                    OperationEvent::DeleteProgress {
                        request_id: req_id,
                        completed: 4,
                        total: IMMEDIATE_ITEMS,
                        deleted_locations: Vec::new(),
                    },
                );
                host.step_virtual(0.3);
                let op = host
                    .app()
                    .progress_dock
                    .ops
                    .dock
                    .op(op_id)
                    .expect("dock op");
                assert_eq!(&*op.live.meta.get(), "", "footer left stays empty");
                assert_eq!(&*op.live.percent.get(), "25%");
                assert_eq!(op.shown.fraction, Some(0.25));
                assert_eq!(op.shown.description, "");
                assert_eq!(
                    a11y_node_by_key(&host, &format!("{card_key}-bar")).and_then(|(_, _, v, _)| v),
                    Some("25%".to_owned())
                );

                // Multi-item deletions ignore DeleteEntriesRemoved so percentage progress stays intact.
                held.emit(
                    req_id,
                    OperationEvent::DeleteEntriesRemoved {
                        request_id: req_id,
                        removed: 500,
                    },
                );
                host.step_virtual(0.3);
                let op = host
                    .app()
                    .progress_dock
                    .ops
                    .dock
                    .op(op_id)
                    .expect("dock op");
                assert_eq!(&*op.live.meta.get(), "");
                assert_eq!(&*op.live.percent.get(), "25%");
                assert_eq!(op.shown.fraction, Some(0.25));

                held.emit(
                    req_id,
                    OperationEvent::Deleted {
                        request_id: req_id,
                        locations,
                    },
                );
                host.step_virtual(0.0);
                assert_complete_card(&mut host, op_id);

                host.step_virtual(0.0);
                host.step_virtual(5.1);
                host.step_virtual(0.5);
                assert!(host.app().progress_dock.ops.dock.op(op_id).is_none());
            }
        },
    );
}

#[test]
fn docked_single_item_deletion_shows_entries_removed_and_completes() {
    hosted(
        MODULE,
        "docked_single_item_deletion_shows_entries_removed_and_completes",
        |mut host| {
            let temp = tempfile::tempdir().expect("tempdir");
            let held = setup_held_host(&mut host);

            let folder = dir_entry(&temp.path().join("many_del"));
            let (req_id, op_id) =
                start_delete(&mut host, DeleteRoute::PermanentLocal, vec![folder.clone()]);
            host.step_virtual(0.4);
            assert!(
                host.app()
                    .progress_dock
                    .ops
                    .dock
                    .op(op_id)
                    .is_some_and(|op| op.revealed()),
                "single-item deletion reveals after 350 ms"
            );

            held.emit(
                req_id,
                OperationEvent::DeleteEntriesRemoved {
                    request_id: req_id,
                    removed: 1_234,
                },
            );
            host.step_virtual(0.0);
            let op = host
                .app()
                .progress_dock
                .ops
                .dock
                .op(op_id)
                .expect("dock op");
            assert_eq!(op.spec.destination.as_deref(), Some("Permanent deletion"));
            assert_eq!(&*op.live.meta.get(), "1,234 items deleted");
            assert_eq!(&*op.live.percent.get(), "…");
            assert_eq!(op.shown.fraction, None);
            assert_eq!(op.shown.description, "1,234 items deleted");
            assert_eq!(
                a11y_node_by_key(&host, &format!("dock-card-{op_id}-bar")).map(|(_, d, _, _)| d),
                Some("1,234 items deleted".to_owned())
            );

            held.emit(
                req_id,
                OperationEvent::Deleted {
                    request_id: req_id,
                    locations: vec![folder.location],
                },
            );
            host.step_virtual(0.0);
            assert_complete_card(&mut host, op_id);
        },
    );
}

#[test]
fn cancelled_single_item_deletion_ignores_further_entries_removed_and_removes_card() {
    hosted(
        MODULE,
        "cancelled_single_item_deletion_ignores_further_entries_removed_and_removes_card",
        |mut host| {
            let temp = tempfile::tempdir().expect("tempdir");
            let held = setup_held_host(&mut host);
            let folder = dir_entry(&temp.path().join("many_del"));
            let (req_id, op_id) =
                start_delete(&mut host, DeleteRoute::PermanentLocal, vec![folder.clone()]);
            host.step_virtual(0.4);

            held.emit(
                req_id,
                OperationEvent::DeleteEntriesRemoved {
                    request_id: req_id,
                    removed: 10,
                },
            );
            host.step_virtual(0.0);
            assert_eq!(
                &*host
                    .app()
                    .progress_dock
                    .ops
                    .dock
                    .op(op_id)
                    .expect("op")
                    .live
                    .meta
                    .get(),
                "10 items deleted"
            );

            host.runtime().update(move |app, tx| {
                assert!(app.progress_dock.ops.dock.cancel(op_id, tx));
                dock::cancel_op(app, op_id);
            });
            host.step_virtual(0.0);

            held.emit(
                req_id,
                OperationEvent::DeleteEntriesRemoved {
                    request_id: req_id,
                    removed: 99,
                },
            );
            host.step_virtual(0.3);
            assert_eq!(
                &*host
                    .app()
                    .progress_dock
                    .ops
                    .dock
                    .op(op_id)
                    .expect("op")
                    .live
                    .meta
                    .get(),
                "10 items deleted",
                "DeleteEntriesRemoved must be ignored after cancellation is requested"
            );

            held.emit(
                req_id,
                OperationEvent::Cancelled {
                    request_id: req_id,
                    result: CancelledOperation {
                        completed: Vec::new(),
                        failed: Vec::new(),
                        not_attempted: vec![folder.location],
                        affected_locations: HashSet::new(),
                    },
                },
            );
            host.step_virtual(0.0);
            assert!(host.app().progress_dock.ops.dock.op(op_id).is_none());
            assert_eq!(
                error_dialog::shown_details(host.app()).map(|d| d.2),
                Some("Operation cancelled")
            );
        },
    );
}

#[test]
fn fast_failed_unsuccessful_and_restoration_removals_never_show_deletion_complete() {
    hosted(
        MODULE,
        "fast_failed_unsuccessful_and_restoration_removals_never_show_deletion_complete",
        |mut host| {
            let temp = tempfile::tempdir().expect("tempdir");
            let held = setup_held_host(&mut host);

            // 1. Fast single-item deletion finishing before 350 ms shows no card.
            let fast = dir_entry(&temp.path().join("fast.txt"));
            let (fast_req, fast_op) =
                start_delete(&mut host, DeleteRoute::Trash, vec![fast.clone()]);
            assert!(
                !host
                    .app()
                    .progress_dock
                    .ops
                    .dock
                    .op(fast_op)
                    .expect("op")
                    .revealed()
            );
            held.emit(
                fast_req,
                OperationEvent::Deleted {
                    request_id: fast_req,
                    locations: vec![fast.location],
                },
            );
            host.step_virtual(0.0);
            assert!(host.app().progress_dock.ops.dock.op(fast_op).is_none());
            assert!(host.app().progress_dock.ops.dock.is_empty());

            // 2. Failed docked deletion removes its card and shows the error dialog.
            let (fail_req, fail_op) = start_delete(
                &mut host,
                DeleteRoute::PermanentLocal,
                file_entries(temp.path(), IMMEDIATE_ITEMS),
            );
            held.emit(
                fail_req,
                OperationEvent::Failed {
                    request_id: fail_req,
                    message: "Permission denied".into(),
                    password_failure: None,
                },
            );
            host.step_virtual(0.0);
            assert!(host.app().progress_dock.ops.dock.op(fail_op).is_none());
            assert_eq!(
                error_dialog::shown_details(host.app()).map(|d| d.2),
                Some("Unable to complete operation")
            );
            send_key(&mut host, KeyEvent::from(Key::Escape));
            host.step_virtual(0.0);

            // 3. DeletionFinished { succeeded: false } removes the card instead of completing it.
            let (unsuc_req, unsuc_op) = start_delete(
                &mut host,
                DeleteRoute::PermanentLocal,
                file_entries(temp.path(), IMMEDIATE_ITEMS),
            );
            host.runtime().update(move |app, tx| {
                let tab = shell::tabs::shown_tab(app);
                assert!(dock::on_removal_finished(
                    app,
                    tab,
                    Some(unsuc_req),
                    false,
                    tx
                ));
            });
            host.step_virtual(0.0);
            assert!(host.app().progress_dock.ops.dock.op(unsuc_op).is_none());

            // 4. Trash restoration runs in a dialog with no destination and removes on finish.
            let restore_items: Vec<RestoreTrashItem> = file_entries(temp.path(), IMMEDIATE_ITEMS)
                .into_iter()
                .enumerate()
                .map(|(i, entry)| RestoreTrashItem {
                    entry,
                    destination: temp.path().join(format!("restored-{i:02}")),
                })
                .collect();
            let locations: Vec<Location> = restore_items
                .iter()
                .map(|item| item.entry.location.clone())
                .collect();
            host.app().browser().restore(restore_items);
            let restore_req = host
                .app()
                .browser()
                .last_started_operation()
                .expect("restore started");
            host.step_virtual(0.0);
            let tab = shell::tabs::shown_tab(host.app());
            let restore_op = host
                .app()
                .progress_dock
                .ops
                .foreground_op_id(tab)
                .expect("foreground restore op");
            let op = host
                .app()
                .progress_dock
                .ops
                .dock
                .op(restore_op)
                .expect("op");
            assert_eq!(op.spec.placement, Placement::Dialog);
            assert_eq!(op.spec.destination, None);
            assert_eq!(op.spec.destination_description, None);
            held.emit(
                restore_req,
                OperationEvent::RestoreProgress {
                    request_id: restore_req,
                    completed: 4,
                    total: IMMEDIATE_ITEMS,
                    restored_location: None,
                },
            );
            host.step_virtual(0.3);
            let op = host
                .app()
                .progress_dock
                .ops
                .dock
                .op(restore_op)
                .expect("op");
            assert_eq!(&*op.live.status.get(), "25%");
            assert_eq!(&*op.live.meta.get(), "");

            held.emit(
                restore_req,
                OperationEvent::Restored {
                    request_id: restore_req,
                    locations,
                    restored: Vec::new(),
                },
            );
            host.step_virtual(0.0);
            assert!(host.app().progress_dock.ops.dock.op(restore_op).is_none());
            assert!(host.app().progress_dock.ops.dock.is_empty());
        },
    );
}
