// SPDX-License-Identifier: MIT

use std::{cell::RefCell, ffi::OsStr, os::unix::ffi::OsStrExt, path::Path, rc::Rc};

use rune::{Key, KeyEvent, Mods};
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

macro_rules! unexpected_op {
    ($($m:ident: $r:ty),* $(,)?) => {
        $(fn $m(&self, _: $r, _: Rc<dyn Fn(OperationEvent)>) -> LoadHandle {
            unreachable!(concat!("unexpected ", stringify!($m)))
        })*
    };
}

#[derive(Default)]
struct RecordingOps {
    placed: RefCell<Vec<(Location, TypedPath)>>,
    renamed: RefCell<Vec<(Location, String)>>,
}

impl OperationProvider for RecordingOps {
    fn rename(&self, req: RenameRequest, emit: Rc<dyn Fn(OperationEvent)>) -> LoadHandle {
        self.renamed
            .borrow_mut()
            .push((req.entry.location.clone(), req.new_name));
        emit(OperationEvent::Renamed { request_id: req.id });
        LoadHandle::new(|| {})
    }
    fn place_entry(&self, req: PlaceEntryRequest, emit: Rc<dyn Fn(OperationEvent)>) -> LoadHandle {
        self.placed
            .borrow_mut()
            .push((req.entry.location.clone(), req.path));
        emit(OperationEvent::Failed {
            request_id: req.id,
            message: "unsupported".into(),
            password_failure: None,
        });
        LoadHandle::new(|| {})
    }
    unexpected_op!(
        create_directory: CreateDirectoryRequest, create_file: CreateFileRequest, delete: DeleteRequest,
        paste: PasteRequest, undo_move: UndoMoveRequest, undo_rename: UndoRenameRequest,
        undo_copy: UndoCopyRequest, undo_merge: UndoMergeRequest, restore: RestoreRequest,
        recover: RecoverRequest, compress: CompressRequest, extract: ExtractRequest,
    );
}

pub(super) fn press(host: &mut Offscreen, key: Key, mods: Mods) {
    send_key(host, KeyEvent { key, mods });
    while host.turn() {}
}

pub(super) fn type_into_field(host: &mut Offscreen, text: &str) {
    for ch in text.chars() {
        host.runtime()
            .key(KeyEvent::from(Key::Text(ch.to_string())));
    }
    while host.turn() {}
}

pub(super) fn replace_field(host: &mut Offscreen, text: &str) {
    press(
        host,
        Key::Command('a'),
        Mods {
            ctrl: true,
            cmd: true,
            ..Mods::default()
        },
    );
    type_into_field(host, text);
}

fn idle(host: &mut Offscreen) {
    while host.turn() {
        host.runtime().settle_all();
    }
}

fn open_local(host: &mut Offscreen, path: &Path, count: usize) {
    let target = Location::local(path);
    host.app().open(target.clone());
    assert!(host.run_until(PATIENCE, |h| {
        h.app().browser().location_at(0).as_ref() == Some(&target)
            && h.app()
                .browser()
                .column_snapshot(0)
                .is_some_and(|s| !s.loading && s.count == count)
    }));
    idle(host);
}

fn entry_named(host: &Offscreen, name: &str) -> (usize, FileEntry) {
    host.app()
        .browser()
        .with_column_entries(0, |es| {
            es.iter()
                .enumerate()
                .find(|(_, e)| e.display_name == name)
                .map(|(i, e)| (i, FileEntry::clone(e)))
        })
        .flatten()
        .unwrap_or_else(|| panic!("missing {name:?}"))
}

fn open_new_item(host: &mut Offscreen, entry: FileEntry, naming: Naming) {
    host.runtime().update(|app: &mut App, tx| {
        assert!(super::begin_new_item(
            app,
            0,
            entry,
            naming,
            Initial::All,
            tx
        ))
    });
    while host.turn() {}
    assert!(host.app().rename.state.is_open());
}

#[test]
fn stem_selection_rule_matches_files_and_folders() {
    for name in [
        "todo.txt",
        "archive.tar.gz",
        ".bashrc",
        ".config.toml",
        "README",
        "trailing.",
        "a.b.c",
        "résumé.pdf",
        "日本語.txt",
    ] {
        let (s, e) = initial_selection(name, EntryKind::File, Initial::Stem);
        assert_eq!(
            (s, name[..e].chars().count()),
            (0, usize::try_from(rename_stem_end(name)).expect("n")),
            "{name}"
        );
        for folder in [EntryKind::Folder, EntryKind::Symlink(LinkTarget::Folder)] {
            assert_eq!(
                initial_selection(name, folder, Initial::Stem),
                (0, name.len())
            );
        }
    }
}

#[test]
fn remote_clamps_slashes_and_preserves_virtual_display_name() {
    let source = RemoteFileSource::new();
    let (share, f_uri, d_uri) = (
        "sftp://server/share",
        "sftp://server/share/new file",
        "sftp://server/share/new folder",
    );
    source.mark_mounted(share);
    source.set_listing(
        share,
        vec![
            remote_file_entry(Location::uri(f_uri), "new file"),
            remote_directory_entry(d_uri, "new folder"),
        ],
    );
    let v_folder = "sftp://server/virtual";
    source.mark_mounted(v_folder);
    let mut ve = remote_file_entry(
        Location::uri("sftp://server/virtual/doc-id-42"),
        "Quarterly Report.txt",
    );
    ve.native_name = "doc-id-42".into();
    source.set_listing(v_folder, vec![ve]);

    let runner = source.clone();
    hosted_with_source(
        MODULE,
        "remote_clamps_slashes_and_preserves_virtual_display_name",
        move || Rc::new(runner),
        move |host| run_remote(host, share, f_uri, d_uri, v_folder),
    );
}

fn run_remote(mut host: Offscreen, share: &str, f_uri: &str, d_uri: &str, v_folder: &str) {
    let ops = Rc::new(RecordingOps::default());
    host.app().browser().set_operation_provider(ops.clone());
    let open_remote = |h: &mut Offscreen, uri: &str, count: usize| {
        let loc = Location::uri(uri);
        h.app().open(loc.clone());
        assert!(h.run_until(PATIENCE, |h| {
            h.app().browser().location_at(0).as_ref() == Some(&loc)
                && h.app()
                    .browser()
                    .column_snapshot(0)
                    .is_some_and(|s| !s.loading && s.count == count)
        }));
        while h.turn() {}
    };

    open_remote(&mut host, share, 2);
    let f_entry = remote_file_entry(Location::uri(f_uri), "new file");
    let d_entry = remote_directory_entry(d_uri, "new folder");
    for (entry, naming, typed) in [
        (&f_entry, Naming::NewItem, "a/b"),
        (&d_entry, Naming::Path, "docs/"),
    ] {
        open_new_item(&mut host, entry.clone(), naming);
        replace_field(&mut host, typed);
        assert_eq!(host.app().rename.state.error(), Some(SLASH_ERROR));
        press(&mut host, Key::Enter, Mods::default());
        assert!(
            !host.app().rename.state.is_open()
                && ops.placed.borrow().is_empty()
                && ops.renamed.borrow().is_empty()
                && crate::error_dialog::shown_details(host.app()).is_none()
        );
    }
    open_new_item(&mut host, f_entry.clone(), Naming::NewItem);
    replace_field(&mut host, "plans");
    assert_eq!(host.app().rename.state.error(), None);
    press(&mut host, Key::Enter, Mods::default());
    assert_eq!(
        *ops.renamed.borrow(),
        vec![(f_entry.location, "plans".into())]
    );

    open_remote(&mut host, v_folder, 1);
    host.app().browser().select(0, 0);
    while host.turn() {}
    press(&mut host, Key::Function(2), Mods::default());
    assert_eq!(
        (
            host.app().rename.state.edit.text.as_str(),
            host.app().rename.state.edit.selected()
        ),
        ("Quarterly Report.txt", "Quarterly Report")
    );
}

#[test]
fn local_typed_paths_and_non_utf8_duplicate_rename_and_display_name() {
    hosted(
        MODULE,
        "local_typed_paths_and_non_utf8_duplicate_rename_and_display_name",
        run_local_and_non_utf8,
    );
}

fn run_local_and_non_utf8(mut host: Offscreen) {
    let folder = tempfile::tempdir().expect("tempdir");
    let (first, second) = (
        folder.path().join("new file"),
        folder.path().join("second file"),
    );
    std::fs::write(&first, b"").expect("1");
    std::fs::write(&second, b"").expect("2");
    open_local(&mut host, folder.path(), 2);

    let e1 = entry_named(&host, "new file").1;
    open_new_item(&mut host, e1, Naming::NewItem);
    replace_field(&mut host, "a/b");
    press(&mut host, Key::Enter, Mods::default());
    assert!(host.run_until(PATIENCE, |h| {
        folder.path().join("a/b").is_file()
            && !first.exists()
            && !h.app().browser().has_foreground_operation()
            && h.app()
                .browser()
                .column_snapshot(0)
                .is_some_and(|s| !s.loading)
            && h.app().browser().with_column_entries(0, |es| {
                es.iter().any(|e| e.display_name == "a")
                    && es.iter().any(|e| e.display_name == "second file")
            }) == Some(true)
    }));
    while host.turn() {}

    let e2 = entry_named(&host, "second file").1;
    open_new_item(&mut host, e2, Naming::NewItem);
    replace_field(&mut host, "docs/");
    press(&mut host, Key::Enter, Mods::default());
    assert!(
        host.run_until(PATIENCE, |_| folder.path().join("docs").is_dir()
            && !second.exists())
    );

    let raw_dir = tempfile::tempdir().expect("raw");
    let orig = raw_dir.path().join(OsStr::from_bytes(b"bad\xffname.txt"));
    std::fs::write(&orig, b"x").expect("orig");
    open_local(&mut host, raw_dir.path(), 1);

    let mut polluted = host.app().browser().entry_at(0, 0).expect("entry");
    polluted.display_name = "bad\u{fffd}name.txt (invalid encoding)".into();
    host.runtime().update(|app, tx| {
        assert!(super::open(
            app,
            super::Target {
                depth: 0,
                entry: polluted,
                naming: Naming::Path,
                initial: Initial::Stem,
            },
            tx
        ));
    });
    while host.turn() {}
    assert_eq!(
        (
            host.app().rename.state.edit.text.as_str(),
            host.app().rename.state.edit.selected()
        ),
        ("bad\u{fffd}name.txt", "bad\u{fffd}name")
    );
    press(&mut host, Key::Escape, Mods::default());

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
    let dup = raw_dir
        .path()
        .join(OsStr::from_bytes(b"bad\xffname (1).txt"));
    assert!(host.run_until(PATIENCE, |h| {
        dup.is_file()
            && !h.app().browser().has_foreground_operation()
            && h.app()
                .browser()
                .column_snapshot(0)
                .is_some_and(|s| !s.loading && s.count == 2)
    }));
    while host.turn() {}
    let dup_idx = host
        .app()
        .browser()
        .with_column_entries(0, |es| {
            es.iter().position(|e| e.location == Location::local(&dup))
        })
        .flatten()
        .expect("dup");
    host.app().browser().select(0, dup_idx);
    while host.turn() {}
    press(&mut host, Key::Function(2), Mods::default());
    assert_eq!(
        host.app().rename.state.edit.selected(),
        "bad\u{fffd}name (1)"
    );
    type_into_field(&mut host, "clean");
    press(&mut host, Key::Enter, Mods::default());
    assert!(
        host.run_until(PATIENCE, |_| raw_dir.path().join("clean.txt").is_file()
            && !dup.exists())
    );
}

#[test]
fn new_item_naming_selects_the_whole_name() {
    hosted(
        MODULE,
        "new_item_naming_selects_the_whole_name",
        |mut host| {
            let folder = tempfile::tempdir().expect("folder");
            std::fs::write(folder.path().join("untitled.txt"), b"x").expect("untitled");
            open_local(&mut host, folder.path(), 1);
            let (_, untitled) = entry_named(&host, "untitled.txt");
            open_new_item(&mut host, untitled, Naming::NewItem);
            assert_eq!(host.app().rename.state.edit.selected(), "untitled.txt");
        },
    );
}

mod freshness;
mod optimistic;
mod reveal;
