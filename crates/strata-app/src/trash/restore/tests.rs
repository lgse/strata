// SPDX-License-Identifier: MIT

use std::{
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

use rune::{Key, KeyEvent, Mods};
use strata_components::contract::Rect;
use strata_core::model::{EntryKind, FileEntry, Location, MetadataValue};

use super::{confirmed, request, set_test_lookup_delay, shown};
use crate::{
    App,
    host::offscreen::Offscreen,
    menus, shell,
    test_support::{PATIENCE, hosted, hosted_with_source, remote::RemoteFileSource, send_key},
};

const MODULE: &str = "trash::restore::tests";

struct LookupDelayGuard;

impl LookupDelayGuard {
    fn hold() -> Self {
        set_test_lookup_delay(Some(Duration::from_secs(30)));
        Self
    }
}

impl Drop for LookupDelayGuard {
    fn drop(&mut self) {
        set_test_lookup_delay(None);
    }
}

fn trashed_entry(
    root: &Path,
    name: &str,
    original: Option<&Path>,
) -> (FileEntry, PathBuf, PathBuf) {
    let trash = root.join(format!(".Trash-{}", rustix::process::getuid().as_raw()));
    fs::create_dir_all(trash.join("files")).expect("trash files");
    fs::create_dir_all(trash.join("info")).expect("trash info");
    let physical = trash.join("files").join(name);
    fs::write(&physical, format!("payload-{name}")).expect("trashed payload");
    let info = trash.join("info").join(format!("{name}.trashinfo"));
    if let Some(original) = original {
        fs::write(
            &info,
            format!("[Trash Info]\nPath={}\n", original.display()),
        )
        .expect("info");
    }
    let entry = FileEntry {
        location: Location::uri(format!("trash:///{name}")),
        thumbnail_path: Some(physical.clone()),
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
    };
    (entry, physical, info)
}

fn key(host: &mut Offscreen, key: Key, mods: Mods) {
    send_key(host, KeyEvent { key, mods });
    while host.turn() {}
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

fn dialog_info(host: &Offscreen) -> Option<(String, Option<String>, Vec<String>)> {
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
    Some((name, focused, texts))
}

fn wait_for_dialog_title(host: &mut Offscreen, expected: &str) -> (Option<String>, Vec<String>) {
    let ok = host.run_until(PATIENCE, |h| {
        dialog_info(h).is_some_and(|(title, _, _)| title == expected)
    });
    let current = dialog_info(host);
    assert!(ok, "expected dialog {expected:?}, got {current:?}");
    let (_, focused, texts) = current.expect("dialog");
    (focused, texts)
}

fn wait_for_no_dialog(host: &mut Offscreen) {
    let closed = host.run_until(PATIENCE, |h| dialog_info(h).is_none());
    assert!(closed, "dialog remained open: {:?}", dialog_info(host));
}

fn click_menu_row(host: &mut Offscreen, name: &str) {
    let tree = host.tree();
    let mut rows = Vec::new();
    nodes(&tree, "menu-item", &mut rows);
    let row = rows
        .iter()
        .find(|row| row["name"] == name)
        .unwrap_or_else(|| panic!("no menu row {name}"));
    let key = row["key"].as_str().expect("keyed row").to_owned();
    let elements = host.runtime().elements();
    let shown = elements
        .iter()
        .find(|element| !element.exiting && element.key.as_deref() == Some(key.as_str()))
        .expect("row drawn");
    let [x, y, w, h] = shown.visible;
    let (x, y) = (x + w / 2.0, y + h / 2.0);
    host.runtime().pointer_move(x, y);
    host.runtime().pointer_down(x, y);
    host.turn();
    host.runtime().pointer_up(x, y);
    while host.turn() {}
}

#[test]
fn cancelling_during_destination_lookup_closes_without_confirming_or_restoring() {
    hosted(
        MODULE,
        "cancelling_during_destination_lookup_closes_without_confirming_or_restoring",
        |mut host| {
            let _hold = LookupDelayGuard::hold();
            let fixture = tempfile::tempdir().expect("fixture");
            let dest = fixture.path().join("report.txt");
            let (entry, physical, info) = trashed_entry(fixture.path(), "report.txt", Some(&dest));

            host.runtime().update(move |app: &mut App, _| {
                request(app, vec![entry]);
                // Pressing confirm while still in the lookup phase must do nothing.
                confirmed(app);
                assert_eq!(shown(app), Some((true, "finding")));
            });
            while host.turn() {}

            let (focused, texts) =
                wait_for_dialog_title(&mut host, "Finding restore destinations…");
            assert_eq!(focused.as_deref(), Some("Cancel"));
            assert!(
                texts.iter().any(|t| t.contains(
                    "Checking the original locations before confirmation. You can cancel this lookup."
                )),
                "lookup modal explains cancellation: {texts:?}"
            );

            key(&mut host, Key::Escape, Mods::default());
            wait_for_no_dialog(&mut host);
            host.run_until(Duration::from_millis(100), |_| false);
            assert!(
                dialog_info(&host).is_none(),
                "cancelled lookup must not reopen confirmation or error"
            );
            assert!(
                physical.exists(),
                "cancelled lookup must leave file in Trash"
            );
            assert!(info.exists(), "cancelled lookup must leave .trashinfo");
            assert!(!dest.exists(), "cancelled lookup must not restore file");
        },
    );
}

#[test]
fn single_item_restore_confirms_destination_supports_cancel_and_restores_on_confirm() {
    hosted(
        MODULE,
        "single_item_restore_confirms_destination_supports_cancel_and_restores_on_confirm",
        |mut host| {
            let fixture = tempfile::tempdir().expect("fixture");
            let dest = fixture.path().join("restored.txt");
            let (entry, physical, info) =
                trashed_entry(fixture.path(), "restored.txt", Some(&dest));

            let first = entry.clone();
            host.runtime()
                .update(move |app: &mut App, _| request(app, vec![first]));
            let (focused, texts) = wait_for_dialog_title(&mut host, "Restore 1 item?");
            assert_eq!(focused.as_deref(), Some("Restore"));
            let dest_str = dest.to_string_lossy().into_owned();
            assert!(
                texts.iter().any(|t| t.contains(&dest_str)),
                "destination path must be shown: {texts:?}"
            );
            assert!(
                texts.iter().any(|t| {
                    t.contains("This item will be moved back to the original location shown above.")
                }),
                "single-item explanation missing: {texts:?}"
            );

            // Arrow keys move focus between Cancel and Restore.
            key(&mut host, Key::Left, Mods::default());
            assert_eq!(
                dialog_info(&host)
                    .and_then(|(_, focused, _)| focused)
                    .as_deref(),
                Some("Cancel")
            );
            key(&mut host, Key::Right, Mods::default());
            assert_eq!(
                dialog_info(&host)
                    .and_then(|(_, focused, _)| focused)
                    .as_deref(),
                Some("Restore")
            );

            // Escape cancels without restoring.
            key(&mut host, Key::Escape, Mods::default());
            wait_for_no_dialog(&mut host);
            host.run_until(Duration::from_millis(100), |_| false);
            assert!(physical.exists(), "Escape must keep trashed file");
            assert!(!dest.exists(), "Escape must not restore file");

            // Confirming restores the file to its validated original location.
            host.runtime()
                .update(move |app: &mut App, _| request(app, vec![entry]));
            wait_for_dialog_title(&mut host, "Restore 1 item?");
            key(&mut host, Key::Enter, Mods::default());
            assert!(
                host.run_until(PATIENCE, |_| dest.exists()),
                "confirming restore must move the item back to its original destination"
            );
            wait_for_no_dialog(&mut host);
            assert!(!physical.exists(), "trashed payload removed after restore");
            assert!(!info.exists(), "trashinfo removed after restore");
        },
    );
}

#[test]
fn multiple_items_restore_lists_destinations_and_skipped_reasons_and_restores_valid_ones() {
    hosted(
        MODULE,
        "multiple_items_restore_lists_destinations_and_skipped_reasons_and_restores_valid_ones",
        |mut host| {
            let fixture = tempfile::tempdir().expect("fixture");
            let dest_a = fixture.path().join("alpha.txt");
            let dest_b = fixture.path().join("beta.txt");
            let missing_dest = fixture.path().join("deleted-parent").join("orphan.txt");
            let (entry_a, phys_a, _) = trashed_entry(fixture.path(), "alpha.txt", Some(&dest_a));
            let (entry_b, phys_b, _) = trashed_entry(fixture.path(), "beta.txt", Some(&dest_b));
            let (entry_bad, phys_bad, _) =
                trashed_entry(fixture.path(), "orphan.txt", Some(&missing_dest));

            host.runtime().update(move |app: &mut App, _| {
                request(app, vec![entry_a, entry_b, entry_bad]);
            });
            let (focused, texts) = wait_for_dialog_title(&mut host, "Restore 2 items?");
            assert_eq!(focused.as_deref(), Some("Restore 2 items"));
            let dest_a_str = dest_a.to_string_lossy().into_owned();
            let dest_b_str = dest_b.to_string_lossy().into_owned();
            assert!(
                texts.iter().any(|t| t.contains(&dest_a_str))
                    && texts.iter().any(|t| t.contains(&dest_b_str)),
                "both valid destinations must appear: {texts:?}"
            );
            assert!(
                texts.iter().any(|t| {
                    t.contains(
                        "These items will be moved back to the original locations shown above.",
                    )
                }),
                "plural explanation must appear: {texts:?}"
            );
            assert!(
                texts.iter().any(|t| {
                    t.contains("orphan.txt") && t.contains("parent folder no longer exists")
                }),
                "skipped reason must appear: {texts:?}"
            );

            key(&mut host, Key::Enter, Mods::default());
            assert!(
                host.run_until(PATIENCE, |_| dest_a.exists() && dest_b.exists()),
                "both valid items must be restored"
            );
            wait_for_no_dialog(&mut host);
            assert!(!phys_a.exists() && !phys_b.exists());
            assert!(phys_bad.exists(), "skipped item stays in Trash");
            assert!(!missing_dest.exists());
        },
    );
}

#[test]
fn all_skipped_items_open_unable_to_restore_error_without_restoring() {
    hosted(
        MODULE,
        "all_skipped_items_open_unable_to_restore_error_without_restoring",
        |mut host| {
            let fixture = tempfile::tempdir().expect("fixture");
            let missing_a = fixture.path().join("gone-a").join("a.txt");
            let missing_b = fixture.path().join("gone-b").join("b.txt");
            let (entry_a, phys_a, _) = trashed_entry(fixture.path(), "a.txt", Some(&missing_a));
            let (entry_b, phys_b, _) = trashed_entry(fixture.path(), "b.txt", Some(&missing_b));

            host.runtime().update(move |app: &mut App, _| {
                request(app, vec![entry_a, entry_b]);
            });
            let (_, texts) = wait_for_dialog_title(&mut host, "Unable to restore");
            assert!(
                texts.iter().any(|t| {
                    t.contains("2 items could not be restored.")
                        && t.contains("a.txt")
                        && t.contains("b.txt")
                }),
                "all-skipped error lists summary and items: {texts:?}"
            );
            assert!(phys_a.exists() && phys_b.exists());
            assert!(!missing_a.exists() && !missing_b.exists());
        },
    );
}

#[test]
fn changing_metadata_after_confirmation_refuses_restore() {
    hosted(
        MODULE,
        "changing_metadata_after_confirmation_refuses_restore",
        |mut host| {
            let fixture = tempfile::tempdir().expect("fixture");
            let confirmed_dest = fixture.path().join("confirmed.txt");
            let changed_dest = fixture.path().join("changed.txt");
            let (entry, physical, info) =
                trashed_entry(fixture.path(), "safe.txt", Some(&confirmed_dest));

            host.runtime()
                .update(move |app: &mut App, _| request(app, vec![entry]));
            wait_for_dialog_title(&mut host, "Restore 1 item?");

            fs::write(
                &info,
                format!("[Trash Info]\nPath={}\n", changed_dest.display()),
            )
            .expect("tamper metadata");
            key(&mut host, Key::Enter, Mods::default());

            let (_, texts) = wait_for_dialog_title(&mut host, "Completed with errors");
            assert!(
                texts
                    .iter()
                    .any(|t| t.contains("no longer matches the confirmed destination")),
                "tampered restore destination must be refused: {texts:?}"
            );
            assert!(physical.exists());
            assert!(info.exists());
            assert!(!confirmed_dest.exists());
            assert!(!changed_dest.exists());
        },
    );
}

#[test]
fn context_menu_restore_on_trash_entry_opens_confirmation_and_restores() {
    let fixture = tempfile::tempdir().expect("fixture");
    let dest = fixture.path().join("from-menu.txt");
    let (entry, physical, _) = trashed_entry(fixture.path(), "from-menu.txt", Some(&dest));
    let source = RemoteFileSource::new();
    source.mark_mounted("trash:///");
    source.set_listing("trash:///", vec![entry.clone()]);
    let file_source = source.clone();

    hosted_with_source(
        MODULE,
        "context_menu_restore_on_trash_entry_opens_confirmation_and_restores",
        move || Rc::new(file_source),
        |mut host| {
            host.app().open(Location::uri("trash:///"));
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app()
                        .browser()
                        .column_entry_counts(0)
                        .is_some_and(|c| c.total == 1)
                }),
                "trash listing loads"
            );
            while host.turn() {}

            let loc = entry.location.clone();
            host.runtime().update(move |app: &mut App, tx| {
                let id = shell::id_of(app, &loc);
                menus::open(
                    app,
                    menus::Request {
                        depth: 0,
                        entry: Some(id),
                        anchor: Rect::new(60.0, 60.0, 0.0, 0.0),
                    },
                    tx,
                );
            });
            while host.turn() {}

            click_menu_row(&mut host, "Restore");
            wait_for_dialog_title(&mut host, "Restore 1 item?");
            key(&mut host, Key::Enter, Mods::default());
            assert!(
                host.run_until(PATIENCE, |_| dest.exists()),
                "clicking Restore in Trash context menu must restore the item"
            );
            assert!(!physical.exists());
        },
    );
}

#[test]
fn restore_modal_prevents_overlapping_dialogs_and_releases_queued_delete_on_close() {
    hosted(
        MODULE,
        "restore_modal_prevents_overlapping_dialogs_and_releases_queued_delete_on_close",
        |mut host| {
            let fixture = tempfile::tempdir().expect("fixture");
            let dest_a = fixture.path().join("alpha.txt");
            let dest_b = fixture.path().join("beta.txt");
            let local_path = fixture.path().join("local.txt");
            fs::write(&local_path, b"keep").expect("local file");
            let (entry_a, phys_a, _) = trashed_entry(fixture.path(), "alpha.txt", Some(&dest_a));
            let (entry_b, phys_b, _) = trashed_entry(fixture.path(), "beta.txt", Some(&dest_b));
            let local_entry = FileEntry {
                location: Location::local(&local_path),
                thumbnail_path: None,
                native_name: "local.txt".into(),
                display_name: "local.txt".to_owned(),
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
            };

            let first = entry_a.clone();
            host.runtime()
                .update(move |app: &mut App, _| request(app, vec![first]));
            wait_for_dialog_title(&mut host, "Restore 1 item?");

            // Concurrent restore, empty-trash, and permanent-delete requests must not stack over
            // the open Restore confirmation; delete queues until Restore closes.
            let second = entry_b.clone();
            let delete_target = local_entry.clone();
            host.runtime().update(move |app: &mut App, tx| {
                request(app, vec![second]);
                let _ = crate::commands::run(app, "empty-trash", crate::commands::On::Focus, tx);
                crate::trash::show(
                    app,
                    vec![delete_target],
                    crate::trash::dialog::Kind::Permanent,
                );
            });
            while host.turn() {}

            let tree = host.tree();
            let mut dialogs = Vec::new();
            nodes(&tree, "dialog", &mut dialogs);
            assert_eq!(dialogs.len(), 1, "only one dialog may be open: {dialogs:?}");
            assert_eq!(
                dialog_info(&host).map(|(title, _, _)| title).as_deref(),
                Some("Restore 1 item?")
            );
            assert_eq!(crate::trash::empty::shown(host.app()), None);

            // Closing Restore opens the queued permanent-delete confirmation.
            key(&mut host, Key::Escape, Mods::default());
            wait_for_dialog_title(&mut host, "Permanently delete 1 item?");
            key(&mut host, Key::Escape, Mods::default());
            wait_for_no_dialog(&mut host);
            assert!(local_path.exists());
            assert!(phys_a.exists() && phys_b.exists());

            // A concurrent request right after confirming (before poll) must not clobber the
            // confirmed restore.
            let confirm_first = entry_a.clone();
            host.runtime()
                .update(move |app: &mut App, _| request(app, vec![confirm_first]));
            wait_for_dialog_title(&mut host, "Restore 1 item?");
            host.runtime().update(move |app: &mut App, _| {
                confirmed(app);
                request(app, vec![entry_b]);
            });
            assert!(
                host.run_until(PATIENCE, |_| dest_a.exists()),
                "confirmed restore must still execute"
            );
            host.run_until(Duration::from_millis(100), |_| false);
            assert!(
                dialog_info(&host).is_none(),
                "clobbering request while confirmed was pending must have been ignored"
            );
            assert!(!phys_a.exists());
            assert!(phys_b.exists() && !dest_b.exists());
        },
    );
}
