// SPDX-License-Identifier: MIT

use std::{collections::HashSet, path::PathBuf, rc::Rc};

use rune::{Key, KeyEvent};
use strata_components::{
    dialog::CLOSING_SHIELD_KEY,
    progress_dock::{EndKind, IMMEDIATE_ITEMS},
};
use strata_core::model::{ArchiveFormat, EntryKind, Location};
use strata_fs::{
    services::{CancelledOperation, DeleteBlocker, OperationEvent, PasteItem, TransferConflict},
    test_support::operations::HeldOperations,
};

use super::{
    a11y_node, click_key, collect_role, ctrl, dir_entry, dock_op, dock_op_for, file_entries,
    last_op, wait_listed,
};
use crate::{
    App, archive, error_dialog,
    host::offscreen::Offscreen,
    shell, tab_strip,
    test_support::{PATIENCE, hosted, send_key},
    transfer::{SendToTransferContext, send_to, transfer_to_chosen},
};

const MODULE: &str = "transfer::tests::window_dock";

fn show_tab(host: &mut Offscreen, tab: crate::slots::TabKey) {
    host.runtime().update(move |app, tx| {
        shell::tabs::show(app, tab, tx);
    });
    host.step_virtual(0.0);
}

fn click_dialog_button(host: &mut Offscreen, label: &str) {
    host.step_virtual(0.0);
    let tree = host.tree();
    let (mut dialogs, mut btns) = (Vec::new(), Vec::new());
    collect_role(&tree, "dialog", &mut dialogs);
    let dlg = dialogs.first().expect("dialog");
    collect_role(dlg, "button", &mut btns);
    collect_role(dlg, "default-button", &mut btns);
    let key = btns
        .iter()
        .find(|b| b["name"] == label)
        .and_then(|b| b["key"].as_str())
        .expect(label)
        .to_owned();
    click_key(host, &key);
}

#[test]
fn a_compression_docked_before_its_worker_started_still_gets_its_card() {
    hosted(
        MODULE,
        "a_compression_docked_before_its_worker_started_still_gets_its_card",
        |mut host| {
            let temp = tempfile::tempdir().expect("tempdir");
            let folder = Location::local(temp.path());
            host.app().open(folder.clone());
            wait_listed(&mut host, &folder);
            let held = Rc::new(HeldOperations::default());
            held.late_archive_start.set(true);
            host.app().browser().set_operation_provider(held.clone());
            let tab = shell::tabs::shown_tab(host.app());

            let entries = file_entries(temp.path(), 1);
            host.runtime().update(move |app: &mut App, _| {
                archive::prepare_compression(app, folder.clone());
                app.browser.compress(
                    entries,
                    folder,
                    "bundle".into(),
                    TransferConflict::FailIfExists,
                    ArchiveFormat::Zip,
                    None,
                );
                assert!(crate::transfer::dock_foreground_if_backgroundable(app, tab));
            });
            let request_id = last_op(&host);
            held.emit(
                request_id,
                OperationEvent::ArchiveStarted {
                    request_id,
                    total: 1,
                },
            );
            host.step_virtual(0.0);
            host.step_virtual(0.4);

            let card = host
                .app()
                .progress_dock
                .ops
                .dock_op_for_request(tab, request_id)
                .expect("the compression has no card");
            assert!(a11y_node(&host, &format!("dock-card-{card}")).is_some());
        },
    );
}

#[test]
fn dock_cards_notices_and_two_tab_stacking_survive_tab_switches_and_route_cancel() {
    hosted(
        MODULE,
        "dock_cards_notices_and_two_tab_stacking_survive_tab_switches_and_route_cancel",
        run_window_dock,
    );
}

fn run_window_dock(mut host: Offscreen) {
    let temp = tempfile::tempdir().expect("tempdir");
    let (d1, d2, dst1) = (
        temp.path().join("t1"),
        temp.path().join("t2"),
        temp.path().join("dst1"),
    );
    for d in [&d1, &d2, &dst1] {
        std::fs::create_dir_all(d).expect("dir");
    }
    let photo = d1.join("photo.jpg");
    std::fs::write(&photo, b"img").expect("photo");

    let (l1, l2) = (Location::local(&d1), Location::local(&d2));
    host.app().open(l1.clone());
    wait_listed(&mut host, &l1);
    let held1 = Rc::new(HeldOperations::default());
    host.app().browser().set_operation_provider(held1.clone());
    let tab1 = shell::tabs::shown_tab(host.app());

    // 1. Running compress card persists across Ctrl+T, updates & completes from parked Tab 1; pin survives tab close.
    let entry = file_entries(&d1, 1);
    let l1c = l1.clone();
    host.runtime().update(move |app: &mut App, _| {
        archive::prepare_compression(app, l1c.clone());
        app.browser.compress(
            entry,
            l1c,
            "bundle".into(),
            TransferConflict::FailIfExists,
            ArchiveFormat::Zip,
            None,
        );
    });
    let comp_req = last_op(&host);
    host.step_virtual(0.0);
    host.step_virtual(0.4);
    let comp_op = dock_op_for(&host, tab1, comp_req);
    let card_key = format!("dock-card-{comp_op}");

    send_key(
        &mut host,
        KeyEvent {
            key: Key::Command('t'),
            mods: ctrl(),
        },
    );
    host.step_virtual(0.0);
    let tab2 = shell::tabs::shown_tab(host.app());
    host.app().open(l2.clone());
    assert!(host.run_until(PATIENCE, |h| {
        h.app().browser().active_location().as_ref() == Some(&l2)
            && h.app().browser().column_entry_counts(0).is_some()
    }));
    host.step_virtual(0.0);
    assert!(a11y_node(&host, &card_key).is_some());

    held1.emit(
        comp_req,
        OperationEvent::ArchiveProgress {
            request_id: comp_req,
            completed: 2,
            total: 4,
        },
    );
    host.step_virtual(0.3);
    assert_eq!(
        &*dock_op(&host, comp_op).expect("op").live.percent.get(),
        "50%"
    );

    let zip = d1.join("bundle.zip");
    std::fs::write(&zip, b"zip").expect("zip");
    held1.emit(
        comp_req,
        OperationEvent::Compressed {
            request_id: comp_req,
            archive_name: "bundle.zip".into(),
            archive: Location::local(&zip),
            original: None,
            placed: None,
        },
    );
    host.step_virtual(0.0);
    assert_eq!(
        (
            dock_op(&host, comp_op).expect("done").ended(),
            host.app().browser().active_location()
        ),
        (Some(EndKind::Complete), Some(l2))
    );
    click_key(&mut host, &format!("{card_key}-pin"));
    host.step_virtual(6.0);
    assert!(dock_op(&host, comp_op).is_some());

    // 2. Fast Send-to from parked Tab 1 posts notice while Tab 2 is active.
    show_tab(&mut host, tab1);
    let (dst1_l, photo_l) = (Location::local(&dst1), Location::local(&photo));
    host.runtime().update(move |app, _| {
        send_to(
            app,
            dst1_l,
            vec![photo_l],
            SendToTransferContext {
                device_name: "Kingston".into(),
            },
        )
    });
    assert!(
        host.run_until(PATIENCE, |h| h.app().browser().last_started_operation()
            != Some(comp_req))
    );
    let send_req = host.app().browser().last_started_operation().expect("send");
    show_tab(&mut host, tab2);
    held1.emit(
        send_req,
        OperationEvent::Pasted {
            request_id: send_req,
            locations: vec![Location::local(dst1.join("photo.jpg"))],
        },
    );
    host.step_virtual(0.0);
    assert!(
        host.app()
            .progress_dock
            .ops
            .dock
            .notices()
            .any(|n| n.notice.text == "Copied to Kingston")
    );

    // 3. Two-tab ops stack, block busy tab close, route Cancel to origin tab, keep pin after tab close.
    show_tab(&mut host, tab1);
    let items: Vec<PasteItem> = file_entries(&d1, IMMEDIATE_ITEMS)
        .into_iter()
        .map(|e| PasteItem {
            source: e.location,
            conflict: TransferConflict::FailIfExists,
            target_name: None,
        })
        .collect();
    host.app()
        .browser()
        .transfer(Location::local(&dst1), items, false, false);
    let req1 = last_op(&host);
    host.step_virtual(0.0);
    let op1 = dock_op_for(&host, tab1, req1);

    let held2 = Rc::new(HeldOperations::default());
    let h2p = held2.clone();
    host.runtime().update(move |app, tx| {
        shell::tabs::show(app, tab2, tx);
        app.browser.set_operation_provider(h2p);
    });
    let del_entries = file_entries(&d2, IMMEDIATE_ITEMS);
    let del_locs: Vec<Location> = del_entries.iter().map(|e| e.location.clone()).collect();
    host.app().browser().delete_permanently(del_entries, false);
    let req2 = last_op(&host);
    host.step_virtual(0.0);
    let op2 = dock_op_for(&host, tab2, req2);
    assert!(
        op1 != op2
            && a11y_node(&host, &format!("dock-card-{op1}")).is_some()
            && a11y_node(&host, &format!("dock-card-{op2}")).is_some()
    );

    host.runtime()
        .update(move |app, tx| assert!(!tab_strip::close(app, tab1, tx)));
    host.step_virtual(0.0);
    assert_eq!(
        error_dialog::shown_details(host.app()).map(|d| d.2),
        Some("File operations are still active")
    );
    send_key(&mut host, KeyEvent::from(Key::Escape));
    for _ in 0..30 {
        let _ = host.step_virtual(1.0 / 60.0);
        if !host
            .runtime_ref()
            .elements()
            .iter()
            .any(|e| e.key.as_deref() == Some(CLOSING_SHIELD_KEY))
        {
            break;
        }
    }

    click_key(&mut host, &format!("dock-card-{op1}-cancel"));
    assert!(held1.cancelled(req1) && !held2.cancelled(req2));
    let cancel_res = CancelledOperation {
        completed: Vec::new(),
        failed: Vec::new(),
        not_attempted: Vec::new(),
        affected_locations: HashSet::new(),
    };
    held1.emit(
        req1,
        OperationEvent::Cancelled {
            request_id: req1,
            result: cancel_res,
        },
    );
    host.step_virtual(0.0);
    assert!(dock_op(&host, op1).is_none() && dock_op(&host, op2).is_some());
    send_key(&mut host, KeyEvent::from(Key::Escape));
    host.step_virtual(0.0);

    held2.emit(
        req2,
        OperationEvent::Deleted {
            request_id: req2,
            locations: del_locs,
        },
    );
    host.step_virtual(0.0);
    assert_eq!(
        dock_op(&host, op2).expect("done2").title(),
        "Deletion complete"
    );
    host.runtime()
        .update(move |app, tx| assert!(tab_strip::close(app, tab1, tx)));
    host.step_virtual(0.0);
    assert!(dock_op(&host, comp_op).is_some());
}

#[test]
fn parked_tab_delete_blocker_transfer_reveal_and_archive_failure() {
    hosted(
        MODULE,
        "parked_tab_delete_blocker_transfer_reveal_and_archive_failure",
        run_parked_tab_routing,
    );
}

fn run_parked_tab_routing(mut host: Offscreen) {
    let temp = tempfile::tempdir().expect("tempdir");
    let (root, dest, tab2_dir, chosen) = (
        temp.path().join("root"),
        temp.path().join("root/dest"),
        temp.path().join("tab2"),
        temp.path().join("chosen"),
    );
    let nested = root.join("to-delete/nested");
    for d in [&dest, &tab2_dir, &chosen, &nested] {
        std::fs::create_dir_all(d).expect("dir");
    }
    std::fs::write(nested.join("blocked.txt"), b"keep").expect("blk");
    let move_src = root.join("move_me.txt");
    std::fs::write(&move_src, b"hello").expect("move");
    let (tar1, tar2) = (root.join("first.tar"), root.join("second.tar"));
    std::fs::write(&tar1, b"bad").expect("t1");
    std::fs::write(&tar2, b"ok").expect("t2");

    let (root_l, dest_l, tab2_l, chosen_l) = (
        Location::local(&root),
        Location::local(&dest),
        Location::local(&tab2_dir),
        Location::local(&chosen),
    );
    host.app().open(root_l.clone());
    wait_listed(&mut host, &root_l);
    let held1 = Rc::new(HeldOperations::default());
    host.app().browser().set_operation_provider(held1.clone());
    let tab1 = shell::tabs::shown_tab(host.app());

    // 1. Parked Tab 1 DeleteBlocker opens on Tab 2, Show in Folder reveals, returning doesn't re-open.
    host.app()
        .browser()
        .delete(vec![dir_entry(&root.join("to-delete"))], false);
    let del_req = last_op(&host);
    host.step_virtual(0.4);
    let del_op = dock_op_for(&host, tab1, del_req);
    let t2_open = tab2_l.clone();
    host.runtime().update(move |app, tx| {
        shell::tabs::open(app, Some(t2_open), 1, tx);
    });
    wait_listed(&mut host, &tab2_l);
    let tab2 = shell::tabs::shown_tab(host.app());

    held1.emit(
        del_req,
        OperationEvent::CompletedWithErrors {
            request_id: del_req,
            deleted_locations: Vec::new(),
            retryable_locations: Vec::new(),
            has_non_retryable_failures: true,
            message: "to-delete/nested/blocked.txt: Permission denied".into(),
            blocker: Some(DeleteBlocker {
                root: root.join("to-delete"),
                child: PathBuf::from("nested/blocked.txt"),
                one_of_several: false,
                permission_denied: false,
            }),
        },
    );
    host.step_virtual(0.0);
    assert!(
        dock_op(&host, del_op).is_none()
            && error_dialog::shown_details(host.app()).map(|d| d.2)
                == Some("Completed with errors")
    );
    click_dialog_button(&mut host, "Show in Folder");
    let (exp_dir, exp_item) = (
        Location::local(&nested),
        Location::local(nested.join("blocked.txt")),
    );
    assert!(host.run_until(PATIENCE, |h| {
        h.app().browser().active_location().as_ref() == Some(&exp_dir)
            && h.app()
                .browser()
                .focused_item()
                .is_some_and(|(_, _, e)| e.location == exp_item)
    }));
    show_tab(&mut host, tab1);
    assert_eq!(error_dialog::shown_details(host.app()), None);

    // 2. Parked Tab 1 Move to… replays TransferReveal before deferred navigate_if_unrevealed.
    let (dl, ml) = (dest_l.clone(), Location::local(&move_src));
    host.runtime()
        .update(move |app, _| transfer_to_chosen(app, dl, vec![ml], true));
    assert!(
        host.run_until(PATIENCE, |h| h.app().browser().last_started_operation()
            != Some(del_req))
    );
    let mv_req = host
        .app()
        .browser()
        .last_started_operation()
        .expect("mv_req");
    show_tab(&mut host, tab2);
    let moved_path = dest.join("move_me.txt");
    std::fs::rename(&move_src, &moved_path).expect("rename");
    let moved_loc = Location::local(&moved_path);
    held1.emit(
        mv_req,
        OperationEvent::Pasted {
            request_id: mv_req,
            locations: vec![moved_loc.clone()],
        },
    );
    host.step_virtual(0.0);
    show_tab(&mut host, tab1);
    assert!(host.run_until(PATIENCE, |h| {
        h.app().browser().location_at(1).as_ref() == Some(&dest_l)
            && h.app()
                .browser()
                .focused_item()
                .is_some_and(|(d, _, e)| d == 1 && e.location == moved_loc)
    }));

    // 3. Parked Tab 1 archive failure clears stale pending_navigate.
    let mk_tar = |p: &std::path::Path| {
        let mut e = dir_entry(p);
        e.kind = EntryKind::File;
        e
    };
    let (e1, c_dst) = (mk_tar(&tar1), chosen_l);
    host.runtime().update(move |app, tx| {
        let job = archive::ExtractJob::new(e1, c_dst, archive::Afterwards::Keep);
        archive::extract_to_chosen(app, job, tx)
    });
    let ex1 = host.app().browser().last_started_operation().expect("ex1");
    show_tab(&mut host, tab2);
    held1.emit(
        ex1,
        OperationEvent::Failed {
            request_id: ex1,
            message: "Corrupt archive".into(),
            password_failure: None,
        },
    );
    host.step_virtual(0.0);
    send_key(&mut host, KeyEvent::from(Key::Escape));
    host.step_virtual(0.0);
    show_tab(&mut host, tab1);
    host.app().open(root_l.clone());
    wait_listed(&mut host, &root_l);
    let e2 = mk_tar(&tar2);
    host.runtime()
        .update(move |app, tx| archive::extract_entry(app, e2, archive::Afterwards::Keep, tx));
    let ex2 = host.app().browser().last_started_operation().expect("ex2");
    let out = root.join("extracted.txt");
    std::fs::write(&out, b"ok").expect("out");
    held1.emit(
        ex2,
        OperationEvent::Extracted {
            request_id: ex2,
            first_name: Some("extracted.txt".into()),
            created: vec![Location::local(&out)],
        },
    );
    host.step_virtual(0.0);
    assert_eq!(host.app().browser().active_location(), Some(root_l));
}
