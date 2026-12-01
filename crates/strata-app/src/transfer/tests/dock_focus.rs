// SPDX-License-Identifier: MIT

use std::{path::Path, rc::Rc};

use rune::{Key, KeyEvent};
use strata_components::progress_dock::{DockIntent, IMMEDIATE_ITEMS, NoticeCard, OpId};
use strata_core::model::{ArchiveFormat, Location};
use strata_fs::{
    services::{OperationEvent, PasteItem, TransferConflict},
    test_support::operations::HeldOperations,
};
use strata_kit::icons::IconName;

use super::{click_key, dock_op, dock_op_for, file_entries, last_op, wait_listed};
use crate::{
    App, archive, error_dialog,
    host::offscreen::Offscreen,
    shell,
    test_support::{hosted, send_key},
    transfer::dock,
};

const MODULE: &str = "transfer::tests::dock_focus";

fn focus_state(host: &mut Offscreen) -> (Option<String>, bool) {
    let mut state = (None, false);
    host.runtime()
        .update(|_: &mut App, tx| state = (tx.focused().map(str::to_owned), tx.focus_visible()));
    host.step_virtual(0.0);
    state
}

fn completed_zip(host: &mut Offscreen, held: &Rc<HeldOperations>, dir: &Path, name: &str) -> OpId {
    let tab = shell::tabs::shown_tab(host.app());
    let dir_loc = Location::local(dir);
    let entry = file_entries(dir, 1);
    let stem = name.strip_suffix(".zip").unwrap_or(name).to_owned();
    host.runtime().update(move |app: &mut App, _| {
        archive::prepare_compression(app, dir_loc.clone());
        app.browser.compress(
            entry,
            dir_loc,
            stem,
            TransferConflict::FailIfExists,
            ArchiveFormat::Zip,
            None,
        );
    });
    let req = last_op(host);
    host.step_virtual(0.0);
    host.step_virtual(0.4);
    let op_id = dock_op_for(host, tab, req);
    let path = dir.join(name);
    std::fs::write(&path, b"zip").expect("zip");
    held.emit(
        req,
        OperationEvent::Compressed {
            request_id: req,
            archive_name: name.into(),
            archive: Location::local(&path),
            original: None,
            placed: None,
        },
    );
    host.step_virtual(0.0);
    op_id
}

#[test]
fn dock_focus_restoration_ring_unrelated_focus_and_modals() {
    hosted(
        MODULE,
        "dock_focus_restoration_ring_unrelated_focus_and_modals",
        run_dock_focus,
    );
}

fn run_dock_focus(mut host: Offscreen) {
    let temp = tempfile::tempdir().expect("tempdir");
    let dst = temp.path().join("dst");
    std::fs::create_dir(&dst).expect("dst");
    std::fs::write(temp.path().join("item-00.txt"), b"a").expect("0");
    std::fs::write(temp.path().join("item-01.txt"), b"b").expect("1");
    let loc = Location::local(temp.path());
    host.app().open(loc.clone());
    wait_listed(&mut host, &loc);
    let held = Rc::new(HeldOperations::default());
    host.app().browser().set_operation_provider(held.clone());
    let tab = shell::tabs::shown_tab(host.app());
    let listing = shell::view_focus(host.app()).expect("listing").to_owned();

    // 1. Pointer click restores listing focus without ring; keyboard Enter preserves ring.
    let op1 = completed_zip(&mut host, &held, temp.path(), "first.zip");
    click_key(&mut host, &format!("dock-card-{op1}-complete"));
    assert!(
        dock_op(&host, op1).is_none() && focus_state(&mut host) == (Some(listing.clone()), false)
    );

    let op3 = completed_zip(&mut host, &held, temp.path(), "three.zip");
    let k3 = format!("dock-card-{op3}-complete");
    host.runtime().update(move |_, tx| tx.focus(k3, true));
    host.step_virtual(0.0);
    send_key(&mut host, KeyEvent::from(Key::Enter));
    host.step_virtual(0.0);
    assert!(
        dock_op(&host, op3).is_none() && focus_state(&mut host) == (Some(listing.clone()), true)
    );

    // 2. Unmounting a focused running card restores listing focus.
    host.app()
        .browser()
        .delete_permanently(file_entries(temp.path(), IMMEDIATE_ITEMS), false);
    let del_req = last_op(&host);
    host.step_virtual(0.0);
    let del_op = dock_op_for(&host, tab, del_req);
    let dk = format!("dock-card-{del_op}-cancel");
    host.runtime().update(move |_, tx| tx.focus(dk, true));
    host.step_virtual(0.0);
    host.runtime().update(move |app, tx| {
        let _ = crate::transfer::finish_removal_for_test(app, tab, Some(del_req), false, tx);
    });
    host.step_virtual(0.0);
    assert!(
        dock_op(&host, del_op).is_none()
            && focus_state(&mut host).0.as_deref() == Some(listing.as_str())
    );

    // 3. Dismissing unfocused card leaves header-search untouched; notice card respects modals.
    let op5 = completed_zip(&mut host, &held, temp.path(), "unfocused.zip");
    host.runtime()
        .update(|_, tx| tx.focus("header-search", true));
    host.step_virtual(0.0);
    host.runtime().update(move |app, tx| {
        assert!(app.progress_dock.ops.dock.dismiss(op5));
        dock::on_dock_intent(app, DockIntent::Dismissed(op5), tx);
    });
    host.step_virtual(0.0);
    assert_eq!(focus_state(&mut host).0.as_deref(), Some("header-search"));

    let mk_card = |title: &str| NoticeCard {
        icon: IconName::Warning,
        title: title.into(),
        text: "Details".into(),
        action: "Review".into(),
        shown_for: 15.0,
    };
    let mut n1 = 0;
    host.runtime().update(|app, tx| {
        n1 = crate::transfer::show_notice_card(app, mk_card("No modal"), |_, _| {}, tx)
    });
    host.step_virtual(0.0);
    click_key(&mut host, &format!("dock-card-{n1}-complete"));
    assert_eq!(focus_state(&mut host).0.as_deref(), Some(listing.as_str()));

    let mut n2 = 0;
    host.runtime().update(|app, tx| {
        n2 = crate::transfer::show_notice_card(
            app,
            mk_card("With modal"),
            |app, _| error_dialog::show(app, error_dialog::Error::new("Review", "Keep")),
            tx,
        );
    });
    host.step_virtual(0.0);
    click_key(&mut host, &format!("dock-card-{n2}-complete"));
    let modal_focus = focus_state(&mut host).0;
    assert!(
        shell::modal_open(host.app())
            && modal_focus.is_some()
            && modal_focus.as_deref() != Some(listing.as_str())
    );

    let op6 = completed_zip(&mut host, &held, temp.path(), "modal.zip");
    host.runtime().update(move |app, tx| {
        assert!(app.progress_dock.ops.dock.dismiss(op6));
        dock::on_dock_intent(app, DockIntent::Dismissed(op6), tx);
    });
    host.step_virtual(0.0);
    assert!(shell::modal_open(host.app()) && focus_state(&mut host).0 == modal_focus);
    send_key(&mut host, KeyEvent::from(Key::Escape));
    for _ in 0..30 {
        let _ = host.step_virtual(1.0 / 60.0);
    }

    // 4. Clicking Cancel on a running copy card cancels it and restores listing focus.
    let items: Vec<PasteItem> = file_entries(temp.path(), IMMEDIATE_ITEMS)
        .into_iter()
        .map(|e| PasteItem {
            source: e.location,
            conflict: TransferConflict::FailIfExists,
            target_name: None,
        })
        .collect();
    host.app()
        .browser()
        .transfer(Location::local(&dst), items, false, false);
    let copy_req = last_op(&host);
    host.step_virtual(0.0);
    let copy_op = dock_op_for(&host, tab, copy_req);
    click_key(&mut host, &format!("dock-card-{copy_op}-cancel"));
    assert!(
        held.cancelled(copy_req) && focus_state(&mut host).0.as_deref() == Some(listing.as_str())
    );
}
