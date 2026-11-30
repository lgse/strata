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

use super::{DeleteErrorRetry, Failed, completed_with_errors, show_partial_operation_failure};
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
            assert!(buttons.iter().any(|name| name == "Done"), "{buttons:?}");
            assert!(
                buttons
                    .iter()
                    .any(|name| name == "Show “locked.txt” in Folder"),
                "{buttons:?}"
            );
            assert!(
                buttons.iter().any(|name| name == "Delete Permanently"),
                "{buttons:?}"
            );
            assert_eq!(focused.as_deref(), Some("Delete Permanently"));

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
