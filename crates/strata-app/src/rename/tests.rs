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
            host.runtime().update(|app: &mut App, tx| {
                assert!(
                    super::open(
                        app,
                        super::Target {
                            depth: 0,
                            entry: polluted,
                            naming: Naming::Path,
                            initial: Initial::Stem,
                        },
                        tx,
                    ),
                    "expected inline rename editor to open"
                );
            });
            while host.turn() {}
            assert!(host.app().rename.state.is_open());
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

fn element_rect(host: &mut Offscreen, key: &str) -> [f32; 4] {
    host.runtime()
        .elements()
        .into_iter()
        .find(|element| !element.exiting && element.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("expected element {key:?} to be mounted"))
        .rect
}

fn idle(host: &mut Offscreen) {
    while host.turn() {
        host.runtime().settle_all();
    }
}

#[derive(Clone, Copy)]
enum CalloutSide {
    Above,
    Below,
    AboveFooterOnly,
}

fn check_rename_callout(
    host: &mut Offscreen,
    context: &str,
    expected_error: &str,
    side: CalloutSide,
    window_width: f32,
) -> [f32; 4] {
    use strata_components::preview_drawer::FILES_KEY;
    use strata_components::rename::keys::{FIELD, MESSAGE};

    assert_eq!(host.app().rename.state.error(), Some(expected_error));
    let field = element_rect(host, FIELD);
    let msg = element_rect(host, MESSAGE);
    let footer = element_rect(host, "footer");
    let files = element_rect(host, FILES_KEY);
    match side {
        CalloutSide::Above => assert!(
            msg[1] + msg[3] <= field[1],
            "{context}: expected message above field (field={field:?}, msg={msg:?}, footer={footer:?}, files={files:?})"
        ),
        CalloutSide::Below => assert!(
            msg[1] >= field[1] + field[3],
            "{context}: expected message below field (field={field:?}, msg={msg:?})"
        ),
        CalloutSide::AboveFooterOnly => {}
    }
    assert!(
        msg[1] + msg[3] <= footer[1],
        "{context}: message must not overlap footer (msg={msg:?}, footer={footer:?})"
    );
    assert!(
        msg[0] >= files[0] && msg[0] + msg[2] <= files[0] + files[2],
        "{context}: message must stay inside files pane (files={files:?}, msg={msg:?})"
    );
    assert!(
        msg[0] >= 0.0 && msg[0] + msg[2] <= window_width,
        "{context}: message must stay inside window width (msg={msg:?})"
    );
    msg
}

fn open_rename_with_error(host: &mut Offscreen, index: usize, typed: &str) {
    host.app().browser().select(0, index);
    idle(host);
    press(host, Key::Function(2), Mods::default());
    assert!(
        host.app().rename.state.is_open(),
        "F2 should open inline rename on row {index}"
    );
    replace_field(host, typed);
    idle(host);
}

#[test]
fn rename_message_flips_above_footer_for_bottom_rows_and_stays_below_for_top_rows() {
    const FOLDER_ERROR: &str = "An existing file can’t become a folder";
    const RESERVED_ERROR: &str = "That name is reserved";
    const LAST_FILE: &str = "zzz_very_long_filename_that_exceeds_normal_column_widths_to_test_truncation_and_rename_field_overflow_1234567890.txt";

    hosted(
        MODULE,
        "rename_message_flips_above_footer_for_bottom_rows_and_stays_below_for_top_rows",
        |mut host| {
            let folder = tempfile::tempdir().expect("tempdir");
            for i in 1..=18 {
                std::fs::write(folder.path().join(format!("item_{i:02}.txt")), b"x")
                    .expect("fixture file");
            }
            std::fs::write(folder.path().join(LAST_FILE), b"x").expect("last file");

            host.runtime().set_viewport((520.0, 340.0), 1.0);
            host.app().open(Location::local(folder.path()));
            let listed = host.run_until(PATIENCE, |host| {
                host.app()
                    .browser()
                    .column_snapshot(0)
                    .is_some_and(|snapshot| !snapshot.loading && snapshot.count == 19)
            });
            assert!(listed, "expected 19 fixture entries to list");
            idle(&mut host);

            let mut single_line_h = 0.0f32;
            for mode in ["columns", "list", "icons"] {
                host.runtime().update(|app, tx| {
                    let _ = crate::shell::show_view(app, mode, tx);
                });
                idle(&mut host);

                open_rename_with_error(&mut host, 0, "foo/");
                single_line_h = check_rename_callout(
                    &mut host,
                    &format!("{mode} top row"),
                    FOLDER_ERROR,
                    CalloutSide::Below,
                    520.0,
                )[3];
                press(&mut host, Key::Escape, Mods::default());
                idle(&mut host);

                open_rename_with_error(&mut host, 18, "foo/");
                let bottom_side = if mode == "icons" {
                    CalloutSide::AboveFooterOnly
                } else {
                    CalloutSide::Above
                };
                check_rename_callout(
                    &mut host,
                    &format!("{mode} bottom row"),
                    FOLDER_ERROR,
                    bottom_side,
                    520.0,
                );
                press(&mut host, Key::Escape, Mods::default());
                idle(&mut host);
            }

            // Narrow window in Icons view: wrapping increases callout height past the remaining
            // space above the footer, flipping it above the field inside the files pane.
            host.runtime().set_viewport((260.0, 340.0), 1.0);
            idle(&mut host);
            open_rename_with_error(&mut host, 18, "foo/");
            let wrapped = check_rename_callout(
                &mut host,
                "icons narrow bottom row",
                FOLDER_ERROR,
                CalloutSide::Above,
                260.0,
            );
            assert!(
                wrapped[3] > single_line_h,
                "narrow pane should wrap validation message: single={single_line_h} msg={wrapped:?}"
            );
            press(&mut host, Key::Escape, Mods::default());
            idle(&mut host);

            // Inline new-item naming on the bottom row in Columns view shares the same placement.
            host.runtime().set_viewport((520.0, 340.0), 1.0);
            host.runtime().update(|app, tx| {
                let _ = crate::shell::show_view(app, "columns", tx);
            });
            idle(&mut host);
            let last_entry = host.app().browser().entry_at(0, 18).expect("bottom entry");
            open_new_item_editor(&mut host, last_entry, Naming::NewItem);
            replace_field(&mut host, "..");
            idle(&mut host);
            check_rename_callout(
                &mut host,
                "new-item bottom row",
                RESERVED_ERROR,
                CalloutSide::Above,
                520.0,
            );
            press(&mut host, Key::Escape, Mods::default());
            idle(&mut host);
        },
    );
}

fn type_into_field(host: &mut Offscreen, text: &str) {
    for character in text.chars() {
        host.runtime().key(KeyEvent {
            key: Key::Text(character.to_string()),
            mods: Mods::default(),
        });
    }
    while host.turn() {}
}

fn filter_with(host: &mut Offscreen, mode: &str, query: &str, target: &Location) {
    let ctrl = Mods {
        ctrl: true,
        cmd: true,
        ..Mods::default()
    };
    send_key(
        host,
        KeyEvent {
            key: Key::Text("f".to_owned()),
            mods: ctrl,
        },
    );
    for ch in query.chars() {
        send_key(
            host,
            KeyEvent {
                key: Key::Text(ch.to_string()),
                mods: Mods::default(),
            },
        );
    }
    let id = crate::shell::id_of(host.app(), target);
    let shown = host.run_until(PATIENCE, |h| {
        let filtered = if mode == "columns" {
            h.app().columns.shows_hits(0)
        } else {
            h.app().filter.pane.shows()
        };
        filtered && crate::filter::targets::at(h.app(), 0, id).is_some()
    });
    assert!(shown, "{mode}: expected filtered listing to show {query:?}");
    while host.turn() {}
}

fn assert_new_item_selects_all_and_f2_selects_stem(
    host: &mut Offscreen,
    context: &str,
    untitled: &FileEntry,
    notes_index: Option<usize>,
) {
    open_new_item_editor(host, untitled.clone(), Naming::NewItem);
    assert_eq!(
        host.app().rename.state.edit.text,
        "untitled.txt",
        "{context}: new-item editor text"
    );
    assert_eq!(
        host.app().rename.state.edit.selected(),
        "untitled.txt",
        "{context}: new-item rename should select the full default name"
    );
    type_into_field(host, "readme");
    assert_eq!(
        host.app().rename.state.edit.text,
        "readme",
        "{context}: typing over new-item selection should replace the entire default name"
    );
    press(host, Key::Escape, Mods::default());
    idle(host);

    if let Some(index) = notes_index {
        host.app().browser().select(0, index);
        idle(host);
    } else {
        press(host, Key::Down, Mods::default());
        idle(host);
    }
    press(host, Key::Function(2), Mods::default());
    assert!(
        host.app().rename.state.is_open(),
        "{context}: F2 should open inline rename on notes.txt"
    );
    assert_eq!(
        host.app().rename.state.edit.text,
        "notes.txt",
        "{context}: F2 editor text"
    );
    assert_eq!(
        host.app().rename.state.edit.selected(),
        "notes",
        "{context}: F2 rename should select only the stem"
    );
    type_into_field(host, "draft");
    assert_eq!(
        host.app().rename.state.edit.text,
        "draft.txt",
        "{context}: typing over F2 selection should preserve the extension"
    );
    press(host, Key::Escape, Mods::default());
    idle(host);
}

#[test]
fn new_item_inline_rename_selects_full_name_while_f2_selects_stem_across_views() {
    hosted(
        MODULE,
        "new_item_inline_rename_selects_full_name_while_f2_selects_stem_across_views",
        |mut host| {
            let folder = tempfile::tempdir().expect("tempdir");
            std::fs::write(folder.path().join("notes.txt"), b"x").expect("notes.txt");
            std::fs::write(folder.path().join("untitled.txt"), b"x").expect("untitled.txt");

            host.app().open(Location::local(folder.path()));
            let listed = host.run_until(PATIENCE, |host| {
                host.app()
                    .browser()
                    .column_snapshot(0)
                    .is_some_and(|snapshot| !snapshot.loading && snapshot.count == 2)
            });
            assert!(listed, "expected fixture folder to list");
            idle(&mut host);

            let (notes_index, notes_entry) = host
                .app()
                .browser()
                .with_column_entries(0, |entries| {
                    entries
                        .iter()
                        .enumerate()
                        .find(|(_, entry)| entry.display_name == "notes.txt")
                        .map(|(index, entry)| (index, entry.clone()))
                })
                .flatten()
                .expect("notes.txt in listing");
            let untitled_entry = host
                .app()
                .browser()
                .with_column_entries(0, |entries| {
                    entries
                        .iter()
                        .find(|entry| entry.display_name == "untitled.txt")
                        .cloned()
                })
                .flatten()
                .expect("untitled.txt in listing");

            for mode in ["columns", "list", "icons"] {
                host.runtime().update(|app, tx| {
                    let _ = crate::shell::show_view(app, mode, tx);
                });
                idle(&mut host);

                assert_new_item_selects_all_and_f2_selects_stem(
                    &mut host,
                    &format!("{mode} normal"),
                    &untitled_entry,
                    Some(notes_index),
                );

                // Filtered listing: exercises `app.filter.pane` in List/Icons and filtered hits
                // in Columns for both `Initial::All` (`begin_new_item`) and `Initial::Stem` (`F2`).
                filter_with(&mut host, mode, "txt", &notes_entry.location);
                assert_new_item_selects_all_and_f2_selects_stem(
                    &mut host,
                    &format!("{mode} filtered"),
                    &untitled_entry,
                    None,
                );
                press(&mut host, Key::Escape, Mods::default());
                idle(&mut host);
            }
        },
    );
}

fn focused_rename_field(host: &Offscreen) -> rune::ElementInfo {
    host.elements()
        .into_iter()
        .find(|el| el.key.as_deref() == Some(strata_components::rename::keys::FIELD) && el.focused)
        .expect("focused inline rename field")
}

fn assert_rename_field_alignment(host: &mut Offscreen, context: &str, centered: bool) {
    press(host, Key::Function(2), Mods::default());
    assert!(
        host.app().rename.state.is_open(),
        "{context}: F2 should open inline rename"
    );
    let len = host.app().rename.state.edit.text.len();

    press(host, Key::Home, Mods::default());
    let at_home = focused_rename_field(host);
    assert_eq!(at_home.edit_range, Some([0, 0]), "{context}: caret at Home");
    let home_x = at_home.caret.expect("caret at Home")[0];

    press(host, Key::End, Mods::default());
    let at_end = focused_rename_field(host);
    assert_eq!(
        at_end.edit_range,
        Some([len, len]),
        "{context}: caret at End"
    );
    let end_x = at_end.caret.expect("caret at End")[0];

    let content_left = at_end.rect[0] + at_end.inset[0];
    let content_right = at_end.rect[0] + at_end.rect[2] - at_end.inset[2];
    let left_gap = home_x - content_left;
    let right_gap = content_right - end_x;
    assert!(
        end_x > home_x && left_gap + right_gap > 8.0,
        "{context}: rename field should leave room to observe alignment (home_x={home_x}, end_x={end_x}, left={content_left}, right={content_right})"
    );
    if centered {
        assert!(
            left_gap > 2.0 && (left_gap - right_gap).abs() <= 2.0,
            "{context}: expected centered rename text (left_gap={left_gap}, right_gap={right_gap})"
        );
    } else {
        assert!(
            left_gap <= 2.0 && right_gap > left_gap + 4.0,
            "{context}: expected start-aligned rename text (left_gap={left_gap}, right_gap={right_gap})"
        );
    }

    // Clicking the horizontal center of the field hits inside the centered filename in Icons
    // view and past the short start-aligned filename in List and Columns views.
    let mid_x = (content_left + content_right) * 0.5;
    let mid_y = at_end.rect[1] + at_end.rect[3] * 0.5;
    host.runtime().pointer_move(mid_x, mid_y);
    host.runtime().pointer_down(mid_x, mid_y);
    host.runtime().pointer_up(mid_x, mid_y);
    while host.turn() {}
    let [_, focus] = focused_rename_field(host)
        .edit_range
        .expect("edit range after midpoint click");
    if centered {
        assert!(
            focus > 0 && focus < len,
            "{context}: midpoint click in centered field should hit inside text (focus={focus}, len={len})"
        );
    } else {
        assert_eq!(
            focus, len,
            "{context}: midpoint click in wide start-aligned field should land past short filename"
        );
    }

    press(host, Key::Escape, Mods::default());
    idle(host);
}

#[test]
fn inline_rename_centers_text_in_icons_and_starts_left_in_list_and_columns() {
    hosted(
        MODULE,
        "inline_rename_centers_text_in_icons_and_starts_left_in_list_and_columns",
        |mut host| {
            let folder = tempfile::tempdir().expect("tempdir");
            std::fs::write(folder.path().join("ab.txt"), b"x").expect("ab.txt");

            host.app().open(Location::local(folder.path()));
            let listed = host.run_until(PATIENCE, |host| {
                host.app()
                    .browser()
                    .column_snapshot(0)
                    .is_some_and(|snapshot| !snapshot.loading && snapshot.count == 1)
            });
            assert!(listed, "expected fixture folder to list");
            idle(&mut host);

            let location = Location::local(folder.path().join("ab.txt"));
            for (mode, centered) in [("icons", true), ("list", false), ("columns", false)] {
                host.runtime().update(|app, tx| {
                    let _ = crate::shell::show_view(app, mode, tx);
                });
                idle(&mut host);

                host.app().browser().select(0, 0);
                idle(&mut host);
                assert_rename_field_alignment(&mut host, &format!("{mode} normal"), centered);

                filter_with(&mut host, mode, "ab", &location);
                press(&mut host, Key::Down, Mods::default());
                idle(&mut host);
                assert_rename_field_alignment(&mut host, &format!("{mode} filtered"), centered);

                press(&mut host, Key::Escape, Mods::default());
                idle(&mut host);
            }
        },
    );
}

fn assert_caret_within_field(field: &rune::ElementInfo, context: &str) -> (f32, f32, f32) {
    let caret = field.caret.expect("visible caret in focused rename field");
    let content_left = field.rect[0] + field.inset[0];
    let content_right = field.rect[0] + field.rect[2] - field.inset[2];
    assert!(
        caret[0] >= content_left - 0.5 && caret[0] + caret[2] <= content_right + 1.0,
        "{context}: caret {caret:?} clipped outside field content [{content_left}, {content_right}]"
    );
    (caret[0], content_left, content_right)
}

fn assert_overflowing_rename_keeps_carets_visible(host: &mut Offscreen, context: &str) {
    press(host, Key::Function(2), Mods::default());
    assert!(
        host.app().rename.state.is_open(),
        "{context}: F2 should open inline rename"
    );
    let len = host.app().rename.state.edit.text.len();

    press(host, Key::Home, Mods::default());
    let at_home = focused_rename_field(host);
    assert_eq!(at_home.edit_range, Some([0, 0]), "{context}: caret at Home");
    let (home_x, content_left, _) = assert_caret_within_field(&at_home, &format!("{context} Home"));
    assert!(
        (home_x - content_left).abs() <= 2.0,
        "{context}: overflowing rename should start-align at Home (home_x={home_x}, left={content_left})"
    );

    press(host, Key::End, Mods::default());
    let at_end = focused_rename_field(host);
    assert_eq!(
        at_end.edit_range,
        Some([len, len]),
        "{context}: caret at End"
    );
    let (end_x, _, content_right) = assert_caret_within_field(&at_end, &format!("{context} End"));
    assert!(
        content_right - end_x <= 6.0,
        "{context}: overflowing rename End caret should sit near right edge (end_x={end_x}, right={content_right})"
    );

    press(host, Key::Escape, Mods::default());
    idle(host);
}

#[test]
fn icons_inline_rename_falls_back_to_start_align_when_filename_overflows_tile() {
    const LONG_NAME: &str = "synthetic-quarterly-report-with-a-very-long-name-2026.txt";
    hosted(
        MODULE,
        "icons_inline_rename_falls_back_to_start_align_when_filename_overflows_tile",
        |mut host| {
            let folder = tempfile::tempdir().expect("tempdir");
            std::fs::write(folder.path().join("ab.txt"), b"x").expect("ab.txt");
            std::fs::write(folder.path().join(LONG_NAME), b"x").expect("long file");

            host.app().open(Location::local(folder.path()));
            let listed = host.run_until(PATIENCE, |host| {
                host.app()
                    .browser()
                    .column_snapshot(0)
                    .is_some_and(|snapshot| !snapshot.loading && snapshot.count == 2)
            });
            assert!(listed, "expected fixture folder to list");
            idle(&mut host);

            host.runtime().update(|app, tx| {
                let _ = crate::shell::show_view(app, "icons", tx);
            });
            idle(&mut host);

            // Long filename in normal Icons view keeps Home and End carets visible inside the box.
            host.app().browser().select(0, 1);
            idle(&mut host);
            assert_overflowing_rename_keeps_carets_visible(&mut host, "icons normal long");

            // Long filename in filtered Icons results keeps Home and End carets visible too.
            let long_location = Location::local(folder.path().join(LONG_NAME));
            filter_with(&mut host, "icons", "quarterly", &long_location);
            press(&mut host, Key::Down, Mods::default());
            idle(&mut host);
            assert_overflowing_rename_keeps_carets_visible(&mut host, "icons filtered long");
            press(&mut host, Key::Escape, Mods::default());
            idle(&mut host);

            // Typing past the tile width from a short centered name transitions cleanly to
            // start-aligned scrolling without clipping the caret at any character step.
            host.app().browser().select(0, 0);
            idle(&mut host);
            press(&mut host, Key::Function(2), Mods::default());
            press(&mut host, Key::End, Mods::default());
            for step in 0..30 {
                type_into_field(&mut host, "m");
                let field = focused_rename_field(&host);
                assert_caret_within_field(&field, &format!("icons typing step {step}"));
            }
            press(&mut host, Key::Home, Mods::default());
            let (home_x, content_left, _) = assert_caret_within_field(
                &focused_rename_field(&host),
                "icons typed overflow Home",
            );
            assert!(
                (home_x - content_left).abs() <= 2.0,
                "typed overflow should align at start edge (home_x={home_x}, left={content_left})"
            );

            // Shortening back below the tile width returns to centered alignment.
            replace_field(&mut host, "ab.txt");
            press(&mut host, Key::Home, Mods::default());
            let (short_home_x, short_left, short_right) =
                assert_caret_within_field(&focused_rename_field(&host), "icons shortened Home");
            press(&mut host, Key::End, Mods::default());
            let (short_end_x, _, _) =
                assert_caret_within_field(&focused_rename_field(&host), "icons shortened End");
            let left_gap = short_home_x - short_left;
            let right_gap = short_right - short_end_x;
            assert!(
                left_gap > 2.0 && (left_gap - right_gap).abs() <= 2.0,
                "shortened filename should re-center (left_gap={left_gap}, right_gap={right_gap})"
            );

            press(&mut host, Key::Escape, Mods::default());
            idle(&mut host);
        },
    );
}

mod freshness;
mod optimistic;
mod reveal;
