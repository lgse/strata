// SPDX-License-Identifier: MIT

use std::{
    ffi::OsStr,
    fs,
    os::unix::ffi::OsStrExt as _,
    time::{Duration, Instant},
};

use rustix::io::Errno;

use super::{
    Presence, child_folders, children, destination_folder, folder, folder_was_deleted, presence,
    writable_folder,
};
use crate::{
    adapters::{
        local_operations::tests::fs_quirks::{FsQuirks, Op, Quirks},
        volume::{MountTable, mount_lanes, mount_watch},
    },
    model::Location,
    services::{LocationValidationError, file_activity},
    test_support::{Gate, PrivateContext},
};

fn answer<T>(probe: impl Future<Output = T>) -> T {
    PrivateContext::new().block_on(probe)
}

fn wait_until(done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < deadline, "timed out");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn presence_folder_destination_writable_child_prefix_and_stalls()
-> Result<(), Box<dyn std::error::Error>> {
    // Presence: file, folder, dangling link, absent, IO-error -> Unknown, unreachable remote -> Unknown.
    let root = tempfile::tempdir()?;
    fs::write(root.path().join("file"), b"c")?;
    fs::write(root.path().join("flaky"), b"c")?;
    fs::create_dir(root.path().join("folder"))?;
    std::os::unix::fs::symlink(root.path().join("nowhere"), root.path().join("dangling"))?;
    let _s = FsQuirks::install(
        root.path(),
        Quirks {
            fail: vec![(Op::Stat, "flaky", 0, Errno::IO)],
            ..Quirks::default()
        },
    );
    let rows = [
        ("file", "file"),
        ("folder", "folder"),
        ("dangling", "file"),
        ("missing", "absent"),
        ("file/child", "absent"),
        ("flaky", "unknown"),
    ];
    let locs: Vec<_> = rows
        .iter()
        .map(|(n, _)| Location::local(root.path().join(n)))
        .collect();
    let got: Vec<_> = answer(presence(&locs, &gio::Cancellable::new()))
        .iter()
        .map(|p| match p {
            Presence::Absent => "absent",
            Presence::Present { folder: true } => "folder",
            Presence::Present { folder: false } => "file",
            Presence::Unknown => "unknown",
        })
        .collect();
    assert_eq!(got, rows.iter().map(|(_, e)| *e).collect::<Vec<_>>());
    assert!(matches!(
        answer(presence(
            &[Location::uri("sftp://strata-probe-test.invalid/m")],
            &gio::Cancellable::new()
        ))
        .as_slice(),
        [Presence::Unknown]
    ));

    // folder(), destination_folder(), and writable_folder() across real, symlink, locked/RO, file, missing.
    let dir = tempfile::tempdir()?;
    for d in ["folder", "locked", "ro"] {
        fs::create_dir(dir.path().join(d))?;
    }
    fs::write(dir.path().join("file"), b"c")?;
    std::os::unix::fs::symlink(dir.path().join("folder"), dir.path().join("link"))?;
    let _s2 = FsQuirks::install(
        dir.path(),
        Quirks {
            fail: vec![
                (Op::OpenPath, "*", 2, Errno::ACCESS),
                (Op::Access, "ro", 0, Errno::ROFS),
            ],
            ..Quirks::default()
        },
    );
    let real = dir.path().canonicalize()?;
    let rf = real.join("folder");
    for (n, list, dest) in [
        ("folder", Ok(()), Ok(rf.clone())),
        ("link", Ok(()), Ok(rf.clone())),
        (
            "file",
            Err(LocationValidationError::NotDirectory),
            Err(LocationValidationError::NotDirectory),
        ),
        (
            "missing",
            Err(LocationValidationError::Missing),
            Err(LocationValidationError::Missing),
        ),
        (
            "locked",
            Err(LocationValidationError::Inaccessible),
            Ok(real.join("locked")),
        ),
    ] {
        let p = dir.path().join(n);
        assert_eq!(answer(folder(&p)), list, "{n}");
        assert_eq!(answer(destination_folder(&p)), dest, "{n}");
    }
    assert_eq!(
        answer(writable_folder(&dir.path().join("link"))),
        Ok(Some(rf))
    );
    assert_eq!(answer(writable_folder(&dir.path().join("ro"))), Ok(None));

    // child_folders() prefix, hidden, symlinks, scan cap, and operation fence.
    let cf = tempfile::tempdir()?;
    for d in [
        "Docs",
        "Downloads",
        ".dotfiles",
        "other",
        "İndirilenler",
        "Işıklar",
    ] {
        fs::create_dir(cf.path().join(d))?;
    }
    std::os::unix::fs::symlink(cf.path().join("other"), cf.path().join("documents"))?;
    let listed = |prefix, hidden, cap| {
        let mut ns = answer(child_folders(cf.path(), prefix, hidden, cap));
        ns.sort();
        ns
    };
    assert_eq!(listed("do", false, 100), ["Docs", "Downloads", "documents"]);
    assert_eq!(listed(".", true, 100), [".dotfiles"]);
    assert_eq!(listed("ind", false, 100), ["İndirilenler"]);
    assert_eq!(listed("ışı", false, 100), ["Işıklar"]);
    assert!(listed("", true, 2).len() <= 2);
    // children() lists files beside the folders, says which a link leads to, and leaves
    // out a name that text cannot spell.
    fs::write(cf.path().join("donut.txt"), b"c")?;
    fs::write(cf.path().join(OsStr::from_bytes(b"do\xff.txt")), b"c")?;
    fs::write(cf.path().join(".dotfile"), b"c")?;
    std::os::unix::fs::symlink(cf.path().join("donut.txt"), cf.path().join("done.txt"))?;
    let both = |prefix, hidden| {
        let mut found: Vec<_> = answer(children(cf.path(), prefix, hidden, 100))
            .into_iter()
            .map(|child| (child.name, child.folder))
            .collect();
        found.sort();
        found
    };
    let named = |pairs: &[(&str, bool)]| -> Vec<(String, bool)> {
        pairs.iter().map(|(n, f)| ((*n).to_owned(), *f)).collect()
    };
    assert_eq!(
        both("do", false),
        named(&[
            ("Docs", true),
            ("Downloads", true),
            ("documents", true),
            ("done.txt", false),
            ("donut.txt", false),
        ])
    );
    assert_eq!(
        both(".dot", true),
        named(&[(".dotfile", false), (".dotfiles", true)])
    );
    assert!(both(".dot", false).is_empty());
    let op = file_activity::begin(file_activity::OperationScope::default());
    let fence = op.fence([cf.path()]);
    assert!(listed("do", false, 100).is_empty());
    drop(fence);
    assert_eq!(listed("do", false, 100).len(), 3);

    // Stalled mount fails follow-ups immediately, recovers; concurrent folder() coalesces.
    let sr = tempfile::tempdir()?;
    fs::write(sr.path().join("stuck"), b"c")?;
    fs::write(sr.path().join("other"), b"c")?;
    let g1 = Gate::default();
    let _sc1 = FsQuirks::install(
        sr.path(),
        Quirks {
            before: vec![(Op::Stat, "stuck", 0, g1.racer())],
            ..Quirks::default()
        },
    );
    let stuck = Location::local(sr.path().join("stuck"));
    let p1 = std::thread::spawn(move || answer(presence(&[stuck], &gio::Cancellable::new())).len());
    wait_until(|| g1.reached());
    wait_until(|| mount_lanes::responsiveness(sr.path()) == mount_lanes::Responsiveness::Stalled);
    assert!(matches!(
        answer(presence(
            &[Location::local(sr.path().join("other"))],
            &gio::Cancellable::new()
        ))
        .as_slice(),
        [Presence::Unknown]
    ));
    assert!(matches!(
        answer(folder(sr.path())),
        Err(LocationValidationError::Unavailable(_))
    ));
    drop(g1);
    assert_eq!(p1.join().expect("p1"), 1);
    assert!(matches!(
        answer(presence(
            &[Location::local(sr.path().join("other"))],
            &gio::Cancellable::new()
        ))
        .as_slice(),
        [Presence::Present { folder: false }]
    ));

    let r3 = tempfile::tempdir()?;
    let slow = r3.path().join("slow");
    fs::create_dir(&slow)?;
    let g3 = Gate::default();
    let s3 = FsQuirks::install(
        r3.path(),
        Quirks {
            before: vec![(Op::FolderStamp, "slow", 0, g3.racer())],
            ..Quirks::default()
        },
    );
    let chk = || {
        let p = slow.clone();
        std::thread::spawn(move || answer(folder(&p)))
    };
    let first = chk();
    wait_until(|| g3.reached());
    let repeats = [chk(), chk()];
    std::thread::sleep(Duration::from_millis(150));
    assert_eq!(s3.count(Op::FolderStamp), 1);
    drop(g3);
    for h in std::iter::once(first).chain(repeats) {
        assert_eq!(h.join().expect("chk"), Ok(()));
    }
    assert_eq!(s3.count(Op::FolderStamp), 2);
    Ok(())
}

#[test]
fn folder_deletion_and_worker_panic_localization() {
    crate::test_support::isolated_test(
        "adapters::local_operations::probes::tests::folder_deletion_and_worker_panic_localization",
        || {
            let root = tempfile::tempdir().expect("fixture");
            let (crowded, empty, mounts) = (
                root.path().join("crowded"),
                root.path().join("empty"),
                root.path().join("mounts"),
            );
            for d in [&crowded, &empty, &mounts] {
                fs::create_dir(d).expect("d");
            }
            for p in [&crowded, &mounts] {
                fs::create_dir(p.join("kept")).expect("k");
            }
            mount_watch::publish_for_isolated_test(Some(MountTable::parse(format!(
                "1 0 8:1 / / rw - ext4 /dev/root rw\n900 1 0:90 / {} rw - vfat /dev/sdb1 rw\n",
                mounts.join("drive").display()
            ))));
            for (path, deleted) in [
                (crowded.join("gone"), true),
                (crowded.join("kept"), false),
                (empty.join("gone"), false),
                (mounts.join("gone"), false),
            ] {
                assert_eq!(answer(folder_was_deleted(&path)), deleted);
            }

            let rows = [
                ("en", "The folder check stopped unexpectedly"),
                (
                    "fr",
                    "la vérification du dossier s’est arrêtée de manière inattendue",
                ),
            ];
            let pr = tempfile::tempdir().expect("p");
            let failing = || -> Box<dyn FnMut() + Send> { Box::new(|| panic!("boom")) };
            let _s = FsQuirks::install(
                pr.path(),
                Quirks {
                    before: rows
                        .iter()
                        .map(|(l, _)| (Op::FolderStamp, *l, 0, failing()))
                        .collect(),
                    ..Quirks::default()
                },
            );
            for (locale, reason) in rows {
                let checked = pr.path().join(locale);
                fs::create_dir(&checked).expect("d");
                rust_i18n::set_locale(locale);
                assert_eq!(
                    answer(folder(&checked)),
                    Err(LocationValidationError::Unavailable(reason.into()))
                );
            }
        },
    );
}

#[test]
fn source_proof_survives_edits_but_not_an_equal_length_replacement() {
    use crate::services::Proof;
    let tmp = tempfile::tempdir().expect("temporary source root");
    let real = tmp.path().join("real");
    fs::create_dir(&real).expect("create source folder");
    let alias = tmp.path().join("link");
    std::os::unix::fs::symlink(&real, &alias).expect("create link");
    let name = OsStr::from_bytes(b"report\xff");
    let file = real.join(name);
    fs::write(&file, "one").expect("write fixture");
    let cancel = gio::Cancellable::new();
    let probe = || {
        answer(super::sources(
            &[Location::local(alias.join(name)), Location::local(&alias)],
            &cancel,
        ))
        .into_iter()
        .map(|r| r.expect("present entry"))
        .collect::<Vec<_>>()
    };
    let before = probe();
    assert_eq!(before[0].expected.key, Location::local(&file));
    assert!(before[1].expected.link && !before[1].expected.folder);
    fs::write(&file, "another").expect("write fixture");
    assert_eq!(before[0].expected.proof(&probe()[0].expected), Proof::Same);
    fs::rename(&file, real.join("old")).expect("move original aside");
    fs::write(&file, "two").expect("write fixture");
    assert_eq!(
        before[0].expected.proof(&probe()[0].expected),
        Proof::Different
    );
    fs::remove_file(&file).expect("remove fixture");
    assert!(matches!(
        answer(super::sources(&[Location::local(&file)], &cancel))[0],
        Err(super::SourceError::Missing)
    ));
}

fn capture_sources(locations: &[Location]) -> crate::services::ExpectedSources {
    let sources = answer(super::sources(locations, &gio::Cancellable::new()));
    std::sync::Arc::new(
        locations
            .iter()
            .cloned()
            .zip(
                sources
                    .into_iter()
                    .map(|s| s.expect("staged source").expected),
            )
            .collect(),
    )
}

fn guarded_move(
    locations: [Location; 2],
    destination: Location,
) -> crate::services::OperationEvent {
    use crate::services::{
        OperationEvent, OperationRequestId, PasteItem, PasteRequest, TransferConflict,
    };
    use futures_lite::StreamExt as _;
    use std::rc::Rc;

    let request = PasteRequest {
        id: OperationRequestId(1),
        expected: Some(capture_sources(&locations)),
        destination,
        move_sources: true,
        items: locations
            .map(|source| PasteItem {
                source,
                conflict: TransferConflict::FailIfExists,
                target_name: None,
            })
            .into(),
    };
    let (send, mut events) = futures_channel::mpsc::unbounded();
    let _operation = super::super::paste::paste(
        request,
        Rc::new(move |event| {
            if matches!(
                event,
                OperationEvent::Pasted { .. } | OperationEvent::TransferFailed { .. }
            ) {
                send.unbounded_send(event).expect("deliver move outcome");
            }
        }),
    );
    glib::MainContext::default()
        .block_on(events.next())
        .expect("move outcome")
}

#[test]
fn guarded_move_rejects_an_intermediate_link_or_its_folder_before_any_move()
-> Result<(), Box<dyn std::error::Error>> {
    use crate::services::OperationEvent;
    use std::os::unix::fs::symlink;

    let _serial = crate::test_support::ASYNC_MAIN_CONTEXT_DEFAULT
        .lock()
        .expect("default context");
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    for folder in ["real", "links", "out"] {
        fs::create_dir(root.join(folder))?;
    }
    fs::write(root.join("real/child.txt"), b"keep")?;
    symlink("../real", root.join("links/middle"))?;
    symlink("links/middle", root.join("top"))?;
    let child = "top/child.txt";
    for dependency in ["links/middle", "links"] {
        for names in [[dependency, child], [child, dependency]] {
            let locations = names.map(|name| Location::local(root.join(name)));
            let event = guarded_move(locations, Location::local(root.join("out")));
            let OperationEvent::TransferFailed {
                completed_locations,
                message,
                ..
            } = event
            else {
                panic!("expected a failed move for {names:?}: {event:?}");
            };
            assert!(
                completed_locations.is_empty(),
                "{names:?}: {completed_locations:?}"
            );
            assert_eq!(message, super::source_error().message());
            assert_eq!(fs::read(root.join(child))?, b"keep");
            assert!(root.join("links/middle").is_symlink());
            assert!(fs::read_dir(root.join("out"))?.next().is_none());
        }
    }
    Ok(())
}

#[test]
fn destination_traversal_and_source_leaves_have_distinct_link_semantics()
-> Result<(), Box<dyn std::error::Error>> {
    use std::os::unix::fs::symlink;

    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    fs::create_dir(root.join("real"))?;
    fs::create_dir(root.join("links"))?;
    fs::write(root.join("real/child.txt"), b"keep")?;
    symlink("../real", root.join("links/middle"))?;
    symlink("links", root.join("bridge"))?;
    symlink(root.join("bridge/middle"), root.join("top"))?;
    symlink("real", root.join("independent"))?;
    symlink("missing", root.join("dangling"))?;
    let validate = |names: &[&str], destination: &str| {
        let locations: Vec<_> = names
            .iter()
            .map(|name| Location::local(root.join(name)))
            .collect();
        answer(super::validate_sources(
            &capture_sources(&locations),
            &locations,
            Some(&Location::local(root.join(destination))),
            &gio::Cancellable::new(),
        ))
    };
    for source in ["links", "links/middle", "bridge", "top", "real"] {
        assert!(validate(&[source], "top").is_err(), "{source}");
    }
    validate(&["top", "links/middle", "dangling"], "independent")?;
    validate(&["independent", "top/child.txt"], "links")?;
    Ok(())
}

#[test]
fn remote_identity_needs_both_backend_ids() {
    use crate::services::Proof;
    let get = |id: Option<&str>| {
        let info = gio::FileInfo::new();
        info.set_file_type(gio::FileType::Regular);
        info.set_display_name("one");
        info.set_name("one");
        info.set_attribute_string("id::filesystem", "volume");
        if let Some(id) = id {
            info.set_attribute_string("id::file", id);
        }
        super::sources::remote_info(&Location::uri("sftp://host/one"), info)
            .expect("source probe")
            .expected
    };
    let a = get(Some("A"));
    assert_eq!(a.proof(&get(Some("A"))), Proof::Same);
    assert_eq!(a.proof(&get(Some("B"))), Proof::Different);
    assert_eq!(a.proof(&get(None)), Proof::Unproven);
}

#[test]
fn resolved_keys_keep_hard_link_names_and_reject_redirected_parents() {
    use crate::services::Proof;
    use std::os::unix::fs::symlink;
    let root = tempfile::tempdir().expect("temporary source root");
    let root = root.path();
    let alias = root.join("link");
    let first = root.join("first");
    let next = root.join("next");
    fs::create_dir(&first).expect("create source folder");
    fs::create_dir(&next).expect("create source folder");
    fs::write(first.join("one"), "sample").expect("write fixture");
    fs::hard_link(first.join("one"), next.join("one")).expect("create hard link");
    fs::hard_link(first.join("one"), first.join("two")).expect("create hard link");
    symlink("first", &alias).expect("create link");
    symlink("missing", first.join("broken")).expect("create link");
    symlink("loop", root.join("loop")).expect("create link");
    let cancel = gio::Cancellable::new();
    let paths = ["link/one", "link/two", "link/broken", "loop/child"]
        .map(|p| Location::local(root.join(p)));
    let mut batch = answer(super::sources(&paths, &cancel)).into_iter();
    let one = batch
        .next()
        .expect("probe answer")
        .expect("present entry")
        .expected;
    let two = batch
        .next()
        .expect("probe answer")
        .expect("present entry")
        .expected;
    assert_ne!(one.key, two.key);
    let broken = batch
        .next()
        .expect("probe answer")
        .expect("present entry")
        .expected;
    assert!(broken.link && !broken.folder);
    assert!(matches!(
        batch.next(),
        Some(Err(super::SourceError::Unavailable(_)))
    ));
    fs::remove_file(&alias).expect("remove fixture");
    symlink("next", &alias).expect("create link");
    let other = answer(super::sources(&paths[..1], &cancel))
        .pop()
        .expect("source probe")
        .expect("source probe");
    assert_eq!(one.proof(&other.expected), Proof::Different);
    gio::prelude::CancellableExt::cancel(&cancel);
    assert!(
        answer(super::sources(&paths, &cancel))
            .iter()
            .all(|r| matches!(r, Err(super::SourceError::Cancelled)))
    );
}
