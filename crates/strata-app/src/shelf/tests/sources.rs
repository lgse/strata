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

use super::{
    chord, fill, flash, focus_entry, focus_folder, hosted_tenxer_in, idle, names, press,
    prompt_kind, show_or_hide, type_path,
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
            focus_entry(&mut host, "todo.txt");
            chord(&mut host, "b b");
            assert_eq!(names(&host), ["todo.txt"]);

            // Cancel before the async lookup starts.
            super::super::add_locations(host.app_mut(), vec![Location::local(&unlisted)]);
            assert!(super::super::empty(host.app_mut()));
            assert!(host.app().shelf.pending_adds.is_empty());
            assert_stays_empty(&mut host);

            // A subsequent drop after empty still lands and prunes its finished handle.
            super::super::add_locations(host.app_mut(), vec![Location::local(&subsequent)]);
            assert!(host.run_until(PATIENCE, |h| names(h) == ["report.md"]));
            assert!(host.app().shelf.pending_adds.is_empty());

            // Cancel after the lookup queued its callback on the inbox: generation check drops it.
            super::super::add_locations(host.app_mut(), vec![Location::local(&queued)]);
            wait_for_queued_add_callbacks(&host);
            assert!(super::super::empty(host.app_mut()));
            assert_stays_empty(&mut host);
        },
    );
}

#[test]
fn emptying_an_already_empty_shelf_cancels_a_pending_unlisted_drop() {
    hosted_tenxer(
        "emptying_an_already_empty_shelf_cancels_a_pending_unlisted_drop",
        |mut host| {
            let root = fixture();
            let unlisted = root.path().join("documents/notes.txt");
            focus_folder(&mut host, root.path());
            assert!(names(&host).is_empty());

            super::super::add_locations(host.app_mut(), vec![Location::local(&unlisted)]);
            assert!(!super::super::empty(host.app_mut()));
            assert!(host.app().shelf.pending_adds.is_empty());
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
    std::os::unix::fs::symlink(&parent, &link).unwrap();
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

            focus_folder(&mut host, &syms.link);
            focus_entry(&mut host, "child");
            let selected = host.app().browser().selected_entries();
            assert!(!super::super::can_add(host.app(), &selected));

            chord(&mut host, "b b");
            assert_eq!(names(&host), ["parent"]);
            assert_eq!(flash(&host).as_deref(), Some("Already on the shelf"));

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

            focus_folder(&mut host, &syms.parent);
            focus_entry(&mut host, "child");
            let selected = host.app().browser().selected_entries();
            assert!(!super::super::can_add(host.app(), &selected));

            chord(&mut host, "b b");
            assert_eq!(names(&host), ["child"]);
            assert_eq!(flash(&host).as_deref(), Some("Already on the shelf"));
            assert_eq!(host.app().shelf.items.len(), 1);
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

            // Moving parent makes link/child dangle before forget_locations runs.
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

            // Close the drawer, grow the file, refresh the listing, and reopen.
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
fn reopening_the_drawer_drops_file_replaced_by_symlink() {
    hosted_tenxer(
        "reopening_the_drawer_drops_file_replaced_by_symlink",
        |mut host| {
            let root = fixture();
            let file = root.path().join("sized.txt");
            let target = root.path().join("long-target-name.txt");
            fs::write(&file, b"hello").unwrap();
            fs::write(&target, [b't'; 35]).unwrap();

            focus_folder(&mut host, root.path());
            focus_entry(&mut host, "sized.txt");
            chord(&mut host, "b b");
            chord(&mut host, "b l");
            assert!(host.run_until(PATIENCE, |h| h.app().shelf.measurement.is_none()));
            idle(&mut host);
            assert_drawer_size(&host, "sized.txt", "5 B");

            chord(&mut host, "b l");
            assert!(!super::super::is_open(host.app()));
            fs::remove_file(&file).unwrap();
            symlink(&target, &file).unwrap();

            chord(&mut host, "b l");
            assert!(host.run_until(PATIENCE, |h| h.app().shelf.measurement.is_none()));
            idle(&mut host);

            assert!(host.run_until(PATIENCE, |h| h.app().shelf.items.is_empty()));
            assert_eq!(names(&host), Vec::<String>::new());
            assert_eq!(drawer_summary(&host), "");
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

    // Staged symlink ignores both regular and symlink listed updates.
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

    // Regular file replaced by a symlink entry on reload keeps its size intact.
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

    // Staged folder ignores directory and regular listed updates.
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
fn unknown_or_unavailable_listed_size_clears_and_remeasures() {
    hosted_tenxer(
        "unknown_or_unavailable_listed_size_clears_and_remeasures",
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

            for (metadata, extra, expected_bytes, expected_label) in [
                (MetadataValue::Unknown, 30, 35, "35 B"),
                (MetadataValue::Unavailable, 5, 40, "40 B"),
            ] {
                append_bytes(&file, &vec![b'x'; extra]);
                let mut updated = host.app().shelf.items[0].entry.clone();
                updated.size = metadata;
                let changed = host
                    .app_mut()
                    .shelf
                    .apply_listing_updates(vec![(0, updated)]);
                assert!(changed);
                assert!(host.app().shelf.items[0].size.is_none());
                assert_eq!(host.app().shelf.items[0].entry.size, MetadataValue::Unknown);

                assert!(host.run_until(PATIENCE, |h| {
                    h.app().shelf.measurement.is_none()
                        && drawer_summary(h) == format!("1 item · {expected_label}")
                        && drawer_row_description(h, "sized.txt").contains(expected_label)
                }));
                assert_drawer_size(&host, "sized.txt", expected_label);
                assert_eq!(
                    host.app().shelf.items[0].entry.size,
                    MetadataValue::Known(expected_bytes)
                );
            }
        },
    );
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
fn replacing_an_unmonitored_source_stops_move_here_without_reopening_the_drawer() {
    hosted_tenxer(
        "replacing_an_unmonitored_source_stops_move_here_without_reopening_the_drawer",
        |mut host| {
            let root = fixture();
            let (documents, archive) = stage_notes_and_open_archive(&mut host, root.path());
            let notes = documents.join("notes.txt");
            let original = documents.join("notes-original.txt");
            // Keep the original file alive so the replacement receives a distinct inode.
            fs::rename(&notes, &original).unwrap();
            fs::write(&notes, "unrelated replacement").unwrap();

            assert!(!super::super::is_open(host.app()));
            chord(&mut host, "b m");
            assert!(host.run_until(PATIENCE, |h| names(h).is_empty()));
            idle(&mut host);

            assert_eq!(fs::read_to_string(&notes).unwrap(), "unrelated replacement");
            assert!(!archive.join("notes.txt").exists());
            assert!(original.exists());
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
            std::os::unix::fs::symlink(&original, &notes).unwrap();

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
fn mixed_batch_drops_replaced_source_and_moves_valid_source() {
    hosted_tenxer(
        "mixed_batch_drops_replaced_source_and_moves_valid_source",
        |mut host| {
            let root = fixture();
            let documents = root.path().join("documents");
            let archive = root.path().join("archive");
            focus_folder(&mut host, &documents);
            fill(&mut host, 2);
            chord(&mut host, "b b");
            assert_eq!(names(&host), ["notes.txt", "report.md"]);
            focus_folder(&mut host, &archive);

            let notes = documents.join("notes.txt");
            let original = documents.join("notes-original.txt");
            fs::rename(&notes, &original).unwrap();
            fs::write(&notes, "unrelated replacement").unwrap();

            chord(&mut host, "b m");
            assert!(host.run_until(PATIENCE, |h| {
                h.app().shelf.items.is_empty() && archive.join("report.md").exists()
            }));
            assert_eq!(fs::read_to_string(&notes).unwrap(), "unrelated replacement");
            assert!(!archive.join("notes.txt").exists());
            assert!(original.exists());
            assert!(!documents.join("report.md").exists());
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
            focus_folder(&mut host, &archive);

            // Replace folder with a brand-new folder and reopen the drawer.
            fs::rename(&documents, &original).unwrap();
            fs::create_dir(&documents).unwrap();
            fs::write(documents.join("decoy.txt"), "decoy").unwrap();
            show_or_hide(&mut host);
            assert!(host.run_until(PATIENCE, |h| names(h).is_empty()));
            assert!(documents.join("decoy.txt").exists());
            assert!(!archive.join("documents").exists());

            // Stage the replacement folder, swap it for a symlink to the original, and Move here.
            focus_folder(&mut host, root.path());
            focus_entry(&mut host, "documents");
            chord(&mut host, "b b");
            assert_eq!(names(&host), ["documents"]);
            focus_folder(&mut host, &archive);
            let second = root.path().join("documents-second");
            fs::rename(&documents, &second).unwrap();
            std::os::unix::fs::symlink(&original, &documents).unwrap();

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
fn b_shift_m_drops_replaced_source_and_moves_valid_source() {
    hosted_tenxer(
        "b_shift_m_drops_replaced_source_and_moves_valid_source",
        |mut host| {
            let root = fixture();
            let documents = root.path().join("documents");
            let archive = root.path().join("archive");
            focus_folder(&mut host, &documents);
            fill(&mut host, 2);
            chord(&mut host, "b b");
            assert_eq!(names(&host), ["notes.txt", "report.md"]);
            focus_folder(&mut host, &archive);

            let notes = documents.join("notes.txt");
            let original = documents.join("notes-original.txt");
            fs::rename(&notes, &original).unwrap();
            fs::write(&notes, "unrelated replacement").unwrap();

            chord(&mut host, "b M");
            assert_eq!(prompt_kind(&host), Some(PromptKind::MoveTo));
            assert!(floating::take(host.app_mut()).is_none());
            type_path(&mut host, &archive);
            press(&mut host, Key::Enter, Mods::default());

            assert!(host.run_until(PATIENCE, |h| {
                h.app().shelf.items.is_empty() && archive.join("report.md").exists()
            }));
            assert!(host.run_until(PATIENCE, |h| prompt_kind(h).is_none()));
            assert_eq!(fs::read_to_string(&notes).unwrap(), "unrelated replacement");
            assert!(!archive.join("notes.txt").exists());
            assert!(original.exists());
            assert!(!documents.join("report.md").exists());
        },
    );
}

#[test]
fn b_shift_m_skips_transfer_when_all_sources_are_replaced() {
    hosted_tenxer(
        "b_shift_m_skips_transfer_when_all_sources_are_replaced",
        |mut host| {
            let root = fixture();
            let (documents, archive) = stage_notes_and_open_archive(&mut host, root.path());
            let notes = documents.join("notes.txt");
            let original = documents.join("notes-original.txt");
            fs::rename(&notes, &original).unwrap();
            fs::write(&notes, "replacement content").unwrap();

            chord(&mut host, "b M");
            assert_eq!(prompt_kind(&host), Some(PromptKind::MoveTo));
            assert!(floating::take(host.app_mut()).is_none());
            type_path(&mut host, &archive);
            press(&mut host, Key::Enter, Mods::default());

            assert!(host.run_until(PATIENCE, |h| h.app().shelf.items.is_empty()));
            assert!(host.run_until(PATIENCE, |h| prompt_kind(h).is_none()));
            idle(&mut host);
            assert_eq!(fs::read_to_string(&notes).unwrap(), "replacement content");
            assert!(!archive.join("notes.txt").exists());
            assert!(original.exists());
            assert!(documents.join("notes-original.txt").exists());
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
            std::os::unix::fs::symlink(documents.join("notes.txt"), &link).unwrap();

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
