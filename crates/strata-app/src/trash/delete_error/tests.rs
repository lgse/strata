// SPDX-License-Identifier: MIT

use std::{cell::RefCell, collections::HashSet, path::PathBuf, rc::Rc};

use rune::{Key, KeyEvent, Mods};
use strata_core::model::Location;
use strata_fs::{
    services::{
        CancelledOperation, DeleteBlocker, OperationEvent, OperationRequestId, PasteItem,
        TransferConflict,
    },
    test_support::operations::HeldOperations,
};

use super::{
    DeleteErrorRetry, Failed, REVEAL_NAME_CHARS, administrator_retry_target, completed_with_errors,
    delete_admin_action, reveal_accessible_label, reveal_label, show_partial_operation_failure,
};
use crate::{
    App,
    error_dialog::{self, Error},
    host::offscreen::Offscreen,
    open_failed::{self, MountRunner},
    shell,
    test_support::{PATIENCE, hosted, send_key},
    trash::tests::{click_role_named, select, wait_dialog_title, wait_no_dialog},
};

const MODULE: &str = "trash::delete_error::tests";

fn click_button(host: &mut Offscreen, label: &str) {
    click_role_named(host, &["button", "default-button"], label);
}

fn click_button_virtual(host: &mut Offscreen, label: &str) {
    host.step_virtual(0.0);
    let key = host
        .runtime_ref()
        .elements()
        .into_iter()
        .find(|el| !el.exiting && el.label.as_deref() == Some(label))
        .and_then(|el| el.key)
        .expect(label);
    let [x, y, w, h] = host
        .runtime_ref()
        .elements()
        .into_iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(key.as_str()))
        .expect("visible button")
        .visible;
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    host.runtime().pointer_move(cx, cy);
    host.runtime().pointer_down(cx, cy);
    host.step_virtual(0.0);
    host.runtime().pointer_up(cx, cy);
    host.step_virtual(0.0);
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
fn administrator_retry_targets_the_denied_root_only_when_admin_access_exists() {
    let blocker = |permission_denied| DeleteBlocker {
        root: PathBuf::from("/srv/volumes"),
        child: PathBuf::from("pg/data"),
        one_of_several: false,
        permission_denied,
    };
    let admin = Location::uri("admin:///srv/volumes");
    for (denied, available, expected) in [
        (true, true, Some(admin.clone())),
        (true, false, None),
        (false, true, None),
    ] {
        assert_eq!(
            administrator_retry_target(&blocker(denied), available),
            expected,
            "denied={denied} available={available}"
        );
    }
}

#[test]
fn administrator_retry_mounts_admin_before_confirming_the_delete() {
    hosted(
        MODULE,
        "administrator_retry_mounts_admin_before_confirming_the_delete",
        run_administrator_retry,
    );
}

fn run_administrator_retry(mut host: Offscreen) {
    let fixture = tempfile::tempdir().expect("fixture");
    let start = Location::local(fixture.path());
    host.app().open(start.clone());
    assert!(host.run_until(PATIENCE, |h| {
        h.app().browser().location_at(0).as_ref() == Some(&start)
    }));
    let admin = Location::uri("admin:///srv/volumes");
    let mounts: Rc<RefCell<Vec<Location>>> = Rc::default();
    let retry_with = |host: &mut Offscreen, granted: bool| {
        let seen = Rc::clone(&mounts);
        let runner: MountRunner = Rc::new(move |location, _, _| {
            seen.borrow_mut().push(location);
            Box::pin(async move {
                if granted {
                    return Ok(None);
                }
                Err(glib::Error::new(
                    gio::IOErrorEnum::PermissionDenied,
                    "Not authorized",
                ))
            })
        });
        let target = admin.clone();
        let before = mounts.borrow().len();
        host.runtime().update(move |app: &mut App, _| {
            open_failed::set_mount_runner(app, Some(runner));
            let action = delete_admin_action(shell::tabs::shown_tab(app), target);
            let failure = Error::delete_failure("volumes/pg: Permission denied", None, None);
            error_dialog::show(app, failure.with_admin_retry(Some(action)));
        });
        wait_dialog_title(host, "Completed with errors");
        click_button(host, "Delete as Administrator");
        assert!(host.run_until(PATIENCE, |_| mounts.borrow().len() > before));
        while host.turn() {}
    };

    retry_with(&mut host, false);
    wait_no_dialog(&mut host);

    retry_with(&mut host, true);
    let confirm = wait_dialog_title(&mut host, "Permanently delete 1 item?");
    assert!(confirm.texts.iter().any(|text| text == "volumes"));
    assert_eq!(*mounts.borrow(), [admin.clone(), admin]);
    send_key(&mut host, KeyEvent::from(Key::Escape));
    wait_no_dialog(&mut host);
}

#[test]
fn reveal_label_middle_ellipsizes_long_ascii_and_utf8_blocker_names() {
    let mk = |child: &str, multi: bool| DeleteBlocker {
        root: PathBuf::from("/tmp/root"),
        child: PathBuf::from(child),
        one_of_several: multi,
        permission_denied: false,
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
        permission_denied: false,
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
        permission_denied: false,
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
        permission_denied: false,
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

fn start_foreground_move(
    host: &mut Offscreen,
    src: &Location,
    dst: &Location,
) -> OperationRequestId {
    let prev = host.app().browser().last_started_operation();
    let (s, d) = (src.clone(), dst.clone());
    host.runtime().update(move |app, _| {
        app.browser.transfer(
            d,
            vec![PasteItem {
                source: s,
                conflict: TransferConflict::FailIfExists,
                target_name: None,
            }],
            true,
            false,
        );
    });
    assert!(host.run_until(PATIENCE, |h| {
        h.app().browser().last_started_operation() != prev
            && h.app().browser().has_foreground_operation()
    }));
    host.app().browser().last_started_operation().expect("move")
}

#[test]
fn retry_and_confirm_guard_running_foreground_operations() {
    hosted(
        MODULE,
        "retry_and_confirm_guard_running_foreground_operations",
        run_foreground_guards,
    );
}

fn run_foreground_guards(mut host: Offscreen) {
    let fixture = tempfile::tempdir().expect("fixture");
    let dst = fixture.path().join("dst");
    std::fs::create_dir(&dst).expect("dst");
    let (f1, f2, mv_src) = (
        fixture.path().join("first.txt"),
        fixture.path().join("second.txt"),
        fixture.path().join("moving.txt"),
    );
    for f in [&f1, &f2, &mv_src] {
        std::fs::write(f, b"x").expect("write");
    }
    let (start, dst_l, l1, l2, mv_l) = (
        Location::local(fixture.path()),
        Location::local(&dst),
        Location::local(&f1),
        Location::local(&f2),
        Location::local(&mv_src),
    );
    host.app().open(start.clone());
    assert!(host.run_until(PATIENCE, |h| {
        h.app().browser().location_at(0).as_ref() == Some(&start)
            && h.app()
                .browser()
                .column_entry_counts(0)
                .is_some_and(|c| c.total >= 4)
    }));
    let held = Rc::new(HeldOperations::default());
    host.app().browser().set_operation_provider(held.clone());

    // 1. Retry while a non-backgroundable move is active refuses instead of cancelling the move.
    let trash_req = start_docked_trash(&mut host, &l1);
    let mv_req = start_foreground_move(&mut host, &mv_l, &dst_l);
    held.emit(
        trash_req,
        OperationEvent::CompletedWithErrors {
            request_id: trash_req,
            deleted_locations: Vec::new(),
            retryable_locations: vec![l1.clone()],
            has_non_retryable_failures: false,
            message: "first.txt: This location doesn't support Trash.".into(),
            blocker: None,
        },
    );
    assert!(host.run_until(PATIENCE, |h| {
        error_dialog::shown_details(h.app()).is_some_and(|d| d.2 == "Completed with errors")
    }));
    click_button_virtual(&mut host, "Delete Permanently");
    assert!(host.run_until(PATIENCE, |h| {
        error_dialog::shown_details(h.app()).is_some_and(|d| d.2 == "Another operation is active")
    }));
    assert_eq!(
        error_dialog::shown_details(host.app()).expect("err").4,
        "Finish or minimize that operation before retrying deletion. The failed items have not been deleted."
    );
    assert!(
        !host.app().trash.open
            && !held.cancelled(mv_req)
            && host.app().browser().is_current_operation(mv_req)
    );
    send_key(&mut host, KeyEvent::from(Key::Escape));
    assert!(host.run_until(PATIENCE, |h| error_dialog::shown_details(h.app()).is_none()));

    // Finish the move, then open confirmation and start another move before confirming.
    held.emit(
        mv_req,
        OperationEvent::Pasted {
            request_id: mv_req,
            locations: Vec::new(),
        },
    );
    assert!(host.run_until(PATIENCE, |h| !h.app().browser().has_foreground_operation()));

    // 2. delete_confirmed refuses if a foreground move starts while the confirmation dialog is open.
    let trash_req2 = start_docked_trash(&mut host, &l2);
    held.emit(
        trash_req2,
        OperationEvent::CompletedWithErrors {
            request_id: trash_req2,
            deleted_locations: Vec::new(),
            retryable_locations: vec![l2.clone()],
            has_non_retryable_failures: false,
            message: "second.txt: This location doesn't support Trash.".into(),
            blocker: None,
        },
    );
    wait_dialog_title(&mut host, "Permanently delete 1 item?");
    let mv_req2 = start_foreground_move(&mut host, &mv_l, &dst_l);
    click_button_virtual(&mut host, "Permanently delete 1 item");
    assert!(host.run_until(PATIENCE, |h| {
        error_dialog::shown_details(h.app()).is_some_and(|d| d.2 == "Another operation is active")
    }));
    assert!(!held.cancelled(mv_req2) && host.app().browser().is_current_operation(mv_req2));
    send_key(&mut host, KeyEvent::from(Key::Escape));
    assert!(host.run_until(PATIENCE, |h| error_dialog::shown_details(h.app()).is_none()));
    held.emit(
        mv_req2,
        OperationEvent::Pasted {
            request_id: mv_req2,
            locations: Vec::new(),
        },
    );
    assert!(host.run_until(PATIENCE, |h| !h.app().browser().has_foreground_operation()));

    // 3. Retry docks an undocked backgroundable copy before opening confirmation.
    let mut copy_req = None;
    host.runtime().update(|app, _| {
        let entry = app
            .browser
            .entries_named(&HashSet::from(["first.txt".into()]));
        app.browser.transfer(
            dst_l.clone(),
            vec![PasteItem {
                source: mv_l.clone(),
                conflict: TransferConflict::FailIfExists,
                target_name: None,
            }],
            false,
            false,
        );
        copy_req = app.browser.last_started_operation();
        let tab = shell::tabs::shown_tab(app);
        let action = super::delete_retry_action(tab, entry);
        let mut tx = rune::Tx::default();
        error_dialog::run_action_for_test(&action, app, &mut tx);
    });
    let copy_req = copy_req.expect("copy");
    wait_dialog_title(&mut host, "Permanently delete 1 item?");
    assert!(
        !held.cancelled(copy_req)
            && host.app().browser().is_background_operation(copy_req)
            && !host.app().browser().has_foreground_operation()
    );
    send_key(&mut host, KeyEvent::from(Key::Escape));
    wait_no_dialog(&mut host);
    held.emit(
        copy_req,
        OperationEvent::Pasted {
            request_id: copy_req,
            locations: Vec::new(),
        },
    );
    assert!(host.run_until(PATIENCE, |h| !h.app().browser().has_background_operations()));
}

#[test]
fn hidden_tab_delete_retry_survives_unrelated_tab_close_and_targets_origin_tab() {
    hosted(
        MODULE,
        "hidden_tab_delete_retry_survives_unrelated_tab_close_and_targets_origin_tab",
        run_hidden_tab_delete_retry,
    );
}

fn run_hidden_tab_delete_retry(mut host: Offscreen) {
    let fixture = tempfile::tempdir().expect("fixture");
    let (dir1, dir2) = (fixture.path().join("tab1"), fixture.path().join("tab2"));
    std::fs::create_dir_all(&dir1).expect("dir1");
    std::fs::create_dir_all(&dir2).expect("dir2");
    let (f1, f2) = (dir1.join("a.txt"), dir1.join("b.txt"));
    std::fs::write(&f1, b"a").expect("f1");
    std::fs::write(&f2, b"b").expect("f2");
    let (loc1, loc2, l1, l2) = (
        Location::local(&dir1),
        Location::local(&dir2),
        Location::local(&f1),
        Location::local(&f2),
    );

    host.app().open(loc1.clone());
    assert!(host.run_until(PATIENCE, |h| {
        h.app().browser().location_at(0).as_ref() == Some(&loc1)
            && h.app()
                .browser()
                .column_entry_counts(0)
                .is_some_and(|c| c.total >= 2)
    }));
    let held1 = Rc::new(HeldOperations::default());
    host.app().browser().set_operation_provider(held1.clone());
    let tab1 = shell::tabs::shown_tab(host.app());

    let req1 = start_docked_trash(&mut host, &l1);
    let req2 = start_docked_trash(&mut host, &l2);

    // Open Tab 2 so Tab 1 is hidden, with its own HeldOperations provider.
    let held2 = Rc::new(HeldOperations::default());
    let mut tab2 = tab1;
    host.runtime().update(|app, tx| {
        tab2 = shell::tabs::open(app, Some(loc2.clone()), 1, tx);
        app.browser.set_operation_provider(held2.clone());
    });
    assert!(host.run_until(PATIENCE, |h| {
        h.app().browser().active_location().as_ref() == Some(&loc2)
    }));

    // 1. Hidden Tab 1 error dialog with retry opens over Tab 2; confirming deletes on Tab 1's browser.
    let tab1_before = shell::tabs::tab_browser(host.app(), tab1)
        .expect("tab1")
        .last_started_operation();
    held1.emit(
        req1,
        OperationEvent::CompletedWithErrors {
            request_id: req1,
            deleted_locations: Vec::new(),
            retryable_locations: vec![l1.clone()],
            has_non_retryable_failures: true,
            message:
                "other.txt: Permission denied\n\n• a.txt: This location doesn't support Trash."
                    .into(),
            blocker: None,
        },
    );
    wait_dialog_title(&mut host, "Completed with errors");
    click_button(&mut host, "Delete Permanently");
    wait_dialog_title(&mut host, "Permanently delete 1 item?");
    click_button(&mut host, "Permanently delete 1 item");
    wait_no_dialog(&mut host);
    assert!(host.run_until(PATIENCE, |h| {
        shell::tabs::tab_browser(h.app(), tab1)
            .expect("tab1")
            .last_started_operation()
            != tab1_before
    }));
    assert_eq!(
        shell::tabs::tab_browser(host.app(), tab2)
            .expect("tab2")
            .last_started_operation(),
        None
    );
    let retry_req = shell::tabs::tab_browser(host.app(), tab1)
        .expect("tab1")
        .last_started_operation()
        .expect("retry_req");
    held1.emit(
        retry_req,
        OperationEvent::Deleted {
            request_id: retry_req,
            locations: vec![l1],
        },
    );
    assert!(host.run_until(PATIENCE, |h| {
        !shell::tabs::tab_browser(h.app(), tab1)
            .expect("tab1")
            .is_background_operation(retry_req)
    }));

    // 2. Hidden Tab 1 direct confirmation survives closing unrelated shown Tab 2 and runs on Tab 1.
    held1.emit(
        req2,
        OperationEvent::CompletedWithErrors {
            request_id: req2,
            deleted_locations: Vec::new(),
            retryable_locations: vec![l2.clone()],
            has_non_retryable_failures: false,
            message: "b.txt: This location doesn't support Trash.".into(),
            blocker: None,
        },
    );
    wait_dialog_title(&mut host, "Permanently delete 1 item?");
    host.runtime()
        .update(move |app, tx| assert!(shell::tabs::close(app, tab2, tx)));
    assert_eq!(shell::tabs::shown_tab(host.app()), tab1);
    assert!(host.app().trash.open);
    let before2 = host.app().browser().last_started_operation();
    click_button(&mut host, "Permanently delete 1 item");
    wait_no_dialog(&mut host);
    assert!(host.run_until(PATIENCE, |h| {
        h.app().browser().last_started_operation() != before2
    }));
    let retry_req2 = host
        .app()
        .browser()
        .last_started_operation()
        .expect("retry2");
    held1.emit(
        retry_req2,
        OperationEvent::Deleted {
            request_id: retry_req2,
            locations: vec![l2],
        },
    );
    assert!(host.run_until(PATIENCE, |h| {
        !h.app().browser().has_background_operations()
    }));

    // 3. carry_confirm defers into waiting instead of stacking on an open Empty Trash dialog.
    let mut tab3 = tab1;
    host.runtime().update(|app, tx| {
        tab3 = shell::tabs::open(app, Some(loc2.clone()), 1, tx);
        app.trash.empty.open = true;
        shell::tabs::show(app, tab1, tx);
        let entries = app.browser.entries_named(&HashSet::from(["a.txt".into()]));
        crate::trash::show_for_tab(app, tab1, entries, crate::trash::Kind::TrashUnavailable);
        assert!(app.trash.open);
        shell::tabs::show(app, tab3, tx);
    });
    assert!(
        !host.app().trash.open
            && host.app().trash.empty.open
            && !host.app().trash.waiting.is_empty()
    );
    host.runtime().update(|app, _| app.trash.empty.open = false);
    wait_dialog_title(&mut host, "Permanently delete 1 item?");
    assert_eq!(
        host.app().trash.confirm.as_ref().map(|c| c.origin_tab),
        Some(tab1)
    );
    send_key(&mut host, KeyEvent::from(Key::Escape));
    wait_no_dialog(&mut host);
}
