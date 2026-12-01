// SPDX-License-Identifier: MIT

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
};

use gio::prelude::*;
use rune::{Key, KeyEvent, Mods};
use serde_json::Value;
use strata_components::{
    dialog::CLOSING_SHIELD_KEY,
    progress_dock::{EndKind, IMMEDIATE_ITEMS, Notice, OpId},
};
use strata_core::model::{ArchiveFormat, EntryKind, FileEntry, Location};
use strata_fs::{
    adapters::{FsOp, FsQuirks, Quirks},
    services::{CancelledOperation, DeleteBlocker, OperationEvent, PasteItem, TransferConflict},
    test_support::operations::HeldOperations,
};

use super::dir_entry;
use crate::{
    App, archive, conflict_dialog, error_dialog,
    host::offscreen::Offscreen,
    shell, tab_strip,
    test_support::{PATIENCE, hosted, send_key},
    transfer::{SendToTransferContext, begin_transfer, send_to, show_notice, transfer_to_chosen},
};

const MODULE: &str = "transfer::tests::window_dock";

fn file_entries(root: &Path, count: usize) -> Vec<FileEntry> {
    (0..count)
        .map(|i| {
            let mut entry = dir_entry(&root.join(format!("item-{i:02}.txt")));
            entry.kind = EntryKind::File;
            entry
        })
        .collect()
}

fn a11y_node_by_key(host: &Offscreen, key: &str) -> Option<(String, String)> {
    let tree = host.runtime_ref().accessibility_tree();
    tree.nodes
        .iter()
        .find(|(_, node)| node.author_id() == Some(key))
        .map(|(_, node)| {
            (
                node.label().unwrap_or_default().to_owned(),
                node.description().unwrap_or_default().to_owned(),
            )
        })
}

fn collect_role<'a>(node: &'a Value, role: &str, out: &mut Vec<&'a Value>) {
    for child in node["children"].as_array().map_or(&[][..], Vec::as_slice) {
        if child["role"] == role {
            out.push(child);
        }
        collect_role(child, role, out);
    }
}

fn has_closing_shield(host: &Offscreen) -> bool {
    host.runtime_ref()
        .elements()
        .iter()
        .any(|el| el.key.as_deref() == Some(CLOSING_SHIELD_KEY))
}

fn wait_for_closing_shield_to_clear(host: &mut Offscreen) {
    assert!(
        has_closing_shield(host),
        "closing shield mounts while the dismissed dialog fades out"
    );
    for _ in 0..30 {
        let _ = host.step_virtual(1.0 / 60.0);
        if !has_closing_shield(host) {
            return;
        }
    }
    panic!("closing shield did not unmount after the dialog exit fade");
}

fn click_key(host: &mut Offscreen, key: &str) {
    let elements = host.runtime().elements();
    let drawn = elements
        .iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("element {key} is drawn"));
    let [x, y, w, h] = drawn.visible;
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    host.runtime().pointer_move(cx, cy);
    host.runtime().pointer_down(cx, cy);
    host.step_virtual(0.0);
    host.runtime().pointer_up(cx, cy);
    host.step_virtual(0.0);
}

fn click_dialog_button(host: &mut Offscreen, label: &str) {
    host.step_virtual(0.0);
    let tree = host.tree();
    let mut dialogs = Vec::new();
    collect_role(&tree, "dialog", &mut dialogs);
    let dialog = dialogs.first().expect("open dialog");
    let mut buttons = Vec::new();
    collect_role(dialog, "button", &mut buttons);
    collect_role(dialog, "default-button", &mut buttons);
    let key = buttons
        .iter()
        .find(|button| button["name"] == label)
        .and_then(|button| button["key"].as_str())
        .unwrap_or_else(|| panic!("no dialog button named {label:?}"))
        .to_owned();
    click_key(host, &key);
}

fn press_ctrl(host: &mut Offscreen, ch: char) {
    send_key(
        host,
        KeyEvent {
            key: Key::Command(ch),
            mods: Mods {
                ctrl: true,
                cmd: true,
                ..Mods::default()
            },
        },
    );
    host.step_virtual(0.0);
}

fn wait_listed(host: &mut Offscreen, location: &Location) {
    let ok = host.run_until(PATIENCE, |h| {
        h.app().browser().location_at(0).as_ref() == Some(location)
            && h.app().browser().column_entry_counts(0).is_some()
    });
    assert!(ok, "expected {location:?} to be listed");
    host.step_virtual(0.0);
}

#[test]
fn running_completed_and_pinned_cards_stay_visible_across_tab_switches() {
    hosted(
        MODULE,
        "running_completed_and_pinned_cards_stay_visible_across_tab_switches",
        |mut host| {
            let temp = tempfile::tempdir().expect("tempdir");
            let tab1_dir = temp.path().join("tab1");
            let tab2_dir = temp.path().join("tab2");
            std::fs::create_dir_all(&tab1_dir).expect("tab1");
            std::fs::create_dir_all(&tab2_dir).expect("tab2");
            std::fs::write(tab1_dir.join("payload.bin"), b"data").expect("payload");

            let tab1_loc = Location::local(&tab1_dir);
            let tab2_loc = Location::local(&tab2_dir);
            host.app().open(tab1_loc.clone());
            wait_listed(&mut host, &tab1_loc);

            let held = Rc::new(HeldOperations::default());
            host.app().browser().set_operation_provider(held.clone());
            let tab1 = shell::tabs::shown_tab(host.app());

            let entry = file_entries(&tab1_dir, 1);
            let dest_for_compress = tab1_loc.clone();
            host.runtime().update(move |app: &mut App, _| {
                archive::prepare_compression(app, dest_for_compress.clone());
                app.browser.compress(
                    entry,
                    dest_for_compress,
                    "bundle".into(),
                    TransferConflict::FailIfExists,
                    ArchiveFormat::Zip,
                    None,
                );
            });
            let req_id = host
                .app()
                .browser()
                .last_started_operation()
                .expect("compress started");
            host.step_virtual(0.0);
            host.step_virtual(0.4);
            let op_id = host
                .app()
                .progress_dock
                .ops
                .dock_op_for_request(tab1, req_id)
                .expect("docked compress op");
            let card_key = format!("dock-card-{op_id}");
            assert!(
                a11y_node_by_key(&host, "dock").is_some(),
                "dock present on Tab 1"
            );
            assert!(
                a11y_node_by_key(&host, &card_key).is_some(),
                "card present on Tab 1"
            );

            // Ctrl+T switches to a new tab; the dock and running card must stay visible.
            press_ctrl(&mut host, 't');
            let tab2 = shell::tabs::shown_tab(host.app());
            assert_ne!(tab2, tab1, "Ctrl+T opened and switched to Tab 2");
            host.app().open(tab2_loc.clone());
            wait_listed(&mut host, &tab2_loc);
            host.step_virtual(0.0);

            assert!(
                a11y_node_by_key(&host, "dock").is_some(),
                "Operations dock stays visible after Ctrl+T"
            );
            assert!(
                a11y_node_by_key(&host, &card_key).is_some(),
                "running compress card stays visible on Tab 2"
            );

            // Live progress from parked Tab 1 updates the dock card immediately while Tab 2 is active.
            held.emit(
                req_id,
                OperationEvent::ArchiveProgress {
                    request_id: req_id,
                    completed: 2,
                    total: 4,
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
            assert_eq!(&*op.live.percent.get(), "50%");
            assert_eq!(&*op.live.meta.get(), "2 / 4 files");

            #[cfg(feature = "qa")]
            for (_, accounted) in shell::hidden_tabs(host.app()) {
                assert!(
                    accounted,
                    "parked Tab 1 held-event accounting remains valid"
                );
            }

            // Completion from parked Tab 1 turns the card into "Compression complete" without
            // navigating Tab 2 away from tab2_dir.
            let archive_path = tab1_dir.join("bundle.zip");
            std::fs::write(&archive_path, b"zip").expect("archive file");
            held.emit(
                req_id,
                OperationEvent::Compressed {
                    request_id: req_id,
                    archive_name: "bundle.zip".into(),
                    archive: Location::local(&archive_path),
                    original: None,
                    placed: None,
                },
            );
            host.step_virtual(0.0);
            let op = host
                .app()
                .progress_dock
                .ops
                .dock
                .op(op_id)
                .expect("completed card");
            assert_eq!(op.title(), "Compression complete");
            assert_eq!(op.ended(), Some(EndKind::Complete));
            assert_eq!(
                host.app().browser().active_location(),
                Some(tab2_loc.clone()),
                "parked Tab 1 compression completion must not hijack Tab 2's location"
            );

            // Pin the completed card on Tab 2, advance past the 5s auto-dismiss, and switch tabs.
            click_key(&mut host, &format!("{card_key}-pin"));
            host.step_virtual(6.0);
            assert!(
                host.app().progress_dock.ops.dock.op(op_id).is_some(),
                "pinned card survives past countdown"
            );

            // Switching back to Tab 1 keeps the pinned card visible.
            host.runtime().update(move |app, tx| {
                shell::tabs::show(app, tab1, tx);
            });
            host.step_virtual(0.0);
            assert!(a11y_node_by_key(&host, &card_key).is_some());

            // Switching back to Tab 2 and closing Tab 1 keeps the completed/pinned card visible.
            host.runtime().update(move |app, tx| {
                shell::tabs::show(app, tab2, tx);
                assert!(tab_strip::close(app, tab1, tx), "idle Tab 1 closes cleanly");
            });
            host.step_virtual(0.0);
            assert!(
                host.app().progress_dock.ops.dock.op(op_id).is_some(),
                "completed/pinned card remains in the window dock after its originating tab closes"
            );
            assert!(a11y_node_by_key(&host, &card_key).is_some());
        },
    );
}

#[test]
fn operations_from_two_tabs_stack_and_cancel_routes_to_origin_tab() {
    hosted(
        MODULE,
        "operations_from_two_tabs_stack_and_cancel_routes_to_origin_tab",
        |mut host| {
            let temp = tempfile::tempdir().expect("tempdir");
            let tab1_dir = temp.path().join("tab1");
            let tab2_dir = temp.path().join("tab2");
            let dest1 = temp.path().join("dest1");
            std::fs::create_dir_all(&tab1_dir).expect("tab1");
            std::fs::create_dir_all(&tab2_dir).expect("tab2");
            std::fs::create_dir_all(&dest1).expect("dest1");

            let held1 = Rc::new(HeldOperations::default());
            host.app().browser().set_operation_provider(held1.clone());
            host.step_virtual(0.0);
            let tab1 = shell::tabs::shown_tab(host.app());

            // Start a docked copy on Tab 1 (gets OperationRequestId(1) on Tab 1's Browser).
            let copy_items: Vec<PasteItem> = file_entries(&tab1_dir, IMMEDIATE_ITEMS)
                .into_iter()
                .map(|entry| PasteItem {
                    source: entry.location,
                    conflict: TransferConflict::FailIfExists,
                    target_name: None,
                })
                .collect();
            host.app()
                .browser()
                .transfer(Location::local(&dest1), copy_items, false, false);
            let req1 = host
                .app()
                .browser()
                .last_started_operation()
                .expect("Tab 1 copy started");
            host.step_virtual(0.0);
            let op1 = host
                .app()
                .progress_dock
                .ops
                .dock_op_for_request(tab1, req1)
                .expect("Tab 1 docked op");

            // Open Tab 2 and attach its own HeldOperations; start a docked delete on Tab 2
            // (also gets OperationRequestId(1) on Tab 2's Browser).
            let held2 = Rc::new(HeldOperations::default());
            let held2_provider = held2.clone();
            let tab2_loc = Location::local(&tab2_dir);
            host.runtime().update(move |app, tx| {
                shell::tabs::open(app, Some(tab2_loc), 1, tx);
                app.browser.set_operation_provider(held2_provider);
            });
            host.step_virtual(0.0);
            let tab2 = shell::tabs::shown_tab(host.app());
            assert_ne!(tab2, tab1);

            let del_entries = file_entries(&tab2_dir, IMMEDIATE_ITEMS);
            let del_locations: Vec<Location> =
                del_entries.iter().map(|e| e.location.clone()).collect();
            host.app().browser().delete_permanently(del_entries, false);
            let req2 = host
                .app()
                .browser()
                .last_started_operation()
                .expect("Tab 2 delete started");
            host.step_virtual(0.0);
            let op2 = host
                .app()
                .progress_dock
                .ops
                .dock_op_for_request(tab2, req2)
                .expect("Tab 2 docked op");

            assert_ne!(op1, op2, "window dock assigns distinct OpIds");
            assert!(
                a11y_node_by_key(&host, &format!("dock-card-{op1}")).is_some()
                    && a11y_node_by_key(&host, &format!("dock-card-{op2}")).is_some(),
                "cards from Tab 1 and Tab 2 stack simultaneously in one window dock"
            );

            // Closing busy Tab 1 is refused while its docked operation is running.
            assert!(shell::tabs::is_busy(host.app(), tab1));
            assert!(shell::tabs::is_busy(host.app(), tab2));
            host.runtime().update(move |app, tx| {
                assert!(!tab_strip::close(app, tab1, tx));
            });
            host.step_virtual(0.0);
            assert_eq!(
                error_dialog::shown_details(host.app()).map(|d| d.2),
                Some("File operations are still active")
            );
            send_key(&mut host, KeyEvent::from(Key::Escape));
            host.step_virtual(0.0);
            wait_for_closing_shield_to_clear(&mut host);

            // Clicking Cancel on Tab 1's card while Tab 2 is active cancels ONLY Tab 1's browser op.
            click_key(&mut host, &format!("dock-card-{op1}-cancel"));
            assert!(
                held1.cancelled(req1),
                "cancelling Tab 1's card cancels Tab 1's operation"
            );
            assert!(
                !held2.cancelled(req2),
                "cancelling Tab 1's card must not cancel Tab 2's operation"
            );

            held1.emit(
                req1,
                OperationEvent::Cancelled {
                    request_id: req1,
                    result: CancelledOperation {
                        completed: Vec::new(),
                        failed: Vec::new(),
                        not_attempted: Vec::new(),
                        affected_locations: HashSet::new(),
                    },
                },
            );
            host.step_virtual(0.0);
            assert!(host.app().progress_dock.ops.dock.op(op1).is_none());
            assert!(host.app().progress_dock.ops.dock.op(op2).is_some());
            assert_eq!(
                error_dialog::shown_details(host.app()).map(|d| d.2),
                Some("Operation cancelled")
            );
            send_key(&mut host, KeyEvent::from(Key::Escape));
            host.step_virtual(0.0);

            // Tab 2's operation still completes cleanly.
            held2.emit(
                req2,
                OperationEvent::Deleted {
                    request_id: req2,
                    locations: del_locations,
                },
            );
            host.step_virtual(0.0);
            let completed = host
                .app()
                .progress_dock
                .ops
                .dock
                .op(op2)
                .expect("Tab 2 complete card");
            assert_eq!(completed.title(), "Deletion complete");
            assert_eq!(completed.ended(), Some(EndKind::Complete));
        },
    );
}

#[test]
fn parked_tab_delete_blocker_opens_immediately_and_show_in_folder_reveals_in_active_tab() {
    hosted(
        MODULE,
        "parked_tab_delete_blocker_opens_immediately_and_show_in_folder_reveals_in_active_tab",
        |mut host| {
            let temp = tempfile::tempdir().expect("tempdir");
            let tab1_dir = temp.path().join("tab1");
            let tab2_dir = temp.path().join("tab2");
            let root = tab1_dir.join("to-delete");
            let nested = root.join("nested");
            std::fs::create_dir_all(&nested).expect("nested");
            std::fs::write(nested.join("blocked.txt"), b"keep").expect("blocker");
            std::fs::create_dir_all(&tab2_dir).expect("tab2");
            std::fs::write(tab2_dir.join("other.txt"), b"other").expect("other");

            let tab1_loc = Location::local(&tab1_dir);
            let tab2_loc = Location::local(&tab2_dir);
            host.app().open(tab1_loc.clone());
            wait_listed(&mut host, &tab1_loc);

            let held1 = Rc::new(HeldOperations::default());
            host.app().browser().set_operation_provider(held1.clone());
            let tab1 = shell::tabs::shown_tab(host.app());

            // Start a docked deletion on Tab 1 and reveal its card.
            host.app().browser().delete(vec![dir_entry(&root)], false);
            let req1 = host
                .app()
                .browser()
                .last_started_operation()
                .expect("Tab 1 delete started");
            host.step_virtual(0.0);
            host.step_virtual(0.4);
            let op1 = host
                .app()
                .progress_dock
                .ops
                .dock_op_for_request(tab1, req1)
                .expect("docked deletion op");
            assert!(
                host.app()
                    .progress_dock
                    .ops
                    .dock
                    .op(op1)
                    .is_some_and(|op| op.revealed())
            );

            // Open Tab 2 at tab2_dir, parking Tab 1.
            let tab2_open = tab2_loc.clone();
            host.runtime().update(move |app, tx| {
                shell::tabs::open(app, Some(tab2_open), 1, tx);
            });
            wait_listed(&mut host, &tab2_loc);
            let tab2 = shell::tabs::shown_tab(host.app());
            assert_ne!(tab2, tab1);

            // Emit a DeleteBlocker completion error from parked Tab 1 while Tab 2 is active.
            let blocker = DeleteBlocker {
                root: root.clone(),
                child: PathBuf::from("nested/blocked.txt"),
                one_of_several: false,
            };
            held1.emit(
                req1,
                OperationEvent::CompletedWithErrors {
                    request_id: req1,
                    deleted_locations: Vec::new(),
                    retryable_locations: Vec::new(),
                    has_non_retryable_failures: true,
                    message: "to-delete/nested/blocked.txt: Permission denied".into(),
                    blocker: Some(blocker),
                },
            );
            host.step_virtual(0.0);

            // Dock card is dismissed and the error dialog opens IMMEDIATELY on Tab 2.
            assert!(host.app().progress_dock.ops.dock.op(op1).is_none());
            assert_eq!(
                error_dialog::shown_details(host.app()).map(|d| d.2),
                Some("Completed with errors"),
                "parked tab delete blocker opens immediately while Tab 2 is active"
            );

            // Clicking "Show in Folder" reveals and selects the blocker in active Tab 2.
            click_dialog_button(&mut host, "Show in Folder");
            let expected_dir = Location::local(&nested);
            let expected_item = Location::local(nested.join("blocked.txt"));
            let revealed = host.run_until(PATIENCE, |h| {
                h.app().browser().active_location().as_ref() == Some(&expected_dir)
                    && h.app()
                        .browser()
                        .focused_item()
                        .is_some_and(|(_, _, entry)| entry.location == expected_item)
            });
            assert!(revealed, "Show in Folder reveals blocker in active Tab 2");

            // Switching back to Tab 1 must NOT re-open the error dialog.
            host.runtime().update(move |app, tx| {
                shell::tabs::show(app, tab1, tx);
            });
            host.step_virtual(0.0);
            assert_eq!(
                error_dialog::shown_details(host.app()),
                None,
                "switching back to Tab 1 must not re-open the already-shown error dialog"
            );
        },
    );
}

#[test]
fn status_notices_and_parked_send_to_notice_stay_visible_across_tab_switches() {
    hosted(
        MODULE,
        "status_notices_and_parked_send_to_notice_stay_visible_across_tab_switches",
        |mut host| {
            let temp = tempfile::tempdir().expect("tempdir");
            let src_dir = temp.path().join("src");
            let dst_dir = temp.path().join("dst");
            std::fs::create_dir_all(&src_dir).expect("src");
            std::fs::create_dir_all(&dst_dir).expect("dst");
            let file = src_dir.join("photo.jpg");
            std::fs::write(&file, b"img").expect("photo");

            let tab1 = shell::tabs::shown_tab(host.app());
            let held1 = Rc::new(HeldOperations::default());
            host.app().browser().set_operation_provider(held1.clone());
            host.step_virtual(0.0);

            // 1. A status notice posted on Tab 1 stays visible after switching to Tab 2.
            host.runtime().update(|app, tx| {
                show_notice(app, Notice::new("Synced with Drive").shown_for(4.0), tx);
            });
            host.step_virtual(0.0);
            assert!(
                host.app()
                    .progress_dock
                    .ops
                    .dock
                    .notices()
                    .any(|n| n.notice.text == "Synced with Drive")
            );
            press_ctrl(&mut host, 't');
            let tab2 = shell::tabs::shown_tab(host.app());
            assert_ne!(tab2, tab1);
            host.step_virtual(0.0);
            assert!(
                host.app()
                    .progress_dock
                    .ops
                    .dock
                    .notices()
                    .any(|n| n.notice.text == "Synced with Drive"),
                "status notice remains visible after Ctrl+T"
            );

            // 2. A fast Send-to started on Tab 1 finishes while Tab 2 is active and immediately
            // posts its 2-second notice in the window dock.
            host.runtime().update(move |app, tx| {
                shell::tabs::show(app, tab1, tx);
            });
            host.step_virtual(0.0);
            let dst_loc = Location::local(&dst_dir);
            let file_loc = Location::local(&file);
            host.runtime().update(move |app, _| {
                send_to(
                    app,
                    dst_loc,
                    vec![file_loc],
                    SendToTransferContext {
                        device_name: "Kingston".into(),
                    },
                );
            });
            let started = host.run_until(PATIENCE, |h| {
                h.app().browser().last_started_operation().is_some()
            });
            assert!(started, "Send to started on Tab 1");
            let req1 = host
                .app()
                .browser()
                .last_started_operation()
                .expect("Send to request id");

            // Switch to Tab 2 before the 350ms reveal delay, then finish the copy on Tab 1.
            host.runtime().update(move |app, tx| {
                shell::tabs::show(app, tab2, tx);
            });
            host.step_virtual(0.0);
            held1.emit(
                req1,
                OperationEvent::Pasted {
                    request_id: req1,
                    locations: vec![Location::local(dst_dir.join("photo.jpg"))],
                },
            );
            host.step_virtual(0.0);
            assert!(
                host.app()
                    .progress_dock
                    .ops
                    .dock
                    .notices()
                    .any(|n| n.notice.text == "Copied to Kingston"),
                "fast Send to from parked Tab 1 immediately posts notice while Tab 2 is active"
            );
        },
    );
}

#[test]
fn parked_tab_preparing_copy_card_stays_visible_and_cancels_from_other_tab() {
    hosted(
        MODULE,
        "parked_tab_preparing_copy_card_stays_visible_and_cancels_from_other_tab",
        |mut host| {
            let fixture = tempfile::tempdir().expect("slow fixture");
            let source = fixture.path().join("source/notes.txt");
            let disk = fixture.path().join("disk");
            std::fs::create_dir_all(&disk).expect("disk");
            std::fs::create_dir_all(fixture.path().join("source")).expect("source");
            std::fs::write(&source, b"notes").expect("notes");

            let (release, held) = mpsc::channel::<()>();
            let answered = Arc::new(AtomicBool::new(false));
            let looked_up = answered.clone();
            let _quirks = FsQuirks::install(
                &disk,
                Quirks {
                    before: vec![(
                        FsOp::Stat,
                        "notes.txt",
                        0,
                        Box::new(move || {
                            let _ = held.recv();
                            looked_up.store(true, Ordering::SeqCst);
                        }),
                    )],
                    ..Quirks::ext4()
                },
            );

            let tab1 = shell::tabs::shown_tab(host.app());
            let dest_loc = Location::local(&disk);
            let src_loc = Location::local(&source);
            host.runtime().update(move |app, _| {
                begin_transfer(app, dest_loc, vec![src_loc], false);
            });
            host.step_virtual(0.0);
            let op_id: OpId = host.app().transfer.preparing[0].op_id;
            let cancellable = host.app().transfer.preparing[0].cancellable.clone();
            host.step_virtual(0.4);
            assert!(
                host.app()
                    .progress_dock
                    .ops
                    .dock
                    .op(op_id)
                    .is_some_and(|op| op.revealed()),
                "preparing copy card reveals on Tab 1"
            );

            // Switch to Tab 2 via Ctrl+T: preparing card stays visible in the window dock.
            press_ctrl(&mut host, 't');
            let tab2 = shell::tabs::shown_tab(host.app());
            assert_ne!(tab2, tab1);
            host.step_virtual(0.0);
            assert!(
                a11y_node_by_key(&host, &format!("dock-card-{op_id}")).is_some(),
                "preparing copy card stays visible after Ctrl+T"
            );
            assert!(shell::tabs::is_busy(host.app(), tab1));

            // Cancel Tab 1's preparing card while Tab 2 is active.
            click_key(&mut host, &format!("dock-card-{op_id}-cancel"));
            assert!(
                cancellable.is_cancelled(),
                "Tab 1 preparing probe is cancelled"
            );
            assert!(host.app().progress_dock.ops.dock.op(op_id).is_none());
            assert!(!shell::tabs::is_busy(host.app(), tab1));

            let _ = release.send(());
            assert!(host.run_until(PATIENCE, |_| answered.load(Ordering::SeqCst)));
            while host.turn() {}
            assert!(
                !disk.join("notes.txt").exists(),
                "cancelled probe copies nothing"
            );
            assert!(!conflict_dialog::is_open(host.app()));
            assert!(error_dialog::shown_details(host.app()).is_none());
        },
    );
}

#[test]
fn parked_tab_transfer_reveal_suppresses_deferred_navigate_if_unrevealed() {
    hosted(
        MODULE,
        "parked_tab_transfer_reveal_suppresses_deferred_navigate_if_unrevealed",
        |mut host| {
            let temp = tempfile::tempdir().expect("tempdir");
            let root = temp.path().join("root");
            let dest = root.join("dest");
            let tab2_dir = temp.path().join("tab2");
            std::fs::create_dir_all(&dest).expect("dest");
            std::fs::create_dir_all(&tab2_dir).expect("tab2");
            let src_file = root.join("move_me.txt");
            std::fs::write(&src_file, b"hello").expect("src_file");

            let root_loc = Location::local(&root);
            let dest_loc = Location::local(&dest);
            let tab2_loc = Location::local(&tab2_dir);
            host.app().open(root_loc.clone());
            wait_listed(&mut host, &root_loc);

            let held1 = Rc::new(HeldOperations::default());
            host.app().browser().set_operation_provider(held1.clone());
            let tab1 = shell::tabs::shown_tab(host.app());

            // Start a foreground "Move to…" into child folder `dest` on Tab 1.
            // This arms `pending_navigate = Some(dest)` and `reveal = true`.
            let dest_for_move = dest_loc.clone();
            let src_loc = Location::local(&src_file);
            host.runtime().update(move |app: &mut App, _| {
                transfer_to_chosen(app, dest_for_move, vec![src_loc], true);
            });
            let started = host.run_until(PATIENCE, |h| {
                h.app().browser().last_started_operation().is_some()
            });
            assert!(started, "Move to… started on Tab 1");
            let req1 = host
                .app()
                .browser()
                .last_started_operation()
                .expect("Move to… request id");

            // Park Tab 1 by opening Tab 2 before the 350ms progress dialog reveal delay.
            let tab2_open = tab2_loc.clone();
            host.runtime().update(move |app, tx| {
                shell::tabs::open(app, Some(tab2_open), 1, tx);
            });
            wait_listed(&mut host, &tab2_loc);
            assert_ne!(shell::tabs::shown_tab(host.app()), tab1);

            // Finish the foreground move while Tab 1 is parked: Browser emits TransferReveal
            // (held in Tab 1) followed by TransferCompleted (handled at window scope).
            let moved_path = dest.join("move_me.txt");
            std::fs::rename(&src_file, &moved_path).expect("move file");
            let moved_loc = Location::local(&moved_path);
            held1.emit(
                req1,
                OperationEvent::Pasted {
                    request_id: req1,
                    locations: vec![moved_loc.clone()],
                },
            );
            host.step_virtual(0.0);

            // Parked Tab 1 must NOT have navigated away from `root` prematurely.
            assert_eq!(
                shell::tabs::tab_browser(host.app(), tab1)
                    .and_then(|browser| browser.location_at(0)),
                Some(root_loc.clone()),
                "deferred navigate_if_unrevealed must not reset parked Tab 1 before TransferReveal"
            );
            #[cfg(feature = "qa")]
            for (_, accounted) in shell::hidden_tabs(host.app()) {
                assert!(accounted, "deferred navigate_if_unrevealed stays accounted");
            }

            // Returning to Tab 1 replays TransferReveal FIRST (clearing pending_navigate and
            // descending into `dest` at depth 1), so column 0 stays at `root` and `move_me.txt`
            // is selected inside column 1 (`dest`).
            host.runtime().update(move |app, tx| {
                shell::tabs::show(app, tab1, tx);
            });
            let revealed = host.run_until(PATIENCE, |h| {
                h.app().browser().location_at(0).as_ref() == Some(&root_loc)
                    && h.app().browser().location_at(1).as_ref() == Some(&dest_loc)
                    && h.app()
                        .browser()
                        .focused_item()
                        .is_some_and(|(depth, _, entry)| depth == 1 && entry.location == moved_loc)
            });
            assert!(
                revealed,
                "TransferReveal should run before deferred navigate_if_unrevealed, keeping depth 0 = root and revealing move_me.txt in depth 1 = dest"
            );
        },
    );
}

#[test]
fn parked_tab_non_password_archive_failure_clears_stale_pending_navigate() {
    hosted(
        MODULE,
        "parked_tab_non_password_archive_failure_clears_stale_pending_navigate",
        |mut host| {
            let temp = tempfile::tempdir().expect("tempdir");
            let src_dir = temp.path().join("src");
            let chosen_dest = temp.path().join("chosen_dest");
            let tab2_dir = temp.path().join("tab2");
            std::fs::create_dir_all(&src_dir).expect("src");
            std::fs::create_dir_all(&chosen_dest).expect("chosen_dest");
            std::fs::create_dir_all(&tab2_dir).expect("tab2");
            let first_tar = src_dir.join("first.tar");
            let second_tar = src_dir.join("second.tar");
            std::fs::write(&first_tar, b"corrupt").expect("first.tar");
            std::fs::write(&second_tar, b"ok").expect("second.tar");

            let src_loc = Location::local(&src_dir);
            let chosen_loc = Location::local(&chosen_dest);
            let tab2_loc = Location::local(&tab2_dir);
            host.app().open(src_loc.clone());
            wait_listed(&mut host, &src_loc);

            let held1 = Rc::new(HeldOperations::default());
            host.app().browser().set_operation_provider(held1.clone());
            let tab1 = shell::tabs::shown_tab(host.app());

            let make_tar_entry = |path: &Path| {
                let mut entry = dir_entry(path);
                entry.kind = EntryKind::File;
                entry
            };

            // Start "Extract to…" on a .tar archive (no password support -> no password retry).
            let first_entry = make_tar_entry(&first_tar);
            let chosen_for_extract = chosen_loc.clone();
            host.runtime().update(move |app: &mut App, tx| {
                archive::extract_to_chosen(app, first_entry, chosen_for_extract, tx);
            });
            let req1 = host
                .app()
                .browser()
                .last_started_operation()
                .expect("first extraction started");

            // Park Tab 1 by opening Tab 2 before the progress dialog reveals.
            let tab2_open = tab2_loc.clone();
            host.runtime().update(move |app, tx| {
                shell::tabs::open(app, Some(tab2_open), 1, tx);
            });
            wait_listed(&mut host, &tab2_loc);
            assert_ne!(shell::tabs::shown_tab(host.app()), tab1);

            // Fail the foreground .tar extraction while Tab 1 is parked.
            held1.emit(
                req1,
                OperationEvent::Failed {
                    request_id: req1,
                    message: "Corrupt archive".into(),
                    password_failure: None,
                },
            );
            host.step_virtual(0.0);
            assert_eq!(
                error_dialog::shown_details(host.app()).map(|d| d.2),
                Some("Unable to complete operation"),
                "non-password archive failure on parked tab opens error dialog immediately"
            );
            send_key(&mut host, KeyEvent::from(Key::Escape));
            host.step_virtual(0.0);

            // Switch back to Tab 1 and run an unrelated "Extract here" on second.tar.
            host.runtime().update(move |app, tx| {
                shell::tabs::show(app, tab1, tx);
            });
            wait_listed(&mut host, &src_loc);

            let second_entry = make_tar_entry(&second_tar);
            host.runtime().update(move |app: &mut App, tx| {
                archive::extract_entry(app, second_entry, tx);
            });
            let req2 = host
                .app()
                .browser()
                .last_started_operation()
                .expect("second extraction started");
            assert_ne!(req2, req1);

            let extracted_file = src_dir.join("extracted.txt");
            std::fs::write(&extracted_file, b"done").expect("extracted.txt");
            held1.emit(
                req2,
                OperationEvent::Extracted {
                    request_id: req2,
                    first_name: Some("extracted.txt".into()),
                    created: vec![Location::local(&extracted_file)],
                },
            );
            host.step_virtual(0.0);

            // Tab 1 must stay in `src_dir` and NOT navigate to the stale `chosen_dest`.
            assert_eq!(
                host.app().browser().active_location(),
                Some(src_loc),
                "stale pending_navigate from failed parked Extract to… must be cleared"
            );
        },
    );
}
