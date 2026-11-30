// SPDX-License-Identifier: MIT

use std::{
    cell::Cell,
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

use rune::{Key, KeyEvent, Mods};
use strata_core::model::{EntryKind, FileEntry, Location, MetadataValue};

use super::{
    dialog_open, is_running, observed_progress, progress_status, set_test_empty_delay, shown,
    use_test_root,
};
use crate::{
    App,
    commands::{On, Outcome, run},
    error_dialog,
    host::offscreen::Offscreen,
    shell::{
        self,
        close_guard::{self, Refusal},
        tabs,
    },
    startup::{self, UiThread},
    test_support::{PATIENCE, hosted_after, in_own_process, send_key},
    transfer,
};

const MODULE: &str = "trash::empty::tests";

struct EmptyDelayGuard;

impl EmptyDelayGuard {
    fn hold() -> Self {
        set_test_empty_delay(Some(Duration::from_secs(30)));
        Self
    }
}

impl Drop for EmptyDelayGuard {
    fn drop(&mut self) {
        set_test_empty_delay(None);
    }
}

fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").expect("the test's home"))
}

fn seeded_trash(files: usize) -> PathBuf {
    let trash = home().join("seeded-trash");
    fs::create_dir_all(&trash).expect("the Trash");
    for index in 0..files {
        fs::write(trash.join(format!("item-{index}.txt")), "payload").expect("trash file");
    }
    use_test_root(&trash);
    trash
}

fn remaining(trash: &Path) -> usize {
    fs::read_dir(trash).map_or(0, Iterator::count)
}

fn press(host: &mut Offscreen, key: Key) {
    send_key(
        host,
        KeyEvent {
            key,
            mods: Mods::default(),
        },
    );
    host.turn();
}

fn nodes<'a>(node: &'a serde_json::Value, role: &str, found: &mut Vec<&'a serde_json::Value>) {
    for child in node["children"].as_array().map_or(&[][..], Vec::as_slice) {
        if child["role"] == role {
            found.push(child);
        }
        nodes(child, role, found);
    }
}

fn collect_text(node: &serde_json::Value, out: &mut Vec<String>) {
    for field in ["name", "description"] {
        if let Some(value) = node[field].as_str()
            && !value.is_empty()
        {
            out.push(value.to_owned());
        }
    }
    for child in node["children"].as_array().map_or(&[][..], Vec::as_slice) {
        collect_text(child, out);
    }
}

fn dialog_info(host: &Offscreen) -> Option<(String, Option<String>, Vec<String>, usize)> {
    let tree = host.tree();
    let mut dialogs = Vec::new();
    nodes(&tree, "dialog", &mut dialogs);
    let dialog = dialogs.first()?;
    let mut buttons = Vec::new();
    nodes(dialog, "button", &mut buttons);
    nodes(dialog, "default-button", &mut buttons);
    let focused = buttons
        .iter()
        .find(|button| {
            button["states"]
                .as_array()
                .is_some_and(|states| states.iter().any(|state| state == "focused"))
        })
        .and_then(|button| button["name"].as_str())
        .map(str::to_owned);
    let mut texts = Vec::new();
    collect_text(dialog, &mut texts);
    let name = dialog["name"].as_str().unwrap_or_default().to_owned();
    Some((name, focused, texts, dialogs.len()))
}

fn wait_for_dialog_title(host: &mut Offscreen, expected: &str) -> (Option<String>, Vec<String>) {
    let ok = host.run_until(PATIENCE, |h| {
        dialog_info(h).is_some_and(|(title, _, _, _)| title == expected)
    });
    let current = dialog_info(host);
    assert!(ok, "expected dialog {expected:?}, got {current:?}");
    let (_, focused, texts, _) = current.expect("dialog");
    (focused, texts)
}

fn wait_for_no_dialog(host: &mut Offscreen) {
    let closed = host.run_until(PATIENCE, |h| dialog_info(h).is_none());
    assert!(closed, "dialog remained open: {:?}", dialog_info(host));
}

fn trigger_empty_trash(host: &mut Offscreen) {
    host.runtime().update(|app: &mut App, tx| {
        assert_eq!(run(app, "empty-trash", On::Focus, tx), Outcome::Ran);
    });
    host.turn();
}

fn click_dialog_button(host: &mut Offscreen, label: &str) {
    let tree = host.tree();
    let mut buttons = Vec::new();
    nodes(&tree, "button", &mut buttons);
    nodes(&tree, "default-button", &mut buttons);
    let button = buttons
        .iter()
        .find(|node| node["name"] == label)
        .unwrap_or_else(|| panic!("no dialog button {label:?}"));
    let key = button["key"].as_str().expect("keyed button").to_owned();
    let elements = host.runtime().elements();
    let drawn = elements
        .iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(key.as_str()))
        .unwrap_or_else(|| panic!("button {key} is drawn"));
    let [x, y, w, h] = drawn.visible;
    let (x, y) = (x + w / 2.0, y + h / 2.0);
    host.runtime().pointer_move(x, y);
    host.runtime().pointer_down(x, y);
    host.turn();
    host.runtime().pointer_up(x, y);
    host.turn();
}

fn file_entry(name: &str, location: Location) -> FileEntry {
    FileEntry {
        location,
        thumbnail_path: None,
        native_name: name.into(),
        display_name: name.to_owned(),
        kind: EntryKind::File,
        size: MetadataValue::Unknown,
        modified_unix_seconds: MetadataValue::Unknown,
        created_unix_seconds: MetadataValue::Unknown,
        recent_unix_seconds: MetadataValue::Unknown,
        recent_uri: None,
        mode: MetadataValue::Unknown,
        image_dimensions: MetadataValue::Unknown,
        child_count: MetadataValue::Unknown,
        duration_seconds: MetadataValue::Unknown,
        listable: MetadataValue::Unknown,
        is_hidden: false,
    }
}

#[test]
fn confirming_empty_trash_shows_live_progress_updates_and_clears_when_done() {
    hosted_after(
        MODULE,
        "confirming_empty_trash_shows_live_progress_updates_and_clears_when_done",
        || {
            seeded_trash(150);
        },
        |mut host| {
            let trash = home().join("seeded-trash");
            assert_eq!(remaining(&trash), 150);

            trigger_empty_trash(&mut host);
            wait_for_dialog_title(&mut host, "Empty Trash?");

            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Enter,
                    mods: Mods::default(),
                },
            );
            let saw_progress_dialog = Cell::new(false);
            let completed = host.run_until(PATIENCE, |h| {
                if dialog_info(h).is_some_and(|(title, _, _, _)| title == "Emptying Trash") {
                    saw_progress_dialog.set(true);
                }
                remaining(&trash) == 0 && !is_running(h.app())
            });
            assert!(
                completed,
                "Empty Trash should finish cleanly; remaining={}",
                remaining(&trash)
            );
            assert!(
                saw_progress_dialog.get(),
                "blocking \"Emptying Trash\" progress dialog must open on confirm"
            );
            assert_eq!(
                observed_progress(host.app()),
                ["64 items deleted", "128 items deleted", "150 items deleted"],
                "live progress status must update for every deleted batch"
            );

            wait_for_no_dialog(&mut host);
            let shown_tab = tabs::shown_tab(host.app());
            assert!(!is_running(host.app()));
            assert!(!dialog_open(host.app()));
            assert!(!tabs::is_busy(host.app(), shown_tab));
            assert_eq!(close_guard::refusal(host.app(), false), None);
            assert_eq!(close_guard::refusal(host.app(), true), None);
        },
    );
}

#[test]
fn emptying_blocks_reentry_guards_close_and_cancels_via_escape_and_button() {
    hosted_after(
        MODULE,
        "emptying_blocks_reentry_guards_close_and_cancels_via_escape_and_button",
        || {
            seeded_trash(3);
        },
        |mut host| {
            let _hold = EmptyDelayGuard::hold();
            let trash = home().join("seeded-trash");
            let local_file = home().join("keep-local.txt");
            fs::write(&local_file, "local").expect("local file");

            // Open confirmation and confirm: progress dialog stays active under EmptyDelayGuard.
            trigger_empty_trash(&mut host);
            wait_for_dialog_title(&mut host, "Empty Trash?");
            press(&mut host, Key::Enter);

            let (focused, texts) = wait_for_dialog_title(&mut host, "Emptying Trash");
            assert_eq!(focused.as_deref(), Some("Cancel"));
            assert!(
                texts.iter().any(|t| t.contains("This may take a moment")),
                "subtitle missing: {texts:?}"
            );
            assert_eq!(
                progress_status(host.app()).as_deref(),
                Some("0 items deleted")
            );
            assert!(is_running(host.app()));
            assert!(dialog_open(host.app()));
            assert!(transfer::dialog_open(host.app()));

            // Tab and window close guards must report active operations.
            let shown_tab = tabs::shown_tab(host.app());
            assert!(tabs::is_busy(host.app(), shown_tab));
            assert_eq!(
                close_guard::refusal(host.app(), false),
                Some(Refusal::Operations)
            );
            assert_eq!(
                close_guard::refusal(host.app(), true),
                Some(Refusal::Operations)
            );

            // Re-entry, restore, and permanent-delete requests must not stack over Emptying Trash.
            let trash_item = file_entry("item-0.txt", Location::uri("trash:///item-0.txt"));
            let local_entry = file_entry("keep-local.txt", Location::local(&local_file));
            host.runtime().update(move |app: &mut App, tx| {
                assert_eq!(run(app, "empty-trash", On::Focus, tx), Outcome::Ran);
                crate::trash::request_restore(app, vec![trash_item]);
                crate::trash::show(
                    app,
                    vec![local_entry],
                    crate::trash::dialog::Kind::Permanent,
                );
            });
            host.turn();

            let (title, _, _, count) = dialog_info(&host).expect("progress dialog still open");
            assert_eq!(count, 1, "no second dialog may stack over Emptying Trash");
            assert_eq!(title, "Emptying Trash");
            assert_eq!(shown(host.app()), None);
            assert_eq!(crate::trash::restore::shown(host.app()), None);

            // Pressing Escape cancels Empty Trash, clears guards, preserves items, and releases the
            // queued permanent-delete confirmation.
            press(&mut host, Key::Escape);
            assert!(
                host.run_until(PATIENCE, |h| !is_running(h.app())),
                "Escape must clear running state"
            );
            assert!(!dialog_open(host.app()));
            assert!(!tabs::is_busy(host.app(), shown_tab));
            assert_eq!(close_guard::refusal(host.app(), false), None);
            assert_eq!(
                remaining(&trash),
                3,
                "cancelling before deletion must leave all items untouched"
            );

            wait_for_dialog_title(&mut host, "Permanently delete 1 item?");
            press(&mut host, Key::Escape);
            wait_for_no_dialog(&mut host);

            // Start a second Empty Trash pass and cancel by clicking the Cancel button directly.
            trigger_empty_trash(&mut host);
            wait_for_dialog_title(&mut host, "Empty Trash?");
            press(&mut host, Key::Enter);
            wait_for_dialog_title(&mut host, "Emptying Trash");
            assert!(is_running(host.app()));

            click_dialog_button(&mut host, "Cancel");
            wait_for_no_dialog(&mut host);
            assert!(!is_running(host.app()));
            assert!(!tabs::is_busy(host.app(), shown_tab));
            assert_eq!(close_guard::refusal(host.app(), false), None);
            assert_eq!(error_dialog::shown_details(host.app()), None);
            assert_eq!(
                remaining(&trash),
                3,
                "clicking Cancel must stop Empty Trash without deleting items"
            );
        },
    );
}

#[test]
fn partial_empty_trash_failure_shows_completed_with_errors_dialog() {
    hosted_after(
        MODULE,
        "partial_empty_trash_failure_shows_completed_with_errors_dialog",
        || {
            let trash = seeded_trash(2);
            let stuck = trash.join("stuck-folder");
            fs::create_dir_all(&stuck).expect("stuck folder");
            fs::write(stuck.join("nested.txt"), "keep").expect("nested file");
        },
        |mut host| {
            let trash = home().join("seeded-trash");
            trigger_empty_trash(&mut host);
            wait_for_dialog_title(&mut host, "Empty Trash?");
            press(&mut host, Key::Enter);

            let (_, texts) = wait_for_dialog_title(&mut host, "Completed with errors");
            assert!(
                texts
                    .iter()
                    .any(|t| t.contains("Some items could not be processed")),
                "partial failure subtitle missing: {texts:?}"
            );
            assert!(
                texts.iter().any(|t| {
                    t.contains("1 item could not be deleted. The remaining items were processed.")
                        && t.contains("stuck-folder")
                }),
                "partial failure summary missing: {texts:?}"
            );
            assert!(!is_running(host.app()));
            assert!(!tabs::is_busy(host.app(), tabs::shown_tab(host.app())));
            assert_eq!(remaining(&trash), 1, "deletable siblings must be removed");
            assert!(trash.join("stuck-folder/nested.txt").exists());
        },
    );
}

#[test]
fn sibling_window_refuses_application_restart_while_emptying_trash() {
    in_own_process(
        &format!("{MODULE}::sibling_window_refuses_application_restart_while_emptying_trash"),
        &[],
        || {
            seeded_trash(2);
            let _hold = EmptyDelayGuard::hold();

            let ui = UiThread::claim().expect("the UI thread");
            let first = Offscreen::new(ui, startup::load_settings());
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
            second.turn();
            assert_eq!(close_guard::application_refusal(first.app()), None);

            trigger_empty_trash(&mut second);
            wait_for_dialog_title(&mut second, "Empty Trash?");
            press(&mut second, Key::Enter);
            wait_for_dialog_title(&mut second, "Emptying Trash");

            assert_eq!(
                close_guard::application_refusal(first.app()),
                Some(Refusal::Operations),
                "sibling window must see active Empty Trash and refuse restart"
            );

            press(&mut second, Key::Escape);
            wait_for_no_dialog(&mut second);
            assert_eq!(
                close_guard::application_refusal(first.app()),
                None,
                "cancelling Empty Trash must clear sibling restart guard"
            );
        },
    );
}
