// SPDX-License-Identifier: MIT

use std::{collections::HashSet, path::PathBuf, rc::Rc};

use rune::{Key, KeyEvent, Mods};
use strata_core::model::Location;
use strata_fs::{
    services::{CancelledOperation, DeleteBlocker, OperationEvent, OperationRequestId},
    test_support::operations::HeldOperations,
};

use super::{
    DeleteErrorRetry, Failed, REVEAL_NAME_CHARS, completed_with_errors, reveal_accessible_label,
    reveal_label, show_partial_operation_failure,
};
use crate::{
    App, error_dialog,
    host::offscreen::Offscreen,
    test_support::{PATIENCE, hosted, send_key},
    trash::tests::{click_role_named, select, wait_dialog_title, wait_no_dialog},
};

const MODULE: &str = "trash::delete_error::tests";

fn click_button(host: &mut Offscreen, label: &str) {
    click_role_named(host, &["button", "default-button"], label);
}

fn start_docked_trash(host: &mut Offscreen, location: &Location) -> OperationRequestId {
    select(host, location);
    let prev = host.app().browser().last_started_operation();
    send_key(host, KeyEvent::from(Key::Delete));
    assert!(host.run_until(PATIENCE, |h| {
        h.app().browser().last_started_operation() != prev
            && h.app().browser().has_background_operations()
            && !h.app().browser().has_foreground_operation()
    }));
    host.app()
        .browser()
        .last_started_operation()
        .expect("delete request")
}

#[test]
fn reveal_label_middle_ellipsizes_long_ascii_and_utf8_blocker_names() {
    let mk = |child: &str, multi: bool| DeleteBlocker {
        root: PathBuf::from("/tmp/root"),
        child: PathBuf::from(child),
        one_of_several: multi,
    };
    assert_eq!(
        reveal_label(&mk("sub/very_long_name_0123456789.txt", false)),
        "Show in Folder"
    );
    assert_eq!(
        reveal_label(&mk("sub/blocked.txt", true)),
        "Show “blocked.txt” in Folder"
    );
    let exact = format!("{}.txt", "a".repeat(REVEAL_NAME_CHARS - 4));
    assert_eq!(
        reveal_label(&mk(&exact, true)),
        format!("Show “{exact}” in Folder")
    );

    for (dir, name, pre, suf) in [
        (
            "blk1/sub1",
            "very_long_blocker_name_0123456789_abcdefghijklmnopqrstuvwxyz_0123456789_abcdefghijklmnopqrstuvwxyz_end.txt",
            "very_long_blocker",
            "_end.txt",
        ),
        (
            "dir",
            "日本語のとても長いファイル名_éèêë_0123456789_αβγδεζηθικλμ_最終版.txt",
            "日本語のとても長い",
            "最終版.txt",
        ),
    ] {
        let blocker = mk(&format!("{dir}/{name}"), true);
        let label = reveal_label(&blocker);
        let inner = label
            .strip_prefix("Show “")
            .and_then(|s| s.strip_suffix("” in Folder"))
            .expect("tpl");
        assert!(
            inner.chars().count() == REVEAL_NAME_CHARS
                && inner.contains('…')
                && inner.starts_with(pre)
                && inner.ends_with(suf)
        );
        assert_eq!(
            reveal_accessible_label(&blocker),
            format!("Show “{name}” in Folder")
        );
    }
}

#[test]
fn blocker_reveal_unverifiable_mixed_and_docked_trash_tracking() {
    hosted(
        MODULE,
        "blocker_reveal_unverifiable_mixed_and_docked_trash_tracking",
        run_delete_error,
    );
}

fn run_delete_error(mut host: Offscreen) {
    let fixture = tempfile::tempdir().expect("fixture");
    let root = fixture.path().join("to-delete");
    let nested = root.join("nested");
    let retry_file = fixture.path().join("retryable.txt");
    let (first, second, third) = (
        fixture.path().join("first.txt"),
        fixture.path().join("second.txt"),
        fixture.path().join("third.txt"),
    );
    std::fs::create_dir_all(&nested).expect("nested");
    std::fs::write(nested.join("blocked.txt"), b"keep").expect("blocked");
    for f in [&retry_file, &first, &second, &third] {
        std::fs::write(f, b"x").expect("write");
    }
    let start = Location::local(fixture.path());
    let open_start = |h: &mut Offscreen| {
        h.app().open(start.clone());
        assert!(h.run_until(PATIENCE, |h| {
            h.app().browser().location_at(0).as_ref() == Some(&start)
                && h.app()
                    .browser()
                    .column_entry_counts(0)
                    .is_some_and(|c| c.total >= 5)
        }));
    };

    // 1. Named blocker reveals and selects the blocking item.
    open_start(&mut host);
    let b = DeleteBlocker {
        root: root.clone(),
        child: PathBuf::from("nested/blocked.txt"),
        one_of_several: true,
    };
    host.runtime().update(move |app: &mut App, _| {
        show_partial_operation_failure(
            app,
            "blocked: Permission denied".into(),
            Some(b),
            DeleteErrorRetry {
                entries: Vec::new(),
                require_choice: false,
            },
        );
    });
    let label = "Show “blocked.txt” in Folder";
    let d = wait_dialog_title(&mut host, "Completed with errors");
    assert!(
        d.buttons.iter().any(|n| n == label)
            && !d.buttons.iter().any(|n| n == "Delete Permanently")
            && d.focused.as_deref() == Some("Close")
    );
    click_button(&mut host, label);
    wait_no_dialog(&mut host);
    let (ed, ei) = (
        Location::local(&nested),
        Location::local(nested.join("blocked.txt")),
    );
    assert!(host.run_until(PATIENCE, |h| {
        h.app().browser().active_location().as_ref() == Some(&ed)
            && h.app()
                .browser()
                .focused_item()
                .is_some_and(|(_, _, e)| e.location == ei)
    }));

    // 2. Unverifiable blocker shows "Unable to open location".
    open_start(&mut host);
    let missing = DeleteBlocker {
        root: root.clone(),
        child: PathBuf::from("gone/missing.txt"),
        one_of_several: false,
    };
    host.runtime().update(move |app: &mut App, _| {
        show_partial_operation_failure(
            app,
            "missing: Permission denied".into(),
            Some(missing),
            DeleteErrorRetry {
                entries: Vec::new(),
                require_choice: false,
            },
        );
    });
    wait_dialog_title(&mut host, "Completed with errors");
    click_button(&mut host, "Show in Folder");
    wait_dialog_title(&mut host, "Unable to open location");
    assert_eq!(
        error_dialog::shown_details(host.app()).expect("err").4,
        "The item's location could not be verified."
    );
    send_key(&mut host, KeyEvent::from(Key::Escape));
    wait_no_dialog(&mut host);

    // 3. Mixed failures order [Reveal, Done, Delete Permanently] and focus Delete Permanently.
    let retry_loc = Location::local(&retry_file);
    let b = DeleteBlocker {
        root,
        child: PathBuf::from("nested/blocked.txt"),
        one_of_several: true,
    };
    host.runtime().update(move |app: &mut App, _| {
        let req = OperationRequestId(1);
        app.trash.foreground_trashing = Some((req, app.browser.entries_named(&HashSet::from(["retryable.txt".into()]))));
        completed_with_errors(
            app,
            Some(req),
            Failed {
                message: "blocked.txt: Permission denied\n\n• retryable.txt: This location doesn't support Trash.".into(),
                retryable: vec![retry_loc],
                others_failed: true,
                blocker: Some(b),
            },
        );
    });
    let d = wait_dialog_title(&mut host, "Completed with errors");
    let footer: Vec<&str> = d
        .buttons
        .iter()
        .map(String::as_str)
        .filter(|n| *n != "Close dialog")
        .collect();
    assert_eq!(
        footer,
        ["Show “blocked.txt” in Folder", "Done", "Delete Permanently"]
    );
    assert_eq!(d.focused.as_deref(), Some("Delete Permanently"));
    click_button(&mut host, "Delete Permanently");
    assert_eq!(
        wait_dialog_title(&mut host, "Permanently delete 1 item?")
            .focused
            .as_deref(),
        Some("Cancel")
    );
    send_key(
        &mut host,
        KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        },
    );
    wait_no_dialog(&mut host);
    assert!(retry_file.exists());

    // 4. Concurrent docked trash + preflight failure preserve per-op fallback, and completion/cancel/fail release tracking.
    let held = Rc::new(HeldOperations::default());
    host.app().browser().set_operation_provider(held.clone());
    let (l1, l2, l3) = (
        Location::local(&first),
        Location::local(&second),
        Location::local(&third),
    );

    let a = start_docked_trash(&mut host, &l1);
    let b = start_docked_trash(&mut host, &l2);
    host.runtime()
        .update(move |app: &mut App, _| app.browser.create_exact_entry(start, "a/b".into(), false));
    wait_dialog_title(&mut host, "Unable to complete operation");
    send_key(&mut host, KeyEvent::from(Key::Escape));
    wait_no_dialog(&mut host);

    held.emit(
        a,
        OperationEvent::CompletedWithErrors {
            request_id: a,
            deleted_locations: Vec::new(),
            retryable_locations: vec![l1.clone()],
            has_non_retryable_failures: false,
            message: "first.txt: This location doesn't support Trash.".into(),
            blocker: None,
        },
    );
    let d = wait_dialog_title(&mut host, "Permanently delete 1 item?");
    assert_eq!(d.focused.as_deref(), Some("Cancel"));
    assert!(d.texts.iter().any(|t| t == "first.txt") && !d.texts.iter().any(|t| t == "second.txt"));
    send_key(&mut host, KeyEvent::from(Key::Escape));
    wait_no_dialog(&mut host);

    held.emit(
        b,
        OperationEvent::CompletedWithErrors {
            request_id: b,
            deleted_locations: Vec::new(),
            retryable_locations: vec![l2.clone()],
            has_non_retryable_failures: true,
            message:
                "other.txt: Permission denied\n\n• second.txt: This location doesn't support Trash."
                    .into(),
            blocker: None,
        },
    );
    let d = wait_dialog_title(&mut host, "Completed with errors");
    assert!(
        d.buttons.iter().any(|n| n == "Delete Permanently")
            && d.focused.as_deref() == Some("Delete Permanently")
    );
    click_button(&mut host, "Delete Permanently");
    let d = wait_dialog_title(&mut host, "Permanently delete 1 item?");
    assert!(d.focused.as_deref() == Some("Cancel") && d.texts.iter().any(|t| t == "second.txt"));
    assert!(
        host.app().trash.foreground_trashing.is_none()
            && host.app().trash.docked_trashing.is_empty()
    );
    send_key(&mut host, KeyEvent::from(Key::Escape));
    wait_no_dialog(&mut host);

    let (r1, r2, r3) = (
        start_docked_trash(&mut host, &l1),
        start_docked_trash(&mut host, &l2),
        start_docked_trash(&mut host, &l3),
    );
    assert!(
        host.app().trash.foreground_trashing.is_none()
            && host.app().trash.docked_trashing.len() == 3
    );
    held.emit(
        r1,
        OperationEvent::Deleted {
            request_id: r1,
            locations: vec![l1],
        },
    );
    held.emit(
        r2,
        OperationEvent::Cancelled {
            request_id: r2,
            result: CancelledOperation {
                completed: Vec::new(),
                failed: Vec::new(),
                not_attempted: vec![l2],
                affected_locations: HashSet::new(),
            },
        },
    );
    held.emit(
        r3,
        OperationEvent::Failed {
            request_id: r3,
            message: "I/O error".into(),
            password_failure: None,
        },
    );
    assert!(
        host.run_until(PATIENCE, |h| h.app().trash.foreground_trashing.is_none()
            && h.app().trash.docked_trashing.is_empty())
    );
}
