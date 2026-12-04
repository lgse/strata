// SPDX-License-Identifier: MIT

use std::{cell::RefCell, ffi::OsStr, os::unix::ffi::OsStrExt, path::Path, rc::Rc};

use rune::{Key, KeyEvent, Mods};
use strata_components::{
    contract::{EntryKind, LinkTarget},
    preview_drawer::FILES_KEY,
    rename::{
        Initial, initial_selection,
        keys::{FIELD, MESSAGE},
    },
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
    shell,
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

fn show_view(host: &mut Offscreen, mode: &str) {
    let m = mode.to_owned();
    host.runtime().update(move |app, tx| {
        let _ = shell::show_view(app, &m, tx);
    });
    idle(host);
}

fn entry_named(host: &Offscreen, name: &str) -> (usize, FileEntry) {
    host.app()
        .browser()
        .with_column_entries(0, |es| {
            es.iter()
                .enumerate()
                .find(|(_, e)| e.display_name == name)
                .map(|(i, e)| (i, e.clone()))
        })
        .flatten()
        .unwrap_or_else(|| panic!("missing {name:?}"))
}

fn open_new_item(host: &mut Offscreen, entry: FileEntry, naming: Naming) {
    host.runtime()
        .update(|app: &mut App, tx| assert!(super::begin_new_item(app, 0, entry, naming, tx)));
    while host.turn() {}
    assert!(host.app().rename.state.is_open());
}

fn el_rect(host: &mut Offscreen, key: &str) -> [f32; 4] {
    host.runtime()
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .expect(key)
        .rect
}

fn focused_field(host: &Offscreen) -> rune::ElementInfo {
    host.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(FIELD) && e.focused)
        .expect("field")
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
fn callout_placement_initial_selection_alignment_and_icons_overflow() {
    hosted(
        MODULE,
        "callout_placement_initial_selection_alignment_and_icons_overflow",
        run_callout_and_align,
    );
}

fn run_callout_and_align(mut host: Offscreen) {
    const FOLDER_ERR: &str = "An existing file can’t become a folder";
    const LONG: &str = "zzz_very_long_filename_that_exceeds_normal_column_widths_to_test_truncation_and_rename_field_overflow_1234567890.txt";

    // 1. Callout flips above footer on bottom row and wraps in narrow Icons viewport.
    let many = tempfile::tempdir().expect("many");
    for i in 1..=18 {
        std::fs::write(many.path().join(format!("item_{i:02}.txt")), b"x").expect("f");
    }
    std::fs::write(many.path().join(LONG), b"x").expect("long");
    host.runtime().set_viewport((520.0, 340.0), 1.0);
    open_local(&mut host, many.path(), 19);

    let check_callout = |h: &mut Offscreen, win_w: f32| -> [f32; 4] {
        assert_eq!(h.app().rename.state.error(), Some(FOLDER_ERR));
        let (field, msg, footer, files) = (
            el_rect(h, FIELD),
            el_rect(h, MESSAGE),
            el_rect(h, "footer"),
            el_rect(h, FILES_KEY),
        );
        assert!(
            msg[1] + msg[3] <= field[1]
                && msg[1] + msg[3] <= footer[1]
                && msg[0] >= files[0]
                && msg[0] + msg[2] <= files[0] + files[2]
                && msg[0] + msg[2] <= win_w
        );
        msg
    };

    let open_f2 = |h: &mut Offscreen, row: usize| {
        h.app().browser().select(0, row);
        idle(h);
        press(h, Key::Function(2), Mods::default());
    };
    open_f2(&mut host, 18);
    replace_field(&mut host, "foo/");
    idle(&mut host);
    let single_h = check_callout(&mut host, 520.0)[3];
    press(&mut host, Key::Escape, Mods::default());

    show_view(&mut host, "icons");
    host.runtime().set_viewport((260.0, 340.0), 1.0);
    idle(&mut host);
    open_f2(&mut host, 18);
    replace_field(&mut host, "foo/");
    idle(&mut host);
    assert!(check_callout(&mut host, 260.0)[3] > single_h);
    press(&mut host, Key::Escape, Mods::default());

    // 2. Initial::All vs Initial::Stem, Icons centering vs Columns start-align, and Icons overflow fallback.
    host.runtime().set_viewport((1200.0, 760.0), 1.0);
    let small = tempfile::tempdir().expect("small");
    for n in ["ab.txt", "untitled.txt"] {
        std::fs::write(small.path().join(n), b"x").expect(n);
    }
    open_local(&mut host, small.path(), 2);
    let (ab_idx, _) = entry_named(&host, "ab.txt");
    let (_, untitled_entry) = entry_named(&host, "untitled.txt");

    let caret_box = |f: &rune::ElementInfo| {
        let c = f.caret.expect("caret");
        let (l, r) = (f.rect[0] + f.inset[0], f.rect[0] + f.rect[2] - f.inset[2]);
        assert!(c[0] >= l - 0.5 && c[0] + c[2] <= r + 1.0);
        (c[0], l, r)
    };

    for (mode, centered) in [("columns", false), ("icons", true)] {
        show_view(&mut host, mode);
        open_new_item(&mut host, untitled_entry.clone(), Naming::NewItem);
        assert_eq!(host.app().rename.state.edit.selected(), "untitled.txt");
        press(&mut host, Key::Escape, Mods::default());

        open_f2(&mut host, ab_idx);
        assert_eq!(host.app().rename.state.edit.selected(), "ab");
        press(&mut host, Key::Home, Mods::default());
        let (hx, l, r) = caret_box(&focused_field(&host));
        press(&mut host, Key::End, Mods::default());
        let (ex, _, _) = caret_box(&focused_field(&host));
        let (lg, rg) = (hx - l, r - ex);
        assert!(if centered {
            lg > 2.0 && (lg - rg).abs() <= 2.0
        } else {
            lg <= 2.0 && rg > lg + 4.0
        });
        press(&mut host, Key::Escape, Mods::default());
    }

    // Typing past width falls back to start-align; shortening re-centers.
    open_f2(&mut host, ab_idx);
    press(&mut host, Key::End, Mods::default());
    for _ in 0..30 {
        type_into_field(&mut host, "m");
        caret_box(&focused_field(&host));
    }
    press(&mut host, Key::Home, Mods::default());
    let (hx, l, _) = caret_box(&focused_field(&host));
    assert!((hx - l).abs() <= 2.0);
    replace_field(&mut host, "ab.txt");
    press(&mut host, Key::Home, Mods::default());
    let (sh, sl, sr) = caret_box(&focused_field(&host));
    press(&mut host, Key::End, Mods::default());
    let (se, _, _) = caret_box(&focused_field(&host));
    assert!(sh - sl > 2.0 && ((sh - sl) - (sr - se)).abs() <= 2.0);
}

mod freshness;
mod optimistic;
mod reveal;
