// SPDX-License-Identifier: MIT

use std::{cell::RefCell, collections::HashSet, path::PathBuf, rc::Rc};

use rune::{Key, KeyEvent, Mods};
use serde_json::Value;
use strata_core::model::Location;
use strata_fs::services::{
    CancelledOperation, CompressRequest, CreateDirectoryRequest, CreateFileRequest, DeleteBlocker,
    DeleteRequest, ExtractRequest, LoadHandle, OperationEvent, OperationProvider,
    OperationRequestId, PasteRequest, PlaceEntryRequest, RecoverRequest, RenameRequest,
    RestoreRequest, UndoCopyRequest, UndoMergeRequest, UndoMoveRequest, UndoRenameRequest,
};

use super::{
    DeleteErrorRetry, Failed, REVEAL_NAME_CHARS, completed_with_errors, reveal_accessible_label,
    reveal_label, show_partial_operation_failure,
};
use crate::{
    App, error_dialog,
    host::offscreen::Offscreen,
    test_support::{PATIENCE, hosted, send_key},
};

const MODULE: &str = "trash::delete_error::tests";

fn collect_role<'a>(node: &'a Value, role: &str, out: &mut Vec<&'a Value>) {
    for child in node["children"].as_array().map_or(&[][..], Vec::as_slice) {
        if child["role"] == role {
            out.push(child);
        }
        collect_role(child, role, out);
    }
}

fn dialog_buttons(host: &Offscreen) -> Option<(String, Vec<String>, Option<String>)> {
    let tree = host.tree();
    let mut dialogs = Vec::new();
    collect_role(&tree, "dialog", &mut dialogs);
    let dialog = dialogs.first()?;
    let mut buttons = Vec::new();
    collect_role(dialog, "button", &mut buttons);
    collect_role(dialog, "default-button", &mut buttons);
    let mut labels = Vec::new();
    let mut focused = None;
    for button in buttons {
        let name = button["name"].as_str().unwrap_or_default().to_owned();
        if button["states"]
            .as_array()
            .is_some_and(|states| states.iter().any(|state| state == "focused"))
        {
            focused = Some(name.clone());
        }
        labels.push(name);
    }
    Some((
        dialog["name"].as_str().unwrap_or_default().to_owned(),
        labels,
        focused,
    ))
}

fn wait_dialog(host: &mut Offscreen, expected: &str) -> (Vec<String>, Option<String>) {
    let shown = host.run_until(PATIENCE, |host| {
        dialog_buttons(host).is_some_and(|(title, _, _)| title == expected)
    });
    assert!(
        shown,
        "expected dialog {expected:?}, got {:?}",
        dialog_buttons(host)
    );
    let (_, labels, focused) = dialog_buttons(host).expect("dialog");
    (labels, focused)
}

fn wait_no_dialog(host: &mut Offscreen) {
    let gone = host.run_until(PATIENCE, |host| dialog_buttons(host).is_none());
    assert!(gone, "dialog remained open: {:?}", dialog_buttons(host));
}

fn click_button(host: &mut Offscreen, label: &str) {
    while host.turn() {
        host.runtime().settle_all();
    }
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
    let elements = host.runtime().elements();
    let drawn = elements
        .iter()
        .find(|element| !element.exiting && element.key.as_deref() == Some(key.as_str()))
        .unwrap_or_else(|| panic!("button {label:?} ({key}) is not drawn"));
    let [x, y, w, h] = drawn.visible;
    let (x, y) = (x + w / 2.0, y + h / 2.0);
    host.runtime().pointer_move(x, y);
    host.runtime().pointer_down(x, y);
    host.turn();
    host.runtime().pointer_up(x, y);
    while host.turn() {}
}

#[test]
fn show_in_folder_names_one_of_several_blockers_and_selects_it() {
    hosted(
        MODULE,
        "show_in_folder_names_one_of_several_blockers_and_selects_it",
        |mut host| {
            let fixture = tempfile::tempdir().expect("fixture");
            let root = fixture.path().join("to-delete");
            let nested = root.join("nested");
            std::fs::create_dir_all(&nested).expect("folder");
            std::fs::write(nested.join("blocked.txt"), b"keep").expect("blocker");

            for (one_of_several, label) in [
                (false, "Show in Folder"),
                (true, "Show “blocked.txt” in Folder"),
            ] {
                let start = Location::local(fixture.path());
                host.app().open(start.clone());
                assert!(
                    host.run_until(PATIENCE, |host| {
                        host.app().browser().location_at(0).as_ref() == Some(&start)
                            && host.app().browser().column_entry_counts(0).is_some()
                    }),
                    "initial folder listed"
                );
                let blocker = DeleteBlocker {
                    root: root.clone(),
                    child: PathBuf::from("nested/blocked.txt"),
                    one_of_several,
                };
                host.runtime().update(move |app: &mut App, _| {
                    show_partial_operation_failure(
                        app,
                        "to-delete/nested/blocked.txt: Permission denied".into(),
                        Some(blocker),
                        DeleteErrorRetry {
                            entries: Vec::new(),
                            require_choice: false,
                        },
                    );
                });
                let (buttons, focused) = wait_dialog(&mut host, "Completed with errors");
                assert!(buttons.iter().any(|name| name == "Close"), "{buttons:?}");
                assert!(buttons.iter().any(|name| name == label), "{buttons:?}");
                assert!(
                    !buttons.iter().any(|name| name == "Delete Permanently"),
                    "permission refusal must not offer permanent delete: {buttons:?}"
                );
                assert_eq!(focused.as_deref(), Some("Close"));

                click_button(&mut host, label);
                wait_no_dialog(&mut host);

                let expected_item = Location::local(nested.join("blocked.txt"));
                let expected_dir = Location::local(&nested);
                let revealed = host.run_until(PATIENCE, |host| {
                    host.app().browser().active_location().as_ref() == Some(&expected_dir)
                        && host
                            .app()
                            .browser()
                            .focused_item()
                            .is_some_and(|(_, _, entry)| entry.location == expected_item)
                });
                assert!(revealed, "blocker should be revealed and selected");
            }
        },
    );
}

#[test]
fn unverifiable_blocker_shows_unable_to_open_location() {
    hosted(
        MODULE,
        "unverifiable_blocker_shows_unable_to_open_location",
        |mut host| {
            let fixture = tempfile::tempdir().expect("fixture");
            let root = fixture.path().join("to-delete");
            std::fs::create_dir_all(&root).expect("folder");
            host.app().open(Location::local(fixture.path()));
            assert!(host.run_until(PATIENCE, |host| {
                host.app().browser().column_entry_counts(0).is_some()
            }));

            let blocker = DeleteBlocker {
                root,
                child: PathBuf::from("gone/missing.txt"),
                one_of_several: false,
            };
            host.runtime().update(move |app: &mut App, _| {
                show_partial_operation_failure(
                    app,
                    "to-delete/gone/missing.txt: Permission denied".into(),
                    Some(blocker),
                    DeleteErrorRetry {
                        entries: Vec::new(),
                        require_choice: false,
                    },
                );
            });
            wait_dialog(&mut host, "Completed with errors");
            click_button(&mut host, "Show in Folder");

            wait_dialog(&mut host, "Unable to open location");
            let details = error_dialog::shown_details(host.app()).expect("error details");
            assert_eq!(details.4, "The item's location could not be verified.");
        },
    );
}

#[test]
fn mixed_failures_offer_done_reveal_and_delete_permanently() {
    hosted(
        MODULE,
        "mixed_failures_offer_done_reveal_and_delete_permanently",
        |mut host| {
            let fixture = tempfile::tempdir().expect("fixture");
            let retry_file = fixture.path().join("retryable.txt");
            let root = fixture.path().join("blocked-dir");
            std::fs::write(&retry_file, b"retry").expect("retryable");
            std::fs::create_dir_all(&root).expect("blocked dir");
            std::fs::write(root.join("locked.txt"), b"locked").expect("locked");

            host.app().open(Location::local(fixture.path()));
            assert!(host.run_until(PATIENCE, |host| {
                host.app()
                    .browser()
                    .column_entry_counts(0)
                    .is_some_and(|counts| counts.total >= 2)
            }));

            let retry_location = Location::local(&retry_file);
            let blocker = DeleteBlocker {
                root,
                child: PathBuf::from("locked.txt"),
                one_of_several: true,
            };
            host.runtime().update(move |app: &mut App, _| {
                let names = HashSet::from(["retryable.txt".to_owned()]);
                let request_id = OperationRequestId(1);
                app.trash.foreground_trashing =
                    Some((request_id, app.browser.entries_named(&names)));
                completed_with_errors(
                    app,
                    Some(request_id),
                    Failed {
                        message: "blocked-dir/locked.txt: Permission denied\n\n• retryable.txt: This location doesn't support Trash.".into(),
                        retryable: vec![retry_location],
                        others_failed: true,
                        blocker: Some(blocker),
                    },
                );
            });

            let (buttons, focused) = wait_dialog(&mut host, "Completed with errors");
            let footer_labels: Vec<&str> = buttons
                .iter()
                .map(String::as_str)
                .filter(|name| *name != "Close dialog")
                .collect();
            assert_eq!(
                footer_labels,
                ["Show “locked.txt” in Folder", "Done", "Delete Permanently"],
                "expected [Reveal, Done, Retry] footer order: {buttons:?}"
            );
            assert_eq!(focused.as_deref(), Some("Delete Permanently"));
            while host.turn() {
                host.runtime().settle_all();
            }
            let elements = host.runtime().elements();
            let find_key = |key: &str| {
                elements
                    .iter()
                    .find(|el| !el.exiting && el.key.as_deref() == Some(key))
                    .cloned()
                    .unwrap_or_else(|| panic!("missing {key}"))
            };
            let reveal = find_key("error-reveal");
            let done = find_key("error-secondary");
            let retry = find_key("error-primary");
            assert!(
                reveal.rect[0] < done.rect[0] && done.rect[0] < retry.rect[0],
                "expected horizontal [Reveal, Done, Retry] order: {:?} {:?} {:?}",
                reveal.rect,
                done.rect,
                retry.rect
            );

            click_button(&mut host, "Delete Permanently");
            let (_, focused) = wait_dialog(&mut host, "Permanently delete 1 item?");
            assert_eq!(focused.as_deref(), Some("Cancel"));

            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Escape,
                    mods: Mods::default(),
                },
            );
            wait_no_dialog(&mut host);
            assert!(retry_file.exists(), "Escape should keep the retryable file");
        },
    );
}

type Emit = Rc<dyn Fn(OperationEvent)>;

#[derive(Default)]
struct HeldDeletes {
    asked: RefCell<Vec<(OperationRequestId, Emit)>>,
}

impl HeldDeletes {
    fn asked(&self) -> usize {
        self.asked.borrow().len()
    }

    fn report(&self, index: usize, event: impl FnOnce(OperationRequestId) -> OperationEvent) {
        let (request_id, emit) = self.asked.borrow()[index].clone();
        emit(event(request_id));
    }
}

macro_rules! not_asked {
    ($($method:ident: $request:ty),* $(,)?) => {
        $(fn $method(&self, _: $request, _: Emit) -> LoadHandle {
            unreachable!(concat!("this provider does not hold ", stringify!($method)))
        })*
    };
}

impl OperationProvider for HeldDeletes {
    fn delete(&self, request: DeleteRequest, emit: Emit) -> LoadHandle {
        self.asked.borrow_mut().push((request.id, emit));
        LoadHandle::new(|| {})
    }

    not_asked!(
        rename: RenameRequest,
        place_entry: PlaceEntryRequest,
        create_directory: CreateDirectoryRequest,
        create_file: CreateFileRequest,
        paste: PasteRequest,
        undo_move: UndoMoveRequest,
        undo_rename: UndoRenameRequest,
        undo_copy: UndoCopyRequest,
        undo_merge: UndoMergeRequest,
        restore: RestoreRequest,
        recover: RecoverRequest,
        compress: CompressRequest,
        extract: ExtractRequest,
    );
}

fn select_only(host: &mut Offscreen, location: &Location) {
    let location = location.clone();
    host.runtime().update(move |app: &mut App, tx| {
        let id = crate::shell::id_of(app, &location);
        let view = crate::shell::shown_view(app).expect("a view");
        (view.rows.select_only)(app, (0, id), tx);
    });
    while host.turn() {}
}

fn start_docked_trash(host: &mut Offscreen, location: &Location, held: &HeldDeletes, want: usize) {
    select_only(host, location);
    send_key(
        host,
        KeyEvent {
            key: Key::Delete,
            mods: Mods::default(),
        },
    );
    let docked = host.run_until(PATIENCE, |host| {
        held.asked() == want
            && host.app().browser().has_background_operations()
            && !host.app().browser().has_foreground_operation()
    });
    assert!(docked, "Move to Trash #{want} should dock in background");
}

fn node_contains_name(node: &Value, expected: &str) -> bool {
    if node["name"] == expected {
        return true;
    }
    node["children"]
        .as_array()
        .map_or(&[][..], Vec::as_slice)
        .iter()
        .any(|child| node_contains_name(child, expected))
}

fn dialog_contains_text(host: &Offscreen, expected: &str) -> bool {
    let tree = host.tree();
    let mut dialogs = Vec::new();
    collect_role(&tree, "dialog", &mut dialogs);
    dialogs
        .first()
        .is_some_and(|dialog| node_contains_name(dialog, expected))
}

#[test]
fn concurrent_docked_trash_preserves_fallback_dialog_and_retry_for_each_operation() {
    hosted(
        MODULE,
        "concurrent_docked_trash_preserves_fallback_dialog_and_retry_for_each_operation",
        |mut host| {
            let fixture = tempfile::tempdir().expect("fixture");
            let first = fixture.path().join("first.txt");
            let second = fixture.path().join("second.txt");
            std::fs::write(&first, b"one").expect("first");
            std::fs::write(&second, b"two").expect("second");

            host.app().open(Location::local(fixture.path()));
            assert!(host.run_until(PATIENCE, |host| {
                host.app()
                    .browser()
                    .column_entry_counts(0)
                    .is_some_and(|counts| counts.total >= 2)
            }));
            while host.turn() {}

            let held = Rc::new(HeldDeletes::default());
            let provider: Rc<dyn OperationProvider> = held.clone();
            host.runtime().update(move |app: &mut App, _| {
                app.browser.set_operation_provider(provider);
            });

            let first_location = Location::local(&first);
            let second_location = Location::local(&second);
            start_docked_trash(&mut host, &first_location, &held, 1);
            start_docked_trash(&mut host, &second_location, &held, 2);

            // Operation A fails with TrashUnsupported after Operation B has started.
            held.report(0, |request_id| OperationEvent::CompletedWithErrors {
                request_id,
                deleted_locations: Vec::new(),
                retryable_locations: vec![first_location.clone()],
                has_non_retryable_failures: false,
                message: "first.txt: This location doesn't support Trash.".into(),
                blocker: None,
            });
            let (_, focused) = wait_dialog(&mut host, "Permanently delete 1 item?");
            assert_eq!(focused.as_deref(), Some("Cancel"));
            assert!(
                dialog_contains_text(&host, "first.txt"),
                "fallback dialog should list Operation A's entry"
            );
            assert!(
                !dialog_contains_text(&host, "second.txt"),
                "fallback dialog must not list Operation B's entry"
            );

            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Escape,
                    mods: Mods::default(),
                },
            );
            wait_no_dialog(&mut host);

            // Operation B then finishes with mixed failures and still offers Delete Permanently.
            held.report(1, |request_id| OperationEvent::CompletedWithErrors {
                request_id,
                deleted_locations: Vec::new(),
                retryable_locations: vec![second_location.clone()],
                has_non_retryable_failures: true,
                message: "other.txt: Permission denied\n\n• second.txt: This location doesn't support Trash.".into(),
                blocker: None,
            });
            let (buttons, focused) = wait_dialog(&mut host, "Completed with errors");
            assert!(
                buttons.iter().any(|name| name == "Delete Permanently"),
                "retry button should be preserved for Operation B: {buttons:?}"
            );
            assert_eq!(focused.as_deref(), Some("Delete Permanently"));

            click_button(&mut host, "Delete Permanently");
            let (_, focused) = wait_dialog(&mut host, "Permanently delete 1 item?");
            assert_eq!(focused.as_deref(), Some("Cancel"));
            assert!(
                dialog_contains_text(&host, "second.txt"),
                "retry dialog should list Operation B's entry"
            );
            assert!(
                host.app().trash.foreground_trashing.is_none()
                    && host.app().trash.docked_trashing.is_empty(),
                "completed trash requests should be removed from tracking"
            );
        },
    );
}

#[test]
fn docked_trash_completion_and_cancellation_release_tracked_entries() {
    hosted(
        MODULE,
        "docked_trash_completion_and_cancellation_release_tracked_entries",
        |mut host| {
            let fixture = tempfile::tempdir().expect("fixture");
            let first = fixture.path().join("first.txt");
            let second = fixture.path().join("second.txt");
            let third = fixture.path().join("third.txt");
            std::fs::write(&first, b"one").expect("first");
            std::fs::write(&second, b"two").expect("second");
            std::fs::write(&third, b"three").expect("third");

            host.app().open(Location::local(fixture.path()));
            assert!(host.run_until(PATIENCE, |host| {
                host.app()
                    .browser()
                    .column_entry_counts(0)
                    .is_some_and(|counts| counts.total >= 3)
            }));
            while host.turn() {}

            let held = Rc::new(HeldDeletes::default());
            let provider: Rc<dyn OperationProvider> = held.clone();
            host.runtime().update(move |app: &mut App, _| {
                app.browser.set_operation_provider(provider);
            });

            let first_location = Location::local(&first);
            let second_location = Location::local(&second);
            let third_location = Location::local(&third);
            start_docked_trash(&mut host, &first_location, &held, 1);
            start_docked_trash(&mut host, &second_location, &held, 2);
            start_docked_trash(&mut host, &third_location, &held, 3);
            assert!(host.app().trash.foreground_trashing.is_none());
            assert_eq!(host.app().trash.docked_trashing.len(), 3);

            held.report(0, |request_id| OperationEvent::Deleted {
                request_id,
                locations: vec![first_location.clone()],
            });
            held.report(1, |request_id| OperationEvent::Cancelled {
                request_id,
                result: CancelledOperation {
                    completed: Vec::new(),
                    failed: Vec::new(),
                    not_attempted: vec![second_location.clone()],
                    affected_locations: HashSet::new(),
                },
            });
            held.report(2, |request_id| OperationEvent::Failed {
                request_id,
                message: "I/O error".into(),
                password_failure: None,
            });

            let cleared = host.run_until(PATIENCE, |host| {
                host.app().trash.foreground_trashing.is_none()
                    && host.app().trash.docked_trashing.is_empty()
            });
            assert!(
                cleared,
                "finished, cancelled, and failed trash operations should release tracked entries"
            );
        },
    );
}

#[test]
fn preflight_operation_failure_does_not_drop_docked_trash_fallback_dialog() {
    hosted(
        MODULE,
        "preflight_operation_failure_does_not_drop_docked_trash_fallback_dialog",
        |mut host| {
            let fixture = tempfile::tempdir().expect("fixture");
            let first = fixture.path().join("first.txt");
            std::fs::write(&first, b"one").expect("first");

            let parent = Location::local(fixture.path());
            host.app().open(parent.clone());
            assert!(host.run_until(PATIENCE, |host| {
                host.app()
                    .browser()
                    .column_entry_counts(0)
                    .is_some_and(|counts| counts.total >= 1)
            }));
            while host.turn() {}

            let held = Rc::new(HeldDeletes::default());
            let provider: Rc<dyn OperationProvider> = held.clone();
            host.runtime().update(move |app: &mut App, _| {
                app.browser.set_operation_provider(provider);
            });

            let first_location = Location::local(&first);
            start_docked_trash(&mut host, &first_location, &held, 1);

            // Trigger an unrelated pre-flight OperationFailed that does not call begin_operation().
            host.runtime().update(move |app: &mut App, _| {
                app.browser.create_exact_entry(parent, "a/b".into(), false);
            });
            wait_dialog(&mut host, "Unable to complete operation");
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Escape,
                    mods: Mods::default(),
                },
            );
            wait_no_dialog(&mut host);

            // The docked Move to Trash then fails with TrashUnsupported and must still open its fallback dialog.
            held.report(0, |request_id| OperationEvent::CompletedWithErrors {
                request_id,
                deleted_locations: Vec::new(),
                retryable_locations: vec![first_location.clone()],
                has_non_retryable_failures: false,
                message: "first.txt: This location doesn't support Trash.".into(),
                blocker: None,
            });
            let (_, focused) = wait_dialog(&mut host, "Permanently delete 1 item?");
            assert_eq!(focused.as_deref(), Some("Cancel"));
            assert!(
                dialog_contains_text(&host, "first.txt"),
                "fallback dialog should still list the docked operation's entry"
            );
            assert!(
                host.app().trash.foreground_trashing.is_none()
                    && host.app().trash.docked_trashing.is_empty(),
                "tracked entries should be empty after the docked operation completes"
            );
        },
    );
}

#[test]
fn reveal_label_middle_ellipsizes_long_ascii_and_utf8_blocker_names() {
    let make = |child: &str, one_of_several: bool| DeleteBlocker {
        root: PathBuf::from("/tmp/root"),
        child: PathBuf::from(child),
        one_of_several,
    };

    assert_eq!(
        reveal_label(&make(
            "sub/very_long_name_0123456789_abcdefghijklmnopqrstuvwxyz.txt",
            false
        )),
        "Show in Folder"
    );
    assert_eq!(
        reveal_label(&make("sub/blocked.txt", true)),
        "Show “blocked.txt” in Folder"
    );

    let exact = format!("{}.txt", "a".repeat(REVEAL_NAME_CHARS - 4));
    assert_eq!(
        reveal_label(&make(&exact, true)),
        format!("Show “{exact}” in Folder")
    );

    let long_ascii = "very_long_blocker_name_0123456789_abcdefghijklmnopqrstuvwxyz_0123456789_abcdefghijklmnopqrstuvwxyz_end.txt";
    let ascii_blocker = make(&format!("blk1/sub1/{long_ascii}"), true);
    let ascii_label = reveal_label(&ascii_blocker);
    let inner_ascii = ascii_label
        .strip_prefix("Show “")
        .and_then(|s| s.strip_suffix("” in Folder"))
        .expect("localized reveal template intact");
    assert_eq!(inner_ascii.chars().count(), REVEAL_NAME_CHARS);
    assert!(inner_ascii.contains('…'), "{inner_ascii}");
    assert!(
        inner_ascii.starts_with("very_long_blocker"),
        "{inner_ascii}"
    );
    assert!(inner_ascii.ends_with("_end.txt"), "{inner_ascii}");
    assert_eq!(
        reveal_accessible_label(&ascii_blocker),
        format!("Show “{long_ascii}” in Folder"),
        "accessible label must preserve full untruncated ASCII filename"
    );

    let long_utf8 = "日本語のとても長いファイル名_éèêë_0123456789_αβγδεζηθικλμ_最終版.txt";
    assert!(long_utf8.chars().count() > REVEAL_NAME_CHARS);
    let utf8_blocker = make(&format!("dir/{long_utf8}"), true);
    let utf8_label = reveal_label(&utf8_blocker);
    let inner_utf8 = utf8_label
        .strip_prefix("Show “")
        .and_then(|s| s.strip_suffix("” in Folder"))
        .expect("localized reveal template intact for utf8");
    assert_eq!(inner_utf8.chars().count(), REVEAL_NAME_CHARS);
    assert!(inner_utf8.contains('…'), "{inner_utf8}");
    assert!(inner_utf8.starts_with("日本語のとても長い"), "{inner_utf8}");
    assert!(inner_utf8.ends_with("最終版.txt"), "{inner_utf8}");
    assert_eq!(
        reveal_accessible_label(&utf8_blocker),
        format!("Show “{long_utf8}” in Folder"),
        "accessible label must preserve full untruncated UTF-8 filename"
    );
}

#[test]
fn completed_with_errors_long_blocker_stays_inside_dialog_and_reveals_on_click() {
    hosted(
        MODULE,
        "completed_with_errors_long_blocker_stays_inside_dialog_and_reveals_on_click",
        |mut host| {
            let fixture = tempfile::tempdir().expect("fixture");
            let long_name = "very_long_blocker_name_0123456789_abcdefghijklmnopqrstuvwxyz_0123456789_abcdefghijklmnopqrstuvwxyz_end.txt";
            assert!(long_name.len() >= 100);
            let root = fixture.path().join("blk1");
            let sub = root.join("sub1");
            std::fs::create_dir_all(&sub).expect("blk1/sub1");
            std::fs::write(sub.join(long_name), b"locked").expect("long blocker");

            let start = Location::local(fixture.path());
            host.app().open(start.clone());
            assert!(host.run_until(PATIENCE, |host| {
                host.app().browser().location_at(0).as_ref() == Some(&start)
                    && host.app().browser().column_entry_counts(0).is_some()
            }));

            let blocker = DeleteBlocker {
                root: root.clone(),
                child: PathBuf::from(format!("sub1/{long_name}")),
                one_of_several: true,
            };
            let expected_visible = reveal_label(&blocker);
            let expected_accessible = reveal_accessible_label(&blocker);
            assert_ne!(
                expected_visible, expected_accessible,
                "long blocker must shorten visible label while preserving full accessible name"
            );
            let message = format!(
                "2 items could not be deleted. The remaining items were processed.\n\n\
• blk1/sub1/{long_name}: Permission denied\n\n\
• blk2/sub2/second_blocker.txt: Permission denied"
            );
            let shown_message = message.clone();
            host.runtime().update(move |app: &mut App, _| {
                show_partial_operation_failure(
                    app,
                    shown_message,
                    Some(blocker),
                    DeleteErrorRetry {
                        entries: Vec::new(),
                        require_choice: false,
                    },
                );
            });
            let (buttons, _) = wait_dialog(&mut host, "Completed with errors");
            assert!(
                buttons.iter().any(|name| name == &expected_accessible),
                "expected full accessible reveal label {expected_accessible:?} in {buttons:?}"
            );

            for viewport in [(1200.0, 760.0), (460.0, 420.0)] {
                host.runtime().set_viewport(viewport, 1.0);
                for _ in 0..4 {
                    let _ = host.step_virtual(1.0 / 60.0);
                }
                while host.turn() {
                    host.runtime().settle_all();
                }

                let elements = host.runtime().elements();
                let find_key = |key: &str| {
                    elements
                        .iter()
                        .find(|el| !el.exiting && el.key.as_deref() == Some(key))
                        .cloned()
                        .unwrap_or_else(|| panic!("vp={viewport:?}: missing {key}"))
                };
                let dialog = find_key("error-dialog");
                let body = find_key("error-body");
                let secondary = find_key("error-secondary");
                let primary = find_key("error-primary");
                let paragraph = elements
                    .iter()
                    .find(|el| !el.exiting && el.label.as_deref() == Some(message.as_str()))
                    .cloned()
                    .unwrap_or_else(|| panic!("vp={viewport:?}: missing error message paragraph"));
                assert_eq!(
                    secondary.label.as_deref(),
                    Some(expected_accessible.as_str()),
                    "vp={viewport:?}: button accessible label must stay untruncated"
                );
                assert!(
                    elements.iter().any(|el| {
                        !el.exiting && el.text.as_deref() == Some(expected_visible.as_str())
                    }),
                    "vp={viewport:?}: drawn reveal text must be middle-ellipsized ({expected_visible:?})"
                );

                for (name, btn) in [("error-secondary", &secondary), ("error-primary", &primary)] {
                    assert!(
                        btn.rect[0] >= dialog.rect[0] - 0.5
                            && btn.rect[1] >= dialog.rect[1] - 0.5
                            && btn.rect[0] + btn.rect[2] <= dialog.rect[0] + dialog.rect[2] + 0.5
                            && btn.rect[1] + btn.rect[3] <= dialog.rect[1] + dialog.rect[3] + 0.5,
                        "vp={viewport:?}: {name} {:?} overflows dialog {:?}",
                        btn.rect,
                        dialog.rect
                    );
                    assert!(
                        btn.visible[2] >= btn.rect[2] - 1.0 && btn.visible[3] >= btn.rect[3] - 1.0,
                        "vp={viewport:?}: {name} clipped: visible {:?} vs rect {:?}",
                        btn.visible,
                        btn.rect
                    );
                }

                if viewport.0 < 500.0 {
                    assert!(
                        secondary.rect[1] + secondary.rect[3] <= primary.rect[1] + 0.5
                            && (secondary.rect[2] - primary.rect[2]).abs() <= 1.0,
                        "vp={viewport:?}: narrow footer should stack buttons full-width: reveal={:?} primary={:?}",
                        secondary.rect,
                        primary.rect
                    );
                }

                let [text_w, _] = paragraph.text_size.expect("paragraph laid-out text size");
                assert!(
                    paragraph.rect[0] >= body.rect[0] - 0.5
                        && paragraph.rect[0] + paragraph.rect[2]
                            <= body.rect[0] + body.rect[2] + 0.5
                        && paragraph.rect[0] + paragraph.rect[2]
                            <= dialog.rect[0] + dialog.rect[2] + 0.5,
                    "vp={viewport:?}: paragraph {:?} overflows body {:?} or dialog {:?}",
                    paragraph.rect,
                    body.rect,
                    dialog.rect
                );
                assert!(
                    text_w <= paragraph.rect[2] + 0.5,
                    "vp={viewport:?}: paragraph text width {text_w:.1} overflows box width {:.1}",
                    paragraph.rect[2]
                );
            }

            // Still clickable at 460x420 via full accessible name and reveals the 100-char blocker file.
            click_button(&mut host, &expected_accessible);
            wait_no_dialog(&mut host);

            let expected_item = Location::local(sub.join(long_name));
            let expected_dir = Location::local(&sub);
            let revealed = host.run_until(PATIENCE, |host| {
                host.app().browser().active_location().as_ref() == Some(&expected_dir)
                    && host
                        .app()
                        .browser()
                        .focused_item()
                        .is_some_and(|(_, _, entry)| entry.location == expected_item)
            });
            assert!(revealed, "long blocker should be revealed and selected");
        },
    );
}

#[test]
fn mixed_failures_long_blocker_elides_reveal_stays_inside_dialog_and_reveals_on_click() {
    hosted(
        MODULE,
        "mixed_failures_long_blocker_elides_reveal_stays_inside_dialog_and_reveals_on_click",
        |mut host| {
            let fixture = tempfile::tempdir().expect("fixture");
            let retry_file = fixture.path().join("retryable.txt");
            let long_name =
                "very_long_mixed_blocker_0123456789_abcdefghijklmnopqrstuvwxyz_0123456789_end.txt";
            assert!(long_name.chars().count() > 60);
            let root = fixture.path().join("blk-mixed");
            std::fs::write(&retry_file, b"retry").expect("retryable");
            std::fs::create_dir_all(&root).expect("blocked dir");
            std::fs::write(root.join(long_name), b"locked").expect("long blocker");

            host.app().open(Location::local(fixture.path()));
            assert!(host.run_until(PATIENCE, |host| {
                host.app()
                    .browser()
                    .column_entry_counts(0)
                    .is_some_and(|counts| counts.total >= 2)
            }));

            let retry_location = Location::local(&retry_file);
            let blocker = DeleteBlocker {
                root: root.clone(),
                child: PathBuf::from(long_name),
                one_of_several: true,
            };
            let expected_visible = reveal_label(&blocker);
            let expected_accessible = reveal_accessible_label(&blocker);
            assert_ne!(expected_visible, expected_accessible);
            assert!(expected_visible.contains('…'), "{expected_visible}");

            host.runtime().update(move |app: &mut App, _| {
                let names = HashSet::from(["retryable.txt".to_owned()]);
                let request_id = OperationRequestId(2);
                app.trash.foreground_trashing =
                    Some((request_id, app.browser.entries_named(&names)));
                completed_with_errors(
                    app,
                    Some(request_id),
                    Failed {
                        message: format!(
                            "blk-mixed/{long_name}: Permission denied\n\n\
• retryable.txt: This location doesn't support Trash."
                        ),
                        retryable: vec![retry_location],
                        others_failed: true,
                        blocker: Some(blocker),
                    },
                );
            });

            let (buttons, focused) = wait_dialog(&mut host, "Completed with errors");
            assert_eq!(focused.as_deref(), Some("Delete Permanently"));
            assert!(
                buttons.iter().any(|name| name == &expected_accessible),
                "expected untruncated accessible name {expected_accessible:?} in {buttons:?}"
            );

            for viewport in [(1200.0, 760.0), (460.0, 420.0)] {
                host.runtime().set_viewport(viewport, 1.0);
                for _ in 0..4 {
                    let _ = host.step_virtual(1.0 / 60.0);
                }
                while host.turn() {
                    host.runtime().settle_all();
                }

                let elements = host.runtime().elements();
                let find_key = |key: &str| {
                    elements
                        .iter()
                        .find(|el| !el.exiting && el.key.as_deref() == Some(key))
                        .cloned()
                        .unwrap_or_else(|| panic!("vp={viewport:?}: missing {key}"))
                };
                let dialog = find_key("error-dialog");
                let reveal = find_key("error-reveal");
                let done = find_key("error-secondary");
                let retry = find_key("error-primary");
                assert_eq!(reveal.label.as_deref(), Some(expected_accessible.as_str()));
                assert!(
                    elements.iter().any(|el| {
                        !el.exiting && el.text.as_deref() == Some(expected_visible.as_str())
                    }),
                    "vp={viewport:?}: drawn reveal label must be middle-ellipsized ({expected_visible:?})"
                );
                for (name, btn) in [
                    ("error-reveal", &reveal),
                    ("error-secondary", &done),
                    ("error-primary", &retry),
                ] {
                    assert!(
                        btn.rect[0] >= dialog.rect[0] - 0.5
                            && btn.rect[1] >= dialog.rect[1] - 0.5
                            && btn.rect[0] + btn.rect[2] <= dialog.rect[0] + dialog.rect[2] + 0.5
                            && btn.rect[1] + btn.rect[3] <= dialog.rect[1] + dialog.rect[3] + 0.5,
                        "vp={viewport:?}: {name} {:?} overflows dialog {:?}",
                        btn.rect,
                        dialog.rect
                    );
                }
            }

            click_button(&mut host, &expected_accessible);
            wait_no_dialog(&mut host);

            let expected_item = Location::local(root.join(long_name));
            let expected_dir = Location::local(&root);
            let revealed = host.run_until(PATIENCE, |host| {
                host.app().browser().active_location().as_ref() == Some(&expected_dir)
                    && host
                        .app()
                        .browser()
                        .focused_item()
                        .is_some_and(|(_, _, entry)| entry.location == expected_item)
            });
            assert!(
                revealed,
                "long mixed blocker should be revealed and selected"
            );
        },
    );
}
