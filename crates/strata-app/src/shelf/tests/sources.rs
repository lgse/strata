// SPDX-License-Identifier: MIT

use std::{
    fs::{self, OpenOptions},
    io::Write,
    os::unix::fs::symlink,
    path::Path,
    time::Duration,
};

use rune::{Key, Mods};
use strata_components::{contract::EntryId, shelf_drawer::LIST_KEY};
use strata_core::model::{EntryKind, Location, MetadataValue};
use strata_fs::adapters::{FsQuirks, Quirks, fs_quirks::renumbered};

use super::{
    chord, fill, flash, focus_entry, focus_folder, hosted_tenxer_in, idle,
    input::{prompt_kind, type_path},
    names, press, show_or_hide,
};
use crate::shelf::Canonical;
use crate::{
    chooser::floating,
    host::offscreen::Offscreen,
    tenxer::PromptKind,
    test_support::{PATIENCE, fixture, remote::remote_file_entry, view},
};

const MODULE: &str = "shelf::tests::sources";

fn hosted_tenxer(name: &str, run: impl FnOnce(Offscreen)) {
    hosted_tenxer_in(MODULE, name, run);
}

fn assert_stays_empty(host: &mut Offscreen) {
    let appeared = host.run_until(Duration::from_millis(200), |h| {
        !h.app().shelf.items.is_empty()
    });
    assert!(!appeared, "shelf must stay empty, got {:?}", names(host));
    assert!(names(host).is_empty());
}

fn wait_for_queued_add_callbacks(host: &Offscreen) {
    let deadline = std::time::Instant::now() + PATIENCE;
    while host
        .app()
        .shelf
        .pending_adds
        .iter()
        .any(|handle| !handle.source().is_destroyed())
    {
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for pending shelf lookup"
        );
        if !glib::MainContext::default().iteration(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

#[test]
fn emptying_the_shelf_cancels_a_pending_unlisted_drop() {
    hosted_tenxer(
        "emptying_the_shelf_cancels_a_pending_unlisted_drop",
        |mut host| {
            let root = fixture();
            let documents = root.path().join("documents");
            let unlisted = documents.join("notes.txt");
            let queued = documents.join("spreadsheet.csv");
            let subsequent = documents.join("report.md");
            focus_folder(&mut host, root.path());

            // Emptied before the lookup runs, whether or not the shelf held anything.
            for holding in [false, true] {
                if holding {
                    focus_entry(&mut host, "todo.txt");
                    chord(&mut host, "b b");
                    assert_eq!(names(&host), ["todo.txt"]);
                }
                super::super::add_locations(host.app_mut(), vec![Location::local(&unlisted)]);
                assert_eq!(super::super::empty(host.app_mut()), holding);
                assert!(host.app().shelf.pending_adds.is_empty());
                assert_stays_empty(&mut host);
            }

            super::super::add_locations(host.app_mut(), vec![Location::local(&subsequent)]);
            assert!(host.run_until(PATIENCE, |h| names(h) == ["report.md"]));
            assert!(host.app().shelf.pending_adds.is_empty());

            // Emptied after the lookup queued its result.
            super::super::add_locations(host.app_mut(), vec![Location::local(&queued)]);
            wait_for_queued_add_callbacks(&host);
            assert!(super::super::empty(host.app_mut()));
            assert_stays_empty(&mut host);
        },
    );
}

struct SymlinkFixture {
    _root: tempfile::TempDir,
    parent: std::path::PathBuf,
    child: std::path::PathBuf,
    link: std::path::PathBuf,
    link_child: std::path::PathBuf,
    dest: std::path::PathBuf,
}

fn symlink_fixture() -> SymlinkFixture {
    let root = fixture();
    let parent = root.path().join("parent");
    let child = parent.join("child");
    let link = root.path().join("link");
    let link_child = link.join("child");
    let dest = root.path().join("dest");
    fs::create_dir(&parent).unwrap();
    fs::write(&child, "hello").unwrap();
    symlink(&parent, &link).unwrap();
    fs::create_dir(&dest).unwrap();
    SymlinkFixture {
        _root: root,
        parent,
        child,
        link,
        link_child,
        dest,
    }
}

fn undo(host: &mut Offscreen) {
    press(
        host,
        Key::Command('z'),
        Mods {
            ctrl: true,
            ..Mods::default()
        },
    );
}

fn move_shelf_and_assert_undo(host: &mut Offscreen, syms: &SymlinkFixture) {
    focus_folder(host, &syms.dest);
    chord(host, "b m");
    assert!(host.run_until(PATIENCE, |h| {
        h.app().shelf.items.is_empty()
            && syms.dest.join("parent/child").exists()
            && !h.app().browser().has_foreground_operation()
    }));
    idle(host);
    assert!(crate::transfer::dock_notices(host.app()).is_empty());
    assert!(!syms.dest.join("child").exists());
    assert!(!syms.parent.exists());

    undo(host);
    assert!(host.run_until(PATIENCE, |h| {
        syms.child.exists()
            && !syms.dest.join("parent").exists()
            && !h.app().browser().has_foreground_operation()
    }));
    idle(host);
    assert!(crate::transfer::dock_notices(host.app()).is_empty());
}

/// `name` in `folder` is already on the shelf, through another path.
fn assert_refused(host: &mut Offscreen, folder: &Path, name: &str) {
    focus_folder(host, folder);
    focus_entry(host, name);
    let selected = host.app().browser().selected_entries();
    assert!(!super::super::can_add(host.app(), &selected));
    chord(host, "b b");
    assert_eq!(flash(host).as_deref(), Some("Already on the shelf"));
}

#[test]
fn staging_symlink_child_then_parent_keeps_only_parent_and_undoes_cleanly() {
    hosted_tenxer(
        "staging_symlink_child_then_parent_keeps_only_parent_and_undoes_cleanly",
        |mut host| {
            let syms = symlink_fixture();

            focus_folder(&mut host, &syms.link);
            focus_entry(&mut host, "child");
            chord(&mut host, "b b");
            assert_eq!(names(&host), ["child"]);

            focus_folder(&mut host, syms._root.path());
            focus_entry(&mut host, "parent");
            chord(&mut host, "b b");
            assert_eq!(names(&host), ["parent"]);

            move_shelf_and_assert_undo(&mut host, &syms);
        },
    );
}

#[test]
fn staging_parent_then_symlink_child_refuses_child_and_undoes_cleanly() {
    hosted_tenxer(
        "staging_parent_then_symlink_child_refuses_child_and_undoes_cleanly",
        |mut host| {
            let syms = symlink_fixture();

            focus_folder(&mut host, syms._root.path());
            focus_entry(&mut host, "parent");
            chord(&mut host, "b b");
            assert_eq!(names(&host), ["parent"]);

            assert_refused(&mut host, &syms.link, "child");
            assert_eq!(names(&host), ["parent"]);

            move_shelf_and_assert_undo(&mut host, &syms);
        },
    );
}

#[test]
fn staging_symlink_child_then_real_child_deduplicates() {
    hosted_tenxer(
        "staging_symlink_child_then_real_child_deduplicates",
        |mut host| {
            let syms = symlink_fixture();

            focus_folder(&mut host, &syms.link);
            focus_entry(&mut host, "child");
            chord(&mut host, "b b");
            assert_eq!(names(&host), ["child"]);

            assert_refused(&mut host, &syms.parent, "child");
            assert_eq!(names(&host), ["child"]);
        },
    );
}

#[test]
fn staging_symlink_beside_parent_keeps_both_and_preserves_symlink() {
    hosted_tenxer(
        "staging_symlink_beside_parent_keeps_both_and_preserves_symlink",
        |mut host| {
            let syms = symlink_fixture();

            focus_folder(&mut host, syms._root.path());
            focus_entry(&mut host, "link");
            chord(&mut host, "b b");
            focus_entry(&mut host, "parent");
            chord(&mut host, "b b");
            assert_eq!(names(&host), ["link", "parent"]);

            focus_folder(&mut host, &syms.dest);
            chord(&mut host, "b p");
            assert!(host.run_until(PATIENCE, |_| {
                syms.dest.join("link").symlink_metadata().is_ok()
                    && syms.dest.join("parent/child").exists()
            }));
            idle(&mut host);
            let copied_link = syms.dest.join("link");
            assert!(
                fs::symlink_metadata(&copied_link)
                    .unwrap()
                    .file_type()
                    .is_symlink()
            );
            assert_eq!(fs::read_link(&copied_link).unwrap(), syms.parent);
            assert_eq!(names(&host), ["link", "parent"]);
        },
    );
}

#[test]
fn forgetting_parent_clears_staged_symlink_child_after_link_dangles() {
    hosted_tenxer(
        "forgetting_parent_clears_staged_symlink_child_after_link_dangles",
        |mut host| {
            let syms = symlink_fixture();

            focus_folder(&mut host, &syms.link);
            focus_entry(&mut host, "child");
            chord(&mut host, "b b");
            assert_eq!(names(&host), ["child"]);

            // The link dangles by the time the shelf hears of the move.
            fs::rename(&syms.parent, syms.dest.join("parent")).unwrap();
            assert!(!syms.link_child.exists());
            assert!(super::super::forget_locations(
                host.app_mut(),
                &[Location::local(&syms.parent)],
            ));
            assert!(host.app().shelf.items.is_empty());
        },
    );
}

fn row_detail(host: &Offscreen, name: &str) -> String {
    host.app()
        .shelf
        .items
        .iter()
        .find(|item| item.entry.display_name == name)
        .map(super::super::Item::detail)
        .unwrap_or_default()
}

fn drawer_summary(host: &Offscreen) -> String {
    let tree = host.tree();
    view::all(&tree, &|node| node["key"] == "shelf-summary")
        .into_iter()
        .next()
        .map(|node| view::text(node, "name"))
        .unwrap_or_default()
}

fn drawer_row_description(host: &Offscreen, name: &str) -> String {
    let tree = host.tree();
    view::all(&tree, &|node| node["key"] == LIST_KEY)
        .into_iter()
        .find_map(|list| {
            view::all(list, &|node| node["name"] == name)
                .into_iter()
                .next()
                .map(|row| view::text(row, "description"))
        })
        .unwrap_or_default()
}

fn assert_drawer_size(host: &Offscreen, name: &str, size: &str) {
    assert_eq!(row_detail(host, name), size);
    assert_eq!(host.app().shelf.size_label(), size);
    assert_eq!(drawer_summary(host), format!("1 item · {size}"));
    let description = drawer_row_description(host, name);
    assert!(
        description.contains(size),
        "expected drawer row description for {name} to contain {size:?}, got {description:?}"
    );
}

fn append_bytes(path: &Path, bytes: &[u8]) {
    let mut file = OpenOptions::new().append(true).open(path).unwrap();
    file.write_all(bytes).unwrap();
}

#[test]
fn reopening_the_drawer_remeasures_edited_file_sizes() {
    hosted_tenxer(
        "reopening_the_drawer_remeasures_edited_file_sizes",
        |mut host| {
            let root = fixture();
            let file = root.path().join("sized.txt");
            fs::write(&file, b"hello").unwrap();

            focus_folder(&mut host, root.path());
            focus_entry(&mut host, "sized.txt");
            chord(&mut host, "b b");
            chord(&mut host, "b l");
            assert!(host.run_until(PATIENCE, |h| h.app().shelf.measurement.is_none()));
            idle(&mut host);
            assert_drawer_size(&host, "sized.txt", "5 B");

            chord(&mut host, "b l");
            assert!(!super::super::is_open(host.app()));
            append_bytes(&file, &[b'x'; 30]);
            host.app().browser().reload_active();
            assert!(host.run_until(PATIENCE, |h| {
                h.app()
                    .browser()
                    .column_snapshot(0)
                    .is_some_and(|column| !column.loading)
            }));
            idle(&mut host);

            chord(&mut host, "b l");
            assert!(host.run_until(PATIENCE, |h| h.app().shelf.measurement.is_none()));
            idle(&mut host);
            assert_drawer_size(&host, "sized.txt", "35 B");
            assert_eq!(
                host.app().shelf.items[0].entry.size,
                MetadataValue::Known(35)
            );
        },
    );
}

#[test]
fn a_folder_keeps_its_count_while_it_is_measured_again() {
    hosted_tenxer(
        "a_folder_keeps_its_count_while_it_is_measured_again",
        |mut host| {
            let root = fixture();
            focus_folder(&mut host, root.path());
            focus_entry(&mut host, "documents");
            chord(&mut host, "b b");
            chord(&mut host, "b l");
            assert!(host.run_until(PATIENCE, |h| h.app().shelf.measurement.is_none()));
            let counted = host.app().shelf.items[0].detail();
            assert!(!counted.is_empty());

            host.runtime()
                .update(|app, _| app.shelf.invalidate_measurements());
            let item = &host.app().shelf.items[0];
            assert!(item.size.is_none());
            assert_eq!(item.detail(), counted);
        },
    );
}

#[test]
fn refreshing_while_open_updates_edited_file_sizes() {
    hosted_tenxer(
        "refreshing_while_open_updates_edited_file_sizes",
        |mut host| {
            let root = fixture();
            let file = root.path().join("sized.txt");
            fs::write(&file, b"hello").unwrap();

            focus_folder(&mut host, root.path());
            focus_entry(&mut host, "sized.txt");
            chord(&mut host, "b b");
            chord(&mut host, "b l");
            assert!(host.run_until(PATIENCE, |h| h.app().shelf.measurement.is_none()));
            idle(&mut host);
            assert_drawer_size(&host, "sized.txt", "5 B");

            append_bytes(&file, &[b'x'; 30]);
            host.app().browser().reload_active();
            assert!(host.run_until(PATIENCE, |h| {
                h.app().shelf.measurement.is_none()
                    && drawer_summary(h) == "1 item · 35 B"
                    && drawer_row_description(h, "sized.txt").contains("35 B")
            }));
            assert_drawer_size(&host, "sized.txt", "35 B");
            assert_eq!(
                host.app().shelf.items[0].entry.size,
                MetadataValue::Known(35)
            );
        },
    );
}

#[test]
fn apply_listed_size_skips_symlinks_and_folders() {
    let staged_entry = |name: &str, kind: EntryKind, size: MetadataValue<u64>| {
        let mut entry = remote_file_entry(Location::uri(format!("file:///tmp/{name}")), name);
        entry.kind = kind;
        entry.size = size;
        entry
    };

    let mut link_item = super::super::Item::new(
        EntryId::new(1),
        EntryId::new(2),
        staged_entry(
            "link.txt",
            EntryKind::FileSymbolicLink,
            MetadataValue::Unknown,
        ),
        &mut Canonical::default(),
    );
    for kind in [EntryKind::File, EntryKind::FileSymbolicLink] {
        let listed = staged_entry("link.txt", kind, MetadataValue::Known(99));
        assert!(!link_item.apply_listed_size(&listed));
        assert!(link_item.size.is_none());
        assert_eq!(link_item.entry.size, MetadataValue::Unknown);
    }

    let mut file_item = super::super::Item::new(
        EntryId::new(3),
        EntryId::new(4),
        staged_entry("replaced.txt", EntryKind::File, MetadataValue::Known(5)),
        &mut Canonical::default(),
    );
    let replaced = staged_entry(
        "replaced.txt",
        EntryKind::FileSymbolicLink,
        MetadataValue::Known(99),
    );
    assert!(!file_item.apply_listed_size(&replaced));
    assert_eq!(
        file_item.size.map(super::super::measure::Size::bytes),
        Some(5)
    );
    assert_eq!(file_item.entry.size, MetadataValue::Known(5));

    let mut folder_item = super::super::Item::new(
        EntryId::new(5),
        EntryId::new(6),
        staged_entry("dir", EntryKind::Directory, MetadataValue::Unknown),
        &mut Canonical::default(),
    );
    for kind in [EntryKind::Directory, EntryKind::File] {
        let listed = staged_entry("dir", kind, MetadataValue::Known(99));
        assert!(!folder_item.apply_listed_size(&listed));
        assert!(folder_item.size.is_none());
        assert_eq!(folder_item.entry.size, MetadataValue::Unknown);
    }
}

#[test]
fn an_unknown_listed_size_clears_and_remeasures() {
    hosted_tenxer(
        "an_unknown_listed_size_clears_and_remeasures",
        |mut host| {
            let root = fixture();
            let file = root.path().join("sized.txt");
            fs::write(&file, b"hello").unwrap();

            focus_folder(&mut host, root.path());
            focus_entry(&mut host, "sized.txt");
            chord(&mut host, "b b");
            chord(&mut host, "b l");
            assert!(host.run_until(PATIENCE, |h| h.app().shelf.measurement.is_none()));
            idle(&mut host);
            assert_drawer_size(&host, "sized.txt", "5 B");

            append_bytes(&file, &[b'x'; 30]);
            let mut updated = host.app().shelf.items[0].entry.clone();
            updated.size = MetadataValue::Unknown;
            let changed = host
                .app_mut()
                .shelf
                .apply_listing_updates(vec![(0, updated)]);
            assert!(changed);
            assert!(host.app().shelf.items[0].size.is_none());
            assert_eq!(host.app().shelf.items[0].entry.size, MetadataValue::Unknown);

            assert!(host.run_until(PATIENCE, |h| {
                h.app().shelf.measurement.is_none()
                    && drawer_summary(h) == "1 item · 35 B"
                    && drawer_row_description(h, "sized.txt").contains("35 B")
            }));
            assert_drawer_size(&host, "sized.txt", "35 B");
            assert_eq!(
                host.app().shelf.items[0].entry.size,
                MetadataValue::Known(35)
            );
        },
    );
}

/// Waits for the shelf to read what it was given, which it does off the UI thread: only then
/// can it tell a staged file from one put in its place.
fn identities_recorded(host: &mut Offscreen) {
    assert!(host.run_until(PATIENCE, |h| {
        h.app()
            .shelf
            .items
            .iter()
            .all(|item| item.identity.is_some())
    }));
}

fn stage_notes_and_open_archive(
    host: &mut Offscreen,
    root: &Path,
) -> (std::path::PathBuf, std::path::PathBuf) {
    let documents = root.join("documents");
    let archive = root.join("archive");
    focus_folder(host, &documents);
    focus_entry(host, "notes.txt");
    chord(host, "b b");
    assert_eq!(names(host), ["notes.txt"]);
    identities_recorded(host);
    focus_folder(host, &archive);
    (documents, archive)
}

#[test]
fn renaming_an_unmonitored_source_drops_it_when_the_drawer_reopens() {
    hosted_tenxer(
        "renaming_an_unmonitored_source_drops_it_when_the_drawer_reopens",
        |mut host| {
            let root = fixture();
            let (documents, _) = stage_notes_and_open_archive(&mut host, root.path());
            let renamed = documents.join("notes-renamed.txt");
            fs::rename(documents.join("notes.txt"), &renamed).unwrap();

            show_or_hide(&mut host);
            assert!(host.run_until(PATIENCE, |h| names(h).is_empty()));
            assert!(renamed.exists());
        },
    );
}

#[test]
fn replacing_an_unmonitored_source_drops_it_when_the_drawer_reopens() {
    hosted_tenxer(
        "replacing_an_unmonitored_source_drops_it_when_the_drawer_reopens",
        |mut host| {
            let root = fixture();
            let (documents, archive) = stage_notes_and_open_archive(&mut host, root.path());
            let notes = documents.join("notes.txt");
            let original = documents.join("notes-original.txt");
            // The original stays, so the replacement cannot reuse its inode.
            fs::rename(&notes, &original).unwrap();
            fs::write(&notes, "unrelated replacement").unwrap();

            show_or_hide(&mut host);
            assert!(host.run_until(PATIENCE, |h| names(h).is_empty()));
            assert_eq!(fs::read_to_string(&notes).unwrap(), "unrelated replacement");
            assert!(!archive.join("notes.txt").exists());
            assert!(original.exists());
        },
    );
}

#[derive(Clone, Copy, Debug)]
enum Since {
    Renumbered,
    Edited,
    Replaced,
}

#[test]
fn a_mount_that_renumbers_files_keeps_them_staged_until_one_is_replaced() {
    hosted_tenxer(
        "a_mount_that_renumbers_files_keeps_them_staged_until_one_is_replaced",
        |mut host| {
            for (since, kept) in [
                (Since::Renumbered, true),
                (Since::Edited, true),
                (Since::Replaced, false),
            ] {
                let root = fixture();
                let _sshfs = FsQuirks::install(root.path(), Quirks::sshfs());
                let (documents, _) = stage_notes_and_open_archive(&mut host, root.path());
                let notes = documents.join("notes.txt");
                match since {
                    Since::Renumbered => renumbered(&notes),
                    Since::Edited => append_bytes(&notes, b" and more"),
                    Since::Replaced => {
                        fs::rename(&notes, documents.join("notes-original.txt")).unwrap();
                        fs::write(&notes, "unrelated replacement").unwrap();
                    }
                }

                show_or_hide(&mut host);
                assert!(host.run_until(PATIENCE, |h| h.app().shelf.measurement.is_none()));
                assert_eq!(names(&host) == ["notes.txt"], kept, "{since:?}");
                show_or_hide(&mut host);
                super::super::empty(host.app_mut());
            }
        },
    );
}

#[test]
fn replacing_a_staged_file_with_a_symlink_stops_move_here() {
    hosted_tenxer(
        "replacing_a_staged_file_with_a_symlink_stops_move_here",
        |mut host| {
            let root = fixture();
            let (documents, archive) = stage_notes_and_open_archive(&mut host, root.path());
            let notes = documents.join("notes.txt");
            let original = documents.join("notes-original.txt");
            fs::rename(&notes, &original).unwrap();
            symlink(&original, &notes).unwrap();

            chord(&mut host, "b m");
            assert!(host.run_until(PATIENCE, |h| names(h).is_empty()));
            idle(&mut host);

            assert!(
                fs::symlink_metadata(&notes)
                    .unwrap()
                    .file_type()
                    .is_symlink()
            );
            assert!(!archive.join("notes.txt").exists());
            assert!(original.exists());
        },
    );
}

#[test]
fn editing_a_staged_file_in_place_keeps_it_movable() {
    hosted_tenxer(
        "editing_a_staged_file_in_place_keeps_it_movable",
        |mut host| {
            let root = fixture();
            let (documents, archive) = stage_notes_and_open_archive(&mut host, root.path());
            let notes = documents.join("notes.txt");
            let updated = "updated in place with more bytes than before";
            fs::write(&notes, updated).unwrap();

            show_or_hide(&mut host);
            let expected_len = updated.len() as u64;
            assert!(host.run_until(PATIENCE, |h| {
                h.app().shelf.items.first().is_some_and(|item| {
                    item.size
                        .is_some_and(|size| !size.incomplete && size.bytes() == expected_len)
                        && item.entry.size == strata_core::model::MetadataValue::Known(expected_len)
                })
            }));

            chord(&mut host, "b m");
            assert!(host.run_until(PATIENCE, |h| h.app().shelf.items.is_empty()));
            assert_eq!(
                fs::read_to_string(archive.join("notes.txt")).unwrap(),
                updated
            );
            assert!(!notes.exists());
        },
    );
}

#[test]
fn a_move_drops_a_replaced_source_and_moves_the_rest() {
    hosted_tenxer(
        "a_move_drops_a_replaced_source_and_moves_the_rest",
        |mut host| {
            for chooses in [false, true] {
                let root = fixture();
                let documents = root.path().join("documents");
                let archive = root.path().join("archive");
                focus_folder(&mut host, &documents);
                fill(&mut host, 2);
                chord(&mut host, "b b");
                assert_eq!(names(&host), ["notes.txt", "report.md"]);
                identities_recorded(&mut host);
                focus_folder(&mut host, &archive);

                let notes = documents.join("notes.txt");
                let original = documents.join("notes-original.txt");
                fs::rename(&notes, &original).unwrap();
                fs::write(&notes, "unrelated replacement").unwrap();

                if chooses {
                    chord(&mut host, "b M");
                    assert_eq!(prompt_kind(&host), Some(PromptKind::MoveTo));
                    assert!(floating::take(host.app_mut()).is_none());
                    type_path(&mut host, &archive);
                    press(&mut host, Key::Enter, Mods::default());
                } else {
                    chord(&mut host, "b m");
                }
                assert!(host.run_until(PATIENCE, |h| {
                    h.app().shelf.items.is_empty() && archive.join("report.md").exists()
                }));
                assert!(host.run_until(PATIENCE, |h| prompt_kind(h).is_none()));
                assert_eq!(fs::read_to_string(&notes).unwrap(), "unrelated replacement");
                assert!(!archive.join("notes.txt").exists());
                assert!(original.exists());
                assert!(!documents.join("report.md").exists());
            }
        },
    );
}

#[test]
fn replacing_a_staged_folder_drops_it_on_reopen_and_stops_move_here() {
    hosted_tenxer(
        "replacing_a_staged_folder_drops_it_on_reopen_and_stops_move_here",
        |mut host| {
            let root = fixture();
            let documents = root.path().join("documents");
            let original = root.path().join("documents-original");
            let archive = root.path().join("archive");

            focus_folder(&mut host, root.path());
            focus_entry(&mut host, "documents");
            chord(&mut host, "b b");
            assert_eq!(names(&host), ["documents"]);
            identities_recorded(&mut host);
            focus_folder(&mut host, &archive);

            fs::rename(&documents, &original).unwrap();
            fs::create_dir(&documents).unwrap();
            fs::write(documents.join("decoy.txt"), "decoy").unwrap();
            show_or_hide(&mut host);
            assert!(host.run_until(PATIENCE, |h| names(h).is_empty()));
            assert!(documents.join("decoy.txt").exists());
            assert!(!archive.join("documents").exists());

            focus_folder(&mut host, root.path());
            focus_entry(&mut host, "documents");
            chord(&mut host, "b b");
            assert_eq!(names(&host), ["documents"]);
            identities_recorded(&mut host);
            focus_folder(&mut host, &archive);
            let second = root.path().join("documents-second");
            fs::rename(&documents, &second).unwrap();
            symlink(&original, &documents).unwrap();

            chord(&mut host, "b m");
            assert!(host.run_until(PATIENCE, |h| names(h).is_empty()));
            idle(&mut host);
            assert!(
                fs::symlink_metadata(&documents)
                    .unwrap()
                    .file_type()
                    .is_symlink()
            );
            assert!(!archive.join("documents").exists());
        },
    );
}

#[test]
fn measuring_a_staged_symlink_does_not_record_link_length_as_file_size() {
    hosted_tenxer(
        "measuring_a_staged_symlink_does_not_record_link_length_as_file_size",
        |mut host| {
            let root = fixture();
            let documents = root.path().join("documents");
            let link = documents.join("notes-link.txt");
            symlink(documents.join("notes.txt"), &link).unwrap();

            focus_folder(&mut host, &documents);
            focus_entry(&mut host, "notes-link.txt");
            chord(&mut host, "b b");
            assert_eq!(names(&host), ["notes-link.txt"]);
            let initial_size = host.app().shelf.items[0].entry.size.clone();

            show_or_hide(&mut host);
            assert!(host.run_until(PATIENCE, |h| h.app().shelf.measurement.is_none()));
            idle(&mut host);

            let item = &host.app().shelf.items[0];
            assert!(item.size.is_none());
            assert_eq!(item.entry.size, initial_size);
        },
    );
}
