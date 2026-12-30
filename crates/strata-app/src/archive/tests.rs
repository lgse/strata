// SPDX-License-Identifier: MIT

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    rc::Rc,
};

use rune::{Key, KeyEvent, Mods, Tx};
use strata_core::model::{EntryKind, FileEntry, Location, MetadataValue};
use strata_fs::services::{
    CancelledOperation, OperationEvent, OperationRequestId, PasswordFailure, SkippedItem,
    SpecialKind, TransferReport,
};

use super::{Afterwards::Keep, ExtractJob, extract_entry, extract_to_chosen};
use crate::{
    App,
    commands::{self, On, Outcome},
    host::offscreen::Offscreen,
    shell,
    test_support::{PATIENCE, fixture, held::HeldExtractions, hosted, send_key, view::idle},
};

const MODULE: &str = "archive::tests";

fn repo_fixture(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(rel)
}

fn press(host: &mut Offscreen, key: Key, mods: Mods) {
    send_key(host, KeyEvent { key, mods });
    while host.turn() {}
}

fn open_dir(host: &mut Offscreen, root: &Path) {
    host.app().open(Location::local(root));
    assert!(host.run_until(PATIENCE, |h| {
        h.app().browser().column_entry_counts(0).is_some()
    }));
    while host.turn() {}
}

fn run_row(host: &mut Offscreen, cmd: &str, path: &Path) {
    let id = shell::id_of(host.app(), &Location::local(path));
    let cmd = cmd.to_owned();
    host.runtime().update(move |app: &mut App, tx: &mut Tx| {
        assert_eq!(commands::run(app, &cmd, On::Row((0, id)), tx), Outcome::Ran)
    });
    idle(host);
}

fn has_a11y(node: &serde_json::Value, role: &str, name: &str) -> bool {
    (node["role"].as_str() == Some(role) && node["name"].as_str() == Some(name))
        || node["children"]
            .as_array()
            .is_some_and(|cs| cs.iter().any(|c| has_a11y(c, role, name)))
}

fn select(host: &mut Offscreen, names: &[&str]) {
    let names: Vec<String> = names.iter().map(|&n| n.to_owned()).collect();
    assert!(host.app().browser().select_entries_by_name_at(0, &names));
    while host.turn() {}
}

fn is_selected_at(host: &Offscreen, dir: &Location, name: &str) -> bool {
    host.app().browser().active_location().as_ref() == Some(dir)
        && host
            .app()
            .browser()
            .selected_entries()
            .iter()
            .any(|e| e.display_name == name)
}

fn dummy_archive(path: &Path, name: &str) -> FileEntry {
    FileEntry {
        location: Location::local(path),
        thumbnail_path: None,
        native_name: name.into(),
        display_name: name.to_owned(),
        kind: EntryKind::File,
        size: MetadataValue::Unknown,
        modified_unix_seconds: MetadataValue::Unknown,
        created_unix_seconds: MetadataValue::Unknown,
        recent_unix_seconds: MetadataValue::Unknown,
        recent_uri: None,
        mode: MetadataValue::Known(0o644),
        image_dimensions: MetadataValue::Unknown,
        child_count: MetadataValue::Unknown,
        duration_seconds: MetadataValue::Unknown,
        listable: MetadataValue::Unknown,
        is_hidden: false,
    }
}

fn write_tar(archive: &Path, member: &str, contents: &[u8]) {
    let mut h = [0u8; 512];
    h[..member.len()].copy_from_slice(member.as_bytes());
    h[100..107].copy_from_slice(b"0000644");
    h[108..115].copy_from_slice(b"0000000");
    h[116..123].copy_from_slice(b"0000000");
    h[124..135].copy_from_slice(format!("{:011o}", contents.len()).as_bytes());
    h[136..147].copy_from_slice(b"14000000000");
    h[148..156].fill(b' ');
    h[156] = b'0';
    h[257..265].copy_from_slice(b"ustar\x0000");
    let sum: u32 = h.iter().map(|&b| u32::from(b)).sum();
    h[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    let mut bytes = Vec::from(h);
    bytes.extend_from_slice(contents);
    bytes.resize(bytes.len() + (512 - (contents.len() % 512)) % 512 + 1024, 0);
    std::fs::write(archive, bytes).expect("tar");
}

#[test]
fn extraction_compression_collisions_and_password_retry() {
    hosted(
        MODULE,
        "extraction_compression_collisions_and_password_retry",
        run_extract_and_password,
    );
}

fn run_extract_and_password(mut host: Offscreen) {
    let folder = fixture();
    let (root, docs) = (
        Location::local(folder.path()),
        Location::local(folder.path().join("documents")),
    );
    let (tar, other_tar, enc) = (
        folder.path().join("sample.tar"),
        folder.path().join("other.tar"),
        folder.path().join("content-encrypted.7z"),
    );
    write_tar(&tar, "unpacked.txt", b"from tar\n");
    write_tar(&other_tar, "into_docs.txt", b"in docs\n");
    std::fs::copy(repo_fixture("tests/qa/fixtures/content-encrypted.7z"), &enc).expect("7z");
    std::fs::write(folder.path().join("documents/00_first.txt"), "earlier\n").expect("seed");
    let orig = folder.path().join("readme.md.zip");
    std::fs::write(&orig, "original archive").expect("orig");
    open_dir(&mut host, folder.path());

    // 1. Rootless archive errors; abandoned extract_to_chosen clears pending nav; plain tar selects in place.
    host.runtime()
        .update(|app, tx| extract_entry(app, dummy_archive(Path::new("/"), "root.zip"), Keep, tx));
    idle(&mut host);
    assert!(has_a11y(&host.tree(), "dialog", "Cannot extract"));
    press(&mut host, Key::Escape, Mods::default());

    let (enc_e, d) = (dummy_archive(&enc, "content-encrypted.7z"), docs.clone());
    host.runtime()
        .update(move |app, tx| extract_to_chosen(app, ExtractJob::new(enc_e, d, Keep), tx));
    assert!(host.run_until(PATIENCE, |h| h.app().archive.open));
    press(&mut host, Key::Escape, Mods::default());

    run_row(&mut host, "extract", &tar);
    assert!(
        host.run_until(PATIENCE, |h| folder.path().join("unpacked.txt").exists()
            && is_selected_at(h, &root, "unpacked.txt"))
    );

    // 2. Compression collision: Keep Both & Replace.
    run_row(&mut host, "compress", &folder.path().join("readme.md"));
    press(&mut host, Key::Enter, Mods::default());
    assert!(host.run_until(PATIENCE, |h| crate::conflict_dialog::is_open(h.app())));
    press(
        &mut host,
        Key::Tab,
        Mods {
            shift: true,
            ..Mods::default()
        },
    );
    press(&mut host, Key::Enter, Mods::default());
    assert!(host.run_until(PATIENCE, |_| {
        folder.path().join("readme.md (1).zip").exists()
    }));
    assert_eq!(
        std::fs::read_to_string(&orig).expect("orig"),
        "original archive"
    );

    run_row(&mut host, "compress", &folder.path().join("readme.md"));
    press(&mut host, Key::Enter, Mods::default());
    assert!(host.run_until(PATIENCE, |h| crate::conflict_dialog::is_open(h.app())));
    press(&mut host, Key::Enter, Mods::default());
    assert!(host.run_until(PATIENCE, |_| {
        std::fs::read(&orig).is_ok_and(|b| b.starts_with(b"PK\x03\x04"))
    }));

    // 3. Encrypted archive: empty validation, wrong password inline retry, reveal toggle, valid extraction.
    run_row(&mut host, "extract", &enc);
    assert!(host.run_until(PATIENCE, |h| h.app().archive.open));
    press(&mut host, Key::Enter, Mods::default());
    assert!(has_a11y(&host.tree(), "label", "Enter a password"));

    press(&mut host, Key::Text("wrong".into()), Mods::default());
    press(&mut host, Key::Enter, Mods::default());
    assert!(host.run_until(PATIENCE, |h| {
        h.app()
            .archive
            .form
            .as_ref()
            .is_some_and(|f| f.error == Some("Invalid password"))
    }));
    assert!(!has_a11y(
        &host.tree(),
        "dialog",
        "Unable to complete operation"
    ));

    press(&mut host, Key::Text("secret".into()), Mods::default());
    press(&mut host, Key::Tab, Mods::default());
    press(&mut host, Key::Text(" ".into()), Mods::default());
    assert!(
        host.app().archive.form.as_ref().expect("f").revealed
            && has_a11y(&host.tree(), "button", "Hide password")
    );
    press(
        &mut host,
        Key::Tab,
        Mods {
            shift: true,
            ..Mods::default()
        },
    );
    press(&mut host, Key::Enter, Mods::default());
    let out = folder.path().join("protected.txt");
    assert!(host.run_until(PATIENCE, |h| {
        out.exists() && !h.app().browser().has_foreground_operation()
    }));
    assert_eq!(
        std::fs::read_to_string(&out).expect("out"),
        "password retry works\n"
    );

    // 4. Cross-folder extract_to_chosen and stale Reset clear pending nav.
    let (e2, d2) = (dummy_archive(&other_tar, "other.tar"), docs.clone());
    host.runtime()
        .update(move |app, tx| extract_to_chosen(app, ExtractJob::new(e2, d2, Keep), tx));
    assert!(host.run_until(PATIENCE, |h| is_selected_at(h, &docs, "into_docs.txt")));

    let pics = Location::local(folder.path().join("pictures"));
    host.runtime().update(move |app, tx| {
        app.archive.pending_destination = Some(docs);
        app.archive.pending_select = vec!["ghost.zip".into()];
        app.browser.navigate(pics);
        shell::settle(app, tx);
    });
    idle(&mut host);
    assert!(
        host.app().archive.pending_destination.is_none()
            && host.app().archive.pending_select.is_empty()
    );
}

#[test]
fn batch_extraction_handles_mixed_damaged_protected_and_cancellation() {
    hosted(
        MODULE,
        "batch_extraction_handles_mixed_damaged_protected_and_cancellation",
        run_batch_extraction,
    );
}

fn run_batch_extraction(mut host: Offscreen) {
    let folder = fixture();
    let (first, enc) = (
        folder.path().join("first.tar"),
        folder.path().join("content-encrypted.7z"),
    );
    write_tar(&first, "first.txt", b"one\n");
    write_tar(&folder.path().join("last.tar"), "last.txt", b"two\n");
    std::fs::write(folder.path().join("damaged.zip"), "not a zip").expect("damaged");
    std::fs::copy(repo_fixture("tests/qa/fixtures/content-encrypted.7z"), &enc).expect("7z");
    open_dir(&mut host, folder.path());

    select(&mut host, &["first.tar", "readme.md"]);
    run_row(&mut host, "extract", &first);
    assert_eq!(host.app().browser().last_started_operation(), None);

    select(&mut host, &["damaged.zip", "first.tar", "last.tar"]);
    run_row(&mut host, "extract", &first);
    assert!(host.run_until(PATIENCE, |h| {
        let sel: Vec<_> = h
            .app()
            .browser()
            .selected_entries()
            .into_iter()
            .map(|e| e.display_name)
            .collect();
        h.app().archive.batch.is_none()
            && ["first.txt", "last.txt"]
                .iter()
                .all(|n| sel.iter().any(|s| s == n))
    }));
    let tree = host.tree();
    assert!(
        has_a11y(&tree, "dialog", "Completed with errors")
            && tree.to_string().contains("damaged.zip")
    );
    press(&mut host, Key::Escape, Mods::default());

    let later = folder.path().join("later.txt");
    write_tar(&folder.path().join("later.tar"), "later.txt", b"after\n");
    assert!(
        host.run_until(PATIENCE, |h| h.app().browser().select_entries_by_name_at(
            0,
            &["content-encrypted.7z".into(), "later.tar".into()]
        ))
    );
    run_row(&mut host, "extract", &enc);
    assert!(host.run_until(PATIENCE, |h| h.app().archive.open));
    press(&mut host, Key::Escape, Mods::default());
    idle(&mut host);
    assert!(host.app().archive.batch.is_none() && !later.exists());

    let batch_dir = tempfile::tempdir().expect("batch");
    for n in ["a.zip", "b.zip", "c.zip"] {
        std::fs::write(batch_dir.path().join(n), "held").expect("zip");
    }
    open_dir(&mut host, batch_dir.path());
    let held = Rc::new(HeldExtractions::default());
    host.app().browser().set_operation_provider(held.clone());
    let shows = |h: &mut Offscreen, title: &str| {
        held.report(|request_id| OperationEvent::ArchiveStarted {
            request_id,
            total: 0,
        });
        h.run_until(PATIENCE, |h| has_a11y(&h.tree(), "group", title))
    };
    select(&mut host, &["a.zip", "b.zip", "c.zip"]);
    run_row(&mut host, "extract", &batch_dir.path().join("a.zip"));
    assert!(held.asked() == 1 && shows(&mut host, "Extracting archive 1 of 3"));

    held.report(|request_id| OperationEvent::Extracted {
        request_id,
        first_name: None,
        created: Vec::new(),
    });
    assert!(
        host.run_until(PATIENCE, |_| held.asked() == 2)
            && shows(&mut host, "Extracting archive 2 of 3")
    );
    assert!(!shell::modal_open(host.app()));

    run_row(&mut host, "extract", &batch_dir.path().join("c.zip"));
    assert!(held.asked() == 2 && has_a11y(&host.tree(), "dialog", "Another operation is active"));
    press(&mut host, Key::Escape, Mods::default());

    let origin = shell::tabs::shown_tab(host.app());
    let elsewhere = Location::local(folder.path());
    let there = elsewhere.clone();
    host.runtime().update(move |app: &mut App, tx| {
        shell::tabs::open(app, Some(there), 1, tx);
    });
    idle(&mut host);
    let other = shell::tabs::shown_tab(host.app());
    held.report(|request_id| OperationEvent::Extracted {
        request_id,
        first_name: None,
        created: Vec::new(),
    });
    assert!(
        host.run_until(PATIENCE, |_| held.asked() == 3)
            && shows(&mut host, "Extracting archive 3 of 3")
    );
    assert_eq!(shell::tabs::shown_tab(host.app()), other);

    let browser = shell::tabs::tab_browser(host.app(), origin).cloned();
    browser.expect("the batch's tab").cancel_file_operation();
    let res = CancelledOperation {
        completed: Vec::new(),
        failed: Vec::new(),
        not_attempted: Vec::new(),
        affected_locations: HashSet::new(),
    };
    held.report(|request_id| OperationEvent::Cancelled {
        request_id,
        result: res,
    });
    assert!(host.run_until(PATIENCE, |h| has_a11y(
        &h.tree(),
        "dialog",
        "Operation cancelled"
    )));
    press(&mut host, Key::Escape, Mods::default());
    host.runtime().update(move |app: &mut App, tx| {
        shell::tabs::show(app, origin, tx);
    });
    idle(&mut host);
    assert!(held.asked() == 3 && host.app().archive.batch.is_none());

    let archive = dummy_archive(&batch_dir.path().join("a.zip"), "a.zip");
    let chosen = Location::local(folder.path().join("documents"));
    host.runtime()
        .update(move |app, tx| extract_to_chosen(app, ExtractJob::new(archive, chosen, Keep), tx));
    assert_eq!(held.asked(), 4);
    host.app().browser().navigate(elsewhere.clone());
    idle(&mut host);
    held.report(|request_id| OperationEvent::Extracted {
        request_id,
        first_name: Some("todo.txt".into()),
        created: Vec::new(),
    });
    idle(&mut host);
    assert_eq!(host.app().browser().active_location(), Some(elsewhere));
}

#[test]
fn delete_after_extracting_takes_only_fully_extracted_archives() {
    hosted(
        MODULE,
        "delete_after_extracting_takes_only_fully_extracted_archives",
        run_delete_after_extracting,
    );
}

fn extracted(request_id: OperationRequestId) -> OperationEvent {
    OperationEvent::Extracted {
        request_id,
        first_name: None,
        created: Vec::new(),
    }
}

fn failed(
    password_failure: Option<PasswordFailure>,
) -> impl Fn(OperationRequestId) -> OperationEvent {
    move |request_id| OperationEvent::Failed {
        request_id,
        message: "refused".into(),
        password_failure,
    }
}

fn cancelled(request_id: OperationRequestId) -> OperationEvent {
    OperationEvent::Cancelled {
        request_id,
        result: CancelledOperation {
            completed: Vec::new(),
            failed: Vec::new(),
            not_attempted: Vec::new(),
            affected_locations: HashSet::new(),
        },
    }
}

fn link_left_out(request_id: OperationRequestId) -> OperationEvent {
    OperationEvent::ItemsReported {
        request_id,
        report: TransferReport {
            skipped: vec![SkippedItem {
                location: Location::local("/tmp/link"),
                kind: SpecialKind::Symlink,
            }],
            ..TransferReport::default()
        },
    }
}

fn run_delete_after_extracting(mut host: Offscreen) {
    let folder = tempfile::tempdir().expect("archives");
    for name in ["a.zip", "b.zip", "c.zip"] {
        std::fs::write(folder.path().join(name), "held").expect("zip");
    }
    open_dir(&mut host, folder.path());
    let held = Rc::new(HeldExtractions::default());
    host.app().browser().set_operation_provider(held.clone());
    let a = folder.path().join("a.zip");
    let report = |host: &mut Offscreen, event: &dyn Fn(OperationRequestId) -> OperationEvent| {
        held.report(event);
        idle(host);
    };
    let deleted = || -> Vec<(Vec<String>, bool)> {
        let requests = held.take_deletes().into_iter();
        let names = |entries: Vec<FileEntry>| entries.into_iter().map(|e| e.display_name).collect();
        requests.map(|r| (names(r.entries), r.permanent)).collect()
    };
    let trashed = |names: &[&str]| vec![(names.iter().map(|&n| n.to_owned()).collect(), false)];

    type Ends<'a> = &'a [&'a dyn Fn(OperationRequestId) -> OperationEvent];
    let cases: [(&str, Ends<'_>, bool); 5] = [
        ("extract", &[&extracted], false),
        ("extract-delete", &[&failed(None)], false),
        ("extract-delete", &[&cancelled], false),
        ("extract-delete", &[&link_left_out, &extracted], false),
        ("extract-delete", &[&extracted], true),
    ];
    for (index, (action, ends, removed)) in cases.into_iter().enumerate() {
        select(&mut host, &["a.zip"]);
        run_row(&mut host, action, &a);
        for end in ends {
            assert!(
                deleted().is_empty(),
                "case {index}: before the extraction ended"
            );
            report(&mut host, end);
        }
        let expected = if removed {
            trashed(&["a.zip"])
        } else {
            Vec::new()
        };
        assert_eq!(deleted(), expected, "case {index}");
        press(&mut host, Key::Escape, Mods::default());
    }

    run_row(&mut host, "extract-delete", &a);
    report(&mut host, &failed(Some(PasswordFailure::Required)));
    assert!(host.app().archive.open && deleted().is_empty());
    press(&mut host, Key::Text("secret".into()), Mods::default());
    press(&mut host, Key::Enter, Mods::default());
    report(&mut host, &extracted);
    assert_eq!(deleted(), trashed(&["a.zip"]));

    select(&mut host, &["a.zip", "b.zip", "c.zip"]);
    run_row(&mut host, "extract-delete", &a);
    report(&mut host, &extracted);
    report(&mut host, &failed(None));
    assert!(deleted().is_empty(), "nothing goes before the batch ends");
    let origin = shell::tabs::shown_tab(host.app());
    let there = Location::local(std::env::temp_dir());
    host.runtime().update(move |app: &mut App, tx| {
        shell::tabs::open(app, Some(there), 1, tx);
    });
    idle(&mut host);
    report(&mut host, &extracted);
    assert_ne!(shell::tabs::shown_tab(host.app()), origin);
    assert_eq!(deleted(), trashed(&["a.zip", "c.zip"]));
    press(&mut host, Key::Escape, Mods::default());
    host.runtime().update(move |app: &mut App, tx| {
        shell::tabs::show(app, origin, tx);
    });
    idle(&mut host);

    select(&mut host, &["a.zip", "b.zip"]);
    run_row(&mut host, "extract-delete", &a);
    report(&mut host, &extracted);
    report(&mut host, &cancelled);
    assert!(
        deleted().is_empty(),
        "a cancelled batch keeps every archive"
    );
}
