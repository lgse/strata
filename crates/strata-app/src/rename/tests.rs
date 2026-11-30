// SPDX-License-Identifier: MIT

use std::{cell::RefCell, rc::Rc};

use rune::{Key, KeyEvent, Mods};
use serde_json::Value;
use strata_components::{
    contract::{EntryKind, LinkTarget},
    rename::{Initial, initial_selection},
};
use strata_core::model::{FileEntry, Location};
use strata_fs::services::{
    CompressRequest, CreateDirectoryRequest, CreateFileRequest, DeleteRequest, ExtractRequest,
    LoadHandle, Naming, OperationEvent, OperationProvider, PasteRequest, PlaceEntryRequest,
    RecoverRequest, RenameRequest, RestoreRequest, TypedPath, UndoCopyRequest, UndoMergeRequest,
    UndoMoveRequest, UndoRenameRequest, rename_stem_end,
};

use crate::{
    App,
    host::offscreen::Offscreen,
    test_support::{
        PATIENCE, hosted, hosted_with_source,
        remote::{RemoteFileSource, remote_directory_entry, remote_file_entry},
        send_key,
    },
};

const MODULE: &str = "rename::tests";
const SLASH_ERROR: &str = "Names cannot contain /";

type Emit = Rc<dyn Fn(OperationEvent)>;

#[derive(Default)]
struct RecordingOperations {
    placed: RefCell<Vec<(Location, TypedPath)>>,
    renamed: RefCell<Vec<(Location, String)>>,
}

impl RecordingOperations {
    fn placed(&self) -> Vec<(Location, TypedPath)> {
        self.placed.borrow().clone()
    }

    fn renamed(&self) -> Vec<(Location, String)> {
        self.renamed.borrow().clone()
    }

    fn clear(&self) {
        self.placed.borrow_mut().clear();
        self.renamed.borrow_mut().clear();
    }
}

macro_rules! unexpected_operation {
    ($($method:ident: $request:ty),* $(,)?) => {
        $(fn $method(&self, _: $request, _: Emit) -> LoadHandle {
            unreachable!(concat!("unexpected operation ", stringify!($method)))
        })*
    };
}

impl OperationProvider for RecordingOperations {
    fn rename(&self, request: RenameRequest, emit: Emit) -> LoadHandle {
        self.renamed
            .borrow_mut()
            .push((request.entry.location.clone(), request.new_name));
        emit(OperationEvent::Renamed {
            request_id: request.id,
        });
        LoadHandle::new(|| {})
    }

    fn place_entry(&self, request: PlaceEntryRequest, emit: Emit) -> LoadHandle {
        self.placed
            .borrow_mut()
            .push((request.entry.location.clone(), request.path));
        emit(OperationEvent::Failed {
            request_id: request.id,
            message: "place_entry is not supported on remote locations".to_owned(),
            password_failure: None,
        });
        LoadHandle::new(|| {})
    }

    unexpected_operation!(
        create_directory: CreateDirectoryRequest,
        create_file: CreateFileRequest,
        delete: DeleteRequest,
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

fn press(host: &mut Offscreen, key: Key, mods: Mods) {
    send_key(host, KeyEvent { key, mods });
    while host.turn() {}
}

fn replace_field(host: &mut Offscreen, text: &str) {
    let ctrl = Mods {
        ctrl: true,
        cmd: true,
        ..Mods::default()
    };
    press(host, Key::Command('a'), ctrl);
    for character in text.chars() {
        host.runtime().key(KeyEvent {
            key: Key::Text(character.to_string()),
            mods: Mods::default(),
        });
    }
    while host.turn() {}
}

fn focused_field_description(node: &Value) -> Option<String> {
    if node["role"] == "text-input"
        && node["states"]
            .as_array()
            .is_some_and(|states| states.iter().any(|state| state == "focused"))
    {
        return node["description"].as_str().map(str::to_owned);
    }
    for child in node["children"].as_array().map_or(&[][..], Vec::as_slice) {
        if let Some(description) = focused_field_description(child) {
            return Some(description);
        }
    }
    None
}

fn open_new_item_editor(host: &mut Offscreen, entry: FileEntry, naming: Naming) {
    host.runtime().update(|app: &mut App, tx| {
        assert!(
            super::begin_new_item(app, 0, entry, naming, tx),
            "expected inline rename editor to open"
        );
    });
    while host.turn() {}
    assert!(
        host.app().rename.state.is_open(),
        "inline rename editor did not open"
    );
}

fn assert_remote_slash_refused(
    host: &mut Offscreen,
    ops: &RecordingOperations,
    entry: &FileEntry,
    (naming, typed): (Naming, &str),
) {
    open_new_item_editor(host, entry.clone(), naming);
    replace_field(host, typed);
    assert_eq!(
        host.app().rename.state.error(),
        Some(SLASH_ERROR),
        "expected inline slash error for {typed:?} on {:?} ({naming:?})",
        entry.location
    );
    assert_eq!(
        focused_field_description(&host.tree()).as_deref(),
        Some(SLASH_ERROR),
        "expected accessible inline error for {typed:?} on {:?}",
        entry.location
    );

    press(host, Key::Enter, Mods::default());
    assert!(
        !host.app().rename.state.is_open(),
        "Enter should close the editor after refusing {typed:?}"
    );
    assert!(
        ops.placed().is_empty(),
        "remote entry {:?} must not dispatch place_entry for {typed:?}",
        entry.location
    );
    assert!(
        ops.renamed().is_empty(),
        "refused name {typed:?} on {:?} must not dispatch rename",
        entry.location
    );
    assert!(
        crate::error_dialog::shown_details(host.app()).is_none(),
        "refused name {typed:?} on {:?} must not open an error dialog",
        entry.location
    );
}

fn assert_remote_entry_refuses_slashes(
    host: &mut Offscreen,
    ops: &RecordingOperations,
    entry: &FileEntry,
) {
    for case in [
        (Naming::NewItem, "a/b"),
        (Naming::NewItem, "docs/"),
        (Naming::Path, "a/b"),
        (Naming::Path, "docs/"),
    ] {
        assert_remote_slash_refused(host, ops, entry, case);
    }
}

#[test]
fn the_editors_first_selection_is_stratas_stem_rule() {
    for name in [
        "todo.txt",
        "readme.md",
        "archive",
        "synthetic-quarterly-report-with-a-very-long-descriptive-basename-2026.txt",
        "archive.tar.gz",
        ".bashrc",
        ".config.toml",
        "..hidden.txt",
        "README",
        "trailing.",
        "a.b.c",
        "résumé.pdf",
        "日本語.txt",
        "māo",
    ] {
        let (start, end) = initial_selection(name, EntryKind::File, Initial::Stem);
        let characters = name[..end].chars().count();
        let stem = usize::try_from(rename_stem_end(name)).expect("an offset");
        assert_eq!((start, characters), (0, stem), "{name}");

        for folder in [EntryKind::Folder, EntryKind::Symlink(LinkTarget::Folder)] {
            let whole = initial_selection(name, folder, Initial::Stem);
            assert_eq!(whole, (0, name.len()), "{name} as {folder:?}");
        }
    }
}

#[test]
fn remote_new_item_clamps_naming_to_single_and_refuses_slashes() {
    let source = RemoteFileSource::new();
    let cases = [
        (
            "sftp://server/share",
            "sftp://server/share/new file",
            "sftp://server/share/new folder",
        ),
        (
            "smb://server/share",
            "smb://server/share/new file",
            "smb://server/share/new folder",
        ),
        (
            "admin:///etc",
            "admin:///etc/new file",
            "admin:///etc/new folder",
        ),
    ];
    for (folder, file_uri, dir_uri) in cases {
        source.mark_mounted(folder);
        source.set_listing(
            folder,
            vec![
                remote_file_entry(Location::uri(file_uri), "new file"),
                remote_directory_entry(dir_uri, "new folder"),
            ],
        );
    }

    let runner_source = source.clone();
    hosted_with_source(
        MODULE,
        "remote_new_item_clamps_naming_to_single_and_refuses_slashes",
        move || Rc::new(runner_source),
        move |mut host| {
            let ops = Rc::new(RecordingOperations::default());
            host.app().browser().set_operation_provider(ops.clone());

            for (folder, file_uri, dir_uri) in cases {
                let folder_location = Location::uri(folder);
                host.app().open(folder_location.clone());
                let listed = host.run_until(PATIENCE, |host| {
                    host.app().browser().location_at(0).as_ref() == Some(&folder_location)
                        && host
                            .app()
                            .browser()
                            .column_snapshot(0)
                            .is_some_and(|snapshot| !snapshot.loading && snapshot.count == 2)
                });
                assert!(listed, "expected remote folder {folder} to list");
                while host.turn() {}

                let file_entry = remote_file_entry(Location::uri(file_uri), "new file");
                let dir_entry = remote_directory_entry(dir_uri, "new folder");

                for entry in [&file_entry, &dir_entry] {
                    assert_remote_entry_refuses_slashes(&mut host, &ops, entry);
                }

                // A valid single basename still submits through plain rename, not place_entry.
                open_new_item_editor(&mut host, file_entry.clone(), Naming::NewItem);
                replace_field(&mut host, "plans");
                assert_eq!(host.app().rename.state.error(), None);
                press(&mut host, Key::Enter, Mods::default());
                assert!(ops.placed().is_empty());
                assert_eq!(
                    ops.renamed(),
                    vec![(file_entry.location.clone(), "plans".to_owned())]
                );
                ops.clear();
            }
        },
    );
}

#[test]
fn local_new_item_still_allows_typed_paths() {
    hosted(
        MODULE,
        "local_new_item_still_allows_typed_paths",
        |mut host| {
            let folder = tempfile::tempdir().expect("tempdir");
            let first = folder.path().join("new file");
            let second = folder.path().join("second file");
            std::fs::write(&first, b"").expect("first file");
            std::fs::write(&second, b"").expect("second file");

            host.app().open(Location::local(folder.path()));
            let listed = host.run_until(PATIENCE, |host| {
                host.app()
                    .browser()
                    .column_snapshot(0)
                    .is_some_and(|snapshot| !snapshot.loading && snapshot.count == 2)
            });
            assert!(listed, "expected local folder to list");
            while host.turn() {}

            let entry_named = |host: &Offscreen, name: &str| {
                host.app()
                    .browser()
                    .with_column_entries(0, |entries| {
                        entries
                            .iter()
                            .find(|entry| entry.display_name == name)
                            .cloned()
                    })
                    .flatten()
                    .expect("listed entry")
            };

            let first_entry = entry_named(&host, "new file");
            open_new_item_editor(&mut host, first_entry, Naming::NewItem);
            replace_field(&mut host, "a/b");
            assert_eq!(host.app().rename.state.error(), None);
            press(&mut host, Key::Enter, Mods::default());
            let nested = folder.path().join("a/b");
            assert!(
                host.run_until(PATIENCE, |_| nested.is_file() && !first.exists()),
                "expected local new item to place nested path a/b"
            );
            while host.turn() {}

            let second_entry = entry_named(&host, "second file");
            open_new_item_editor(&mut host, second_entry, Naming::NewItem);
            replace_field(&mut host, "docs/");
            assert_eq!(host.app().rename.state.error(), None);
            press(&mut host, Key::Enter, Mods::default());
            let docs = folder.path().join("docs");
            assert!(
                host.run_until(PATIENCE, |_| docs.is_dir() && !second.exists()),
                "expected local new item to turn trailing slash docs/ into a directory"
            );
        },
    );
}

#[test]
fn duplicate_and_rename_non_utf8_local_file_without_invalid_encoding_suffix() {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};

    hosted(
        MODULE,
        "duplicate_and_rename_non_utf8_local_file_without_invalid_encoding_suffix",
        |mut host| {
            let folder = tempfile::tempdir().expect("tempdir");
            let original = folder.path().join(OsStr::from_bytes(b"bad\xffname.txt"));
            std::fs::write(&original, b"x").expect("original non-UTF-8 file");

            host.app().open(Location::local(folder.path()));
            let listed = host.run_until(PATIENCE, |host| {
                host.app()
                    .browser()
                    .column_snapshot(0)
                    .is_some_and(|snapshot| !snapshot.loading && snapshot.count == 1)
            });
            assert!(listed, "expected local folder to list");
            while host.turn() {}

            host.app().browser().select(0, 0);
            while host.turn() {}

            press(
                &mut host,
                Key::Command('d'),
                Mods {
                    ctrl: true,
                    cmd: true,
                    ..Mods::default()
                },
            );
            let duplicated = folder
                .path()
                .join(OsStr::from_bytes(b"bad\xffname (1).txt"));
            assert!(
                host.run_until(PATIENCE, |host| {
                    duplicated.is_file()
                        && host
                            .app()
                            .browser()
                            .column_entry_counts(0)
                            .is_some_and(|counts| counts.total == 2)
                }),
                "expected Ctrl+D to create and list the duplicated non-UTF-8 file"
            );
            while host.turn() {}

            let duplicate_entry = host
                .app()
                .browser()
                .with_column_entries(0, |entries| {
                    entries
                        .iter()
                        .enumerate()
                        .find(|(_, entry)| entry.location == Location::local(&duplicated))
                        .map(|(index, entry)| (index, entry.clone()))
                })
                .flatten()
                .expect("duplicated entry in listing");
            assert_eq!(duplicate_entry.1.display_name, "bad\u{fffd}name (1).txt");

            host.app().browser().select(0, duplicate_entry.0);
            while host.turn() {}
            press(&mut host, Key::Function(2), Mods::default());
            assert!(
                host.app().rename.state.is_open(),
                "F2 should open inline rename on duplicated non-UTF-8 entry"
            );
            assert_eq!(host.app().rename.state.edit.text, "bad\u{fffd}name (1).txt");
            assert_eq!(
                host.app().rename.state.edit.selected(),
                "bad\u{fffd}name (1)"
            );

            for character in "clean".chars() {
                host.runtime().key(KeyEvent {
                    key: Key::Text(character.to_string()),
                    mods: Mods::default(),
                });
            }
            while host.turn() {}
            press(&mut host, Key::Enter, Mods::default());

            let renamed = folder.path().join("clean.txt");
            assert!(
                host.run_until(PATIENCE, |_| renamed.is_file() && !duplicated.exists()),
                "typing a clean stem should rename to clean.txt without corrupting the extension"
            );
        },
    );
}

#[test]
fn inline_rename_ignores_synthetic_display_name_for_local_entries() {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};

    hosted(
        MODULE,
        "inline_rename_ignores_synthetic_display_name_for_local_entries",
        |mut host| {
            let folder = tempfile::tempdir().expect("tempdir");
            let file = folder.path().join(OsStr::from_bytes(b"bad\xffname.txt"));
            std::fs::write(&file, b"x").expect("local non-UTF-8 file");

            host.app().open(Location::local(folder.path()));
            let listed = host.run_until(PATIENCE, |host| {
                host.app()
                    .browser()
                    .column_snapshot(0)
                    .is_some_and(|snapshot| !snapshot.loading && snapshot.count == 1)
            });
            assert!(listed, "expected local folder to list");
            while host.turn() {}

            let mut polluted = host
                .app()
                .browser()
                .entry_at(0, 0)
                .expect("listed local entry");
            polluted.display_name = "bad\u{fffd}name.txt (invalid encoding)".to_owned();
            open_new_item_editor(&mut host, polluted, Naming::Path);
            assert_eq!(host.app().rename.state.edit.text, "bad\u{fffd}name.txt");
            assert_eq!(host.app().rename.state.edit.selected(), "bad\u{fffd}name");
        },
    );
}

#[test]
fn inline_rename_preserves_virtual_display_name_for_remote_entries() {
    let source = RemoteFileSource::new();
    let folder = "sftp://server/share";
    source.mark_mounted(folder);
    let mut virtual_entry = remote_file_entry(
        Location::uri("sftp://server/share/doc-id-42"),
        "Quarterly Report.txt",
    );
    virtual_entry.native_name = std::ffi::OsString::from("doc-id-42");
    source.set_listing(folder, vec![virtual_entry]);

    let runner_source = source.clone();
    hosted_with_source(
        MODULE,
        "inline_rename_preserves_virtual_display_name_for_remote_entries",
        move || Rc::new(runner_source),
        move |mut host| {
            let folder_location = Location::uri(folder);
            host.app().open(folder_location.clone());
            let listed = host.run_until(PATIENCE, |host| {
                host.app().browser().location_at(0).as_ref() == Some(&folder_location)
                    && host
                        .app()
                        .browser()
                        .column_snapshot(0)
                        .is_some_and(|snapshot| !snapshot.loading && snapshot.count == 1)
            });
            assert!(listed, "expected remote folder to list");
            while host.turn() {}

            host.app().browser().select(0, 0);
            while host.turn() {}
            press(&mut host, Key::Function(2), Mods::default());
            assert!(host.app().rename.state.is_open());
            assert_eq!(host.app().rename.state.edit.text, "Quarterly Report.txt");
            assert_eq!(host.app().rename.state.edit.selected(), "Quarterly Report");
        },
    );
}

mod freshness;
mod optimistic;
mod reveal;
