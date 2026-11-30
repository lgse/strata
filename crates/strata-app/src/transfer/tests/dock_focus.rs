// SPDX-License-Identifier: MIT

use std::{path::Path, rc::Rc};

use rune::{Key, KeyEvent};
use strata_components::progress_dock::{DockIntent, IMMEDIATE_ITEMS, OpId};
use strata_core::model::{ArchiveFormat, EntryKind, FileEntry, Location};
use strata_fs::{
    services::{OperationEvent, PasteItem, TransferConflict},
    test_support::operations::HeldOperations,
};

use super::dir_entry;
use crate::{
    App, archive, error_dialog,
    host::offscreen::Offscreen,
    shell,
    test_support::{PATIENCE, hosted, send_key},
    transfer::dock,
};

const MODULE: &str = "transfer::tests::dock_focus";

fn file_entries(root: &Path, count: usize) -> Vec<FileEntry> {
    (0..count)
        .map(|i| {
            let mut entry = dir_entry(&root.join(format!("item-{i:02}.txt")));
            entry.kind = EntryKind::File;
            entry
        })
        .collect()
}

fn wait_listed(host: &mut Offscreen, location: &Location) {
    let ok = host.run_until(PATIENCE, |h| {
        h.app().browser().location_at(0).as_ref() == Some(location)
            && h.app().browser().column_entry_counts(0).is_some()
    });
    assert!(ok, "expected {location:?} to be listed");
    host.step_virtual(0.0);
}

fn focus_state(host: &mut Offscreen) -> (Option<String>, bool) {
    let mut state = (None, false);
    host.runtime()
        .update(|_: &mut App, tx| state = (tx.focused().map(str::to_owned), tx.focus_visible()));
    host.step_virtual(0.0);
    state
}

fn focused_key(host: &mut Offscreen) -> Option<String> {
    focus_state(host).0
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

fn start_completed_compression(
    host: &mut Offscreen,
    held: &Rc<HeldOperations>,
    dir: &Path,
    archive_name: &str,
) -> OpId {
    let tab = shell::tabs::shown_tab(host.app());
    let dir_loc = Location::local(dir);
    let entry = file_entries(dir, 1);
    let stem = archive_name
        .strip_suffix(".zip")
        .unwrap_or(archive_name)
        .to_owned();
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
        .dock_op_for_request(tab, req_id)
        .expect("docked compress op");
    let archive_path = dir.join(archive_name);
    std::fs::write(&archive_path, b"zip").expect("archive file");
    held.emit(
        req_id,
        OperationEvent::Compressed {
            request_id: req_id,
            archive_name: archive_name.into(),
            archive: Location::local(&archive_path),
            original: None,
            placed: None,
        },
    );
    host.step_virtual(0.0);
    op_id
}

#[test]
fn clicking_complete_or_dismiss_on_completed_card_restores_listing_focus() {
    hosted(
        MODULE,
        "clicking_complete_or_dismiss_on_completed_card_restores_listing_focus",
        |mut host| {
            let temp = tempfile::tempdir().expect("tempdir");
            std::fs::write(temp.path().join("item-00.txt"), b"hello").expect("item-00");
            std::fs::write(temp.path().join("item-01.txt"), b"world").expect("item-01");
            let loc = Location::local(temp.path());
            host.app().open(loc.clone());
            wait_listed(&mut host, &loc);

            let held = Rc::new(HeldOperations::default());
            host.app().browser().set_operation_provider(held.clone());
            let listing = shell::view_focus(host.app())
                .expect("active listing")
                .to_owned();

            // 1. Clicking Complete ("Dismiss completed notification") restores listing focus.
            let op1 = start_completed_compression(&mut host, &held, temp.path(), "first.zip");
            click_key(&mut host, &format!("dock-card-{op1}-complete"));
            assert!(host.app().progress_dock.ops.dock.op(op1).is_none());
            let (focused, ring) = focus_state(&mut host);
            assert_eq!(
                focused.as_deref(),
                Some(listing.as_str()),
                "clicking Complete must return focus to the active listing, not footer-shortcuts"
            );
            assert!(
                !ring,
                "pointer dismissal should return focus without forcing a keyboard focus ring"
            );

            // Space after dismissal must NOT open Shortcut Reference (F1 Shortcuts), and arrow
            // navigation works immediately in the listing.
            send_key(&mut host, KeyEvent::from(Key::Text(" ".into())));
            host.step_virtual(0.0);
            assert!(
                !host.app().shortcuts.reference.is_open(),
                "Space after dismissing dock card must not activate F1 Shortcuts"
            );
            let before_down = host
                .app()
                .browser()
                .focused_item()
                .map(|(_, _, entry)| entry.display_name);
            send_key(&mut host, KeyEvent::from(Key::Down));
            host.step_virtual(0.0);
            let after_down = host
                .app()
                .browser()
                .focused_item()
                .map(|(_, _, entry)| entry.display_name);
            assert_ne!(
                after_down, before_down,
                "Down arrow after dismissing dock card navigates the active listing"
            );

            // 2. Clicking X ("Dismiss notification") restores listing focus.
            let op2 = start_completed_compression(&mut host, &held, temp.path(), "second.zip");
            click_key(&mut host, &format!("dock-card-{op2}-cancel"));
            assert!(host.app().progress_dock.ops.dock.op(op2).is_none());
            assert_eq!(
                focused_key(&mut host).as_deref(),
                Some(listing.as_str()),
                "clicking X must return focus to the active listing, not footer-shortcuts"
            );
        },
    );
}

#[test]
fn keyboard_dismiss_of_completed_card_restores_listing_focus_with_ring() {
    hosted(
        MODULE,
        "keyboard_dismiss_of_completed_card_restores_listing_focus_with_ring",
        |mut host| {
            let temp = tempfile::tempdir().expect("tempdir");
            std::fs::write(temp.path().join("item-00.txt"), b"hello").expect("item-00");
            let loc = Location::local(temp.path());
            host.app().open(loc.clone());
            wait_listed(&mut host, &loc);

            let held = Rc::new(HeldOperations::default());
            host.app().browser().set_operation_provider(held.clone());
            let listing = shell::view_focus(host.app())
                .expect("active listing")
                .to_owned();

            // Stack two completed cards: dismissing the first via Enter must return focus to
            // the listing (not leave it on the second card's Pin button or footer-shortcuts).
            let op1 = start_completed_compression(&mut host, &held, temp.path(), "one.zip");
            let op2 = start_completed_compression(&mut host, &held, temp.path(), "two.zip");

            let complete_key = format!("dock-card-{op1}-complete");
            host.runtime()
                .update(move |_, tx| tx.focus(complete_key, true));
            host.step_virtual(0.0);
            send_key(&mut host, KeyEvent::from(Key::Enter));
            host.step_virtual(0.0);

            assert!(host.app().progress_dock.ops.dock.op(op1).is_none());
            assert!(host.app().progress_dock.ops.dock.op(op2).is_some());
            let (focused, ring) = focus_state(&mut host);
            assert_eq!(
                focused.as_deref(),
                Some(listing.as_str()),
                "Enter on Complete returns focus to the active listing"
            );
            assert!(ring, "keyboard dismissal preserves keyboard focus ring");

            // Dismiss the remaining card via Space on its X button.
            let dismiss_key = format!("dock-card-{op2}-cancel");
            host.runtime()
                .update(move |_, tx| tx.focus(dismiss_key, true));
            host.step_virtual(0.0);
            send_key(&mut host, KeyEvent::from(Key::Text(" ".into())));
            host.step_virtual(0.0);

            assert!(host.app().progress_dock.ops.dock.op(op2).is_none());
            let (focused, ring) = focus_state(&mut host);
            assert_eq!(
                focused.as_deref(),
                Some(listing.as_str()),
                "Space on X returns focus to the active listing"
            );
            assert!(ring, "keyboard dismissal preserves keyboard focus ring");
        },
    );
}

#[test]
fn cancelling_running_dock_card_restores_listing_focus() {
    hosted(
        MODULE,
        "cancelling_running_dock_card_restores_listing_focus",
        |mut host| {
            let temp = tempfile::tempdir().expect("tempdir");
            let src_dir = temp.path().join("src");
            let dst_dir = temp.path().join("dst");
            std::fs::create_dir_all(&src_dir).expect("src");
            std::fs::create_dir_all(&dst_dir).expect("dst");
            let src_loc = Location::local(&src_dir);
            host.app().open(src_loc.clone());
            wait_listed(&mut host, &src_loc);

            let held = Rc::new(HeldOperations::default());
            host.app().browser().set_operation_provider(held.clone());
            let tab = shell::tabs::shown_tab(host.app());
            let listing = shell::view_focus(host.app())
                .expect("active listing")
                .to_owned();

            let copy_items: Vec<PasteItem> = file_entries(&src_dir, IMMEDIATE_ITEMS)
                .into_iter()
                .map(|entry| PasteItem {
                    source: entry.location,
                    conflict: TransferConflict::FailIfExists,
                    target_name: None,
                })
                .collect();
            host.app()
                .browser()
                .transfer(Location::local(&dst_dir), copy_items, false, false);
            let req = host
                .app()
                .browser()
                .last_started_operation()
                .expect("copy started");
            host.step_virtual(0.0);
            let op_id = host
                .app()
                .progress_dock
                .ops
                .dock_op_for_request(tab, req)
                .expect("docked copy op");

            // Clicking Cancel disables the focused cancel button in place; focus must return to
            // the listing rather than falling back to footer-shortcuts.
            click_key(&mut host, &format!("dock-card-{op_id}-cancel"));
            assert!(held.cancelled(req), "cancel reached the running copy");
            assert_eq!(
                focused_key(&mut host).as_deref(),
                Some(listing.as_str()),
                "cancelling a running dock card returns focus to the active listing"
            );
        },
    );
}

#[test]
fn dismissing_card_does_not_steal_focus_from_modal_or_unrelated_control() {
    hosted(
        MODULE,
        "dismissing_card_does_not_steal_focus_from_modal_or_unrelated_control",
        |mut host| {
            let temp = tempfile::tempdir().expect("tempdir");
            std::fs::write(temp.path().join("item-00.txt"), b"hello").expect("item-00");
            let loc = Location::local(temp.path());
            host.app().open(loc.clone());
            wait_listed(&mut host, &loc);

            let held = Rc::new(HeldOperations::default());
            host.app().browser().set_operation_provider(held.clone());
            let listing = shell::view_focus(host.app())
                .expect("active listing")
                .to_owned();

            // 1. When focus is on an unrelated control (e.g. header search button), dismissing a
            // card without moving focus into that card leaves focus untouched.
            let op1 = start_completed_compression(&mut host, &held, temp.path(), "unrelated.zip");
            host.runtime()
                .update(|_, tx| tx.focus("header-search", true));
            host.step_virtual(0.0);
            assert_eq!(focused_key(&mut host).as_deref(), Some("header-search"));

            host.runtime().update(move |app, tx| {
                assert!(app.progress_dock.ops.dock.dismiss(op1));
                dock::on_dock_intent(app, DockIntent::Dismissed(op1), tx);
            });
            host.step_virtual(0.0);
            assert_eq!(
                focused_key(&mut host).as_deref(),
                Some("header-search"),
                "dismissing an unfocused card must not steal focus from another control"
            );

            // 2. When a modal dialog is open, dismissing a card must never steal focus into the
            // listing behind the modal.
            let op2 = start_completed_compression(&mut host, &held, temp.path(), "modal.zip");
            host.runtime().update(|app, _| {
                error_dialog::show(
                    app,
                    error_dialog::Error::new("Modal open", "Keep focus in this modal"),
                );
            });
            host.step_virtual(0.0);
            assert!(shell::modal_open(host.app()));
            let modal_focus = focused_key(&mut host);
            assert_ne!(modal_focus.as_deref(), Some(listing.as_str()));

            host.runtime().update(move |app, tx| {
                assert!(app.progress_dock.ops.dock.dismiss(op2));
                dock::on_dock_intent(app, DockIntent::Dismissed(op2), tx);
            });
            host.step_virtual(0.0);
            assert!(shell::modal_open(host.app()));
            assert_eq!(
                focused_key(&mut host),
                modal_focus,
                "dismissing a card while a modal is open must keep focus in the modal"
            );
        },
    );
}

#[test]
fn unmounting_focused_running_dock_card_restores_listing_focus() {
    hosted(
        MODULE,
        "unmounting_focused_running_dock_card_restores_listing_focus",
        |mut host| {
            let temp = tempfile::tempdir().expect("tempdir");
            let dir = temp.path().join("work");
            std::fs::create_dir_all(&dir).expect("work");
            let loc = Location::local(&dir);
            host.app().open(loc.clone());
            wait_listed(&mut host, &loc);

            let held = Rc::new(HeldOperations::default());
            host.app().browser().set_operation_provider(held.clone());
            let tab = shell::tabs::shown_tab(host.app());
            let listing = shell::view_focus(host.app())
                .expect("active listing")
                .to_owned();

            let entries = file_entries(&dir, IMMEDIATE_ITEMS);
            host.app().browser().delete_permanently(entries, false);
            let req = host
                .app()
                .browser()
                .last_started_operation()
                .expect("delete started");
            host.step_virtual(0.0);
            let op_id = host
                .app()
                .progress_dock
                .ops
                .dock_op_for_request(tab, req)
                .expect("docked delete op");

            let cancel_key = format!("dock-card-{op_id}-cancel");
            host.runtime()
                .update(move |_, tx| tx.focus(cancel_key, true));
            host.step_virtual(0.0);
            assert_eq!(
                focused_key(&mut host).as_deref(),
                Some(format!("dock-card-{op_id}-cancel").as_str())
            );

            // Unmount the focused card without a button press (e.g. a docked removal finishing
            // without a completion card). Focus must return to the active listing.
            host.runtime().update(move |app, tx| {
                crate::transfer::finish_removal_for_test(app, tab, Some(req), false, tx);
            });
            host.step_virtual(0.0);
            assert!(host.app().progress_dock.ops.dock.op(op_id).is_none());
            assert_eq!(
                focused_key(&mut host).as_deref(),
                Some(listing.as_str()),
                "unmounting a focused dock card must return focus to the active listing"
            );
        },
    );
}

#[test]
fn notice_card_action_keeps_opened_modal_focus_or_restores_listing_focus() {
    hosted(
        MODULE,
        "notice_card_action_keeps_opened_modal_focus_or_restores_listing_focus",
        |mut host| {
            let temp = tempfile::tempdir().expect("tempdir");
            let loc = Location::local(temp.path());
            host.app().open(loc.clone());
            wait_listed(&mut host, &loc);
            let listing = shell::view_focus(host.app())
                .expect("active listing")
                .to_owned();

            // 1. A notice action that does not open a modal restores focus to the listing.
            let mut op1 = 0;
            host.runtime().update(|app, tx| {
                op1 = crate::transfer::show_notice_card(
                    app,
                    strata_components::progress_dock::NoticeCard {
                        icon: strata_kit::icons::IconName::Warning,
                        title: "Notice without modal".into(),
                        text: "Action navigates without opening a modal.".into(),
                        action: "Review".into(),
                        shown_for: 15.0,
                    },
                    |_, _| {},
                    tx,
                );
            });
            host.step_virtual(0.0);
            click_key(&mut host, &format!("dock-card-{op1}-complete"));
            assert!(host.app().progress_dock.ops.dock.op(op1).is_none());
            assert_eq!(
                focused_key(&mut host).as_deref(),
                Some(listing.as_str()),
                "non-modal notice action returns focus to the active listing"
            );

            // 2. A notice action that opens a modal keeps focus inside the opened modal.
            let mut op2 = 0;
            host.runtime().update(|app, tx| {
                op2 = crate::transfer::show_notice_card(
                    app,
                    strata_components::progress_dock::NoticeCard {
                        icon: strata_kit::icons::IconName::Warning,
                        title: "Notice with modal".into(),
                        text: "Action opens a modal dialog.".into(),
                        action: "Review".into(),
                        shown_for: 15.0,
                    },
                    |app, _| {
                        error_dialog::show(
                            app,
                            error_dialog::Error::new("Review dialog", "Focus belongs in modal"),
                        );
                    },
                    tx,
                );
            });
            host.step_virtual(0.0);
            click_key(&mut host, &format!("dock-card-{op2}-complete"));
            assert!(host.app().progress_dock.ops.dock.op(op2).is_none());
            assert!(shell::modal_open(host.app()));
            let modal_focus = focused_key(&mut host);
            assert!(
                modal_focus.is_some()
                    && modal_focus.as_deref() != Some(listing.as_str())
                    && modal_focus.as_deref() != Some("footer-shortcuts"),
                "modal opened by notice action must retain focus (got {modal_focus:?})"
            );
        },
    );
}
