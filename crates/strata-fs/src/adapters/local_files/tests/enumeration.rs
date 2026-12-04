// SPDX-License-Identifier: MIT

use std::os::unix::{ffi::OsStrExt, fs::symlink};

use super::*;
use crate::adapters::{FsOp, FsQuirks, Quirks};
use rustix::io::Errno;

#[test]
fn native_enumeration_names_symlinks_budgets_hidden_safety_and_fences() -> Result<(), Box<dyn Error>>
{
    // Non-UTF-8 native names, symlinks, upfront vs streaming metadata, and .hidden entries in one directory.
    let dir = tempfile::tempdir()?;
    let raw_name = OsString::from_vec(b"bad\xffname.txt".to_vec());
    let raw_path = dir.path().join(&raw_name);
    fs::write(&raw_path, b"fixture")?;
    fs::create_dir(dir.path().join("directory"))?;
    let plain = dir.path().join("file");
    fs::write(&plain, b"content")?;
    fs::set_permissions(&plain, fs::Permissions::from_mode(0o640))?;
    fs::write(dir.path().join(".dot"), b"c")?;
    fs::write(dir.path().join("listed.txt"), b"c")?;
    fs::write(dir.path().join(".hidden"), b"listed.txt\n")?;
    for (target, link) in [("directory", "dl"), ("file", "fl"), ("missing", "bl")] {
        symlink(target, dir.path().join(link))?;
    }

    let with_meta = batched_entries(&run_enumerate(DirectoryRequest {
        include_metadata: true,
        ..directory_request(Location::local(dir.path()))
    }));
    let streaming = batched_entries(&run_enumerate(directory_request(Location::local(
        dir.path(),
    ))));
    fn find<'a>(list: &'a [FileEntry], n: &OsStr) -> &'a FileEntry {
        list.iter().find(|e| e.native_name == n).expect("entry")
    }
    let listed = find(&with_meta, &raw_name);
    let queried = {
        let _s = serial();
        glib::MainContext::default()
            .block_on(query_file_entry(Location::local(&raw_path)))
            .expect("q")
    };
    assert!(
        listed.native_name.as_bytes() == raw_name.as_bytes()
            && listed.display_name == "bad\u{fffd}name.txt"
            && queried.display_name == "bad\u{fffd}name.txt"
    );
    assert_eq!(
        ["dl", "fl", "bl"].map(|n| find(&with_meta, OsStr::new(n)).kind),
        [
            EntryKind::DirectorySymbolicLink,
            EntryKind::FileSymbolicLink,
            EntryKind::SymbolicLink
        ]
    );
    let (fm, sf) = (
        find(&with_meta, OsStr::new("file")),
        find(&streaming, OsStr::new("file")),
    );
    assert!(
        fm.size == MetadataValue::Known(7)
            && fm.mode == MetadataValue::Known(0o100640)
            && sf.size == MetadataValue::Unknown
    );
    assert_eq!(
        ["file", ".dot", "listed.txt"].map(|n| find(&with_meta, OsStr::new(n)).is_hidden),
        [false, true, true]
    );

    // Entry & time budget truncation.
    for (max, budget, trunc, count) in [
        (3, Duration::from_secs(10), true, 3),
        (usize::MAX, Duration::from_nanos(1), true, 0),
    ] {
        let ev = run_enumerate(DirectoryRequest {
            batch_size: 2,
            max_entries: max,
            time_budget: budget,
            ..directory_request(Location::local(dir.path()))
        });
        assert_eq!(finished_flags(&ev).map(|f| f.0), Some(trunc));
        if budget > Duration::from_nanos(1) {
            assert_eq!(batched_entries(&ev).len(), count);
        }
    }

    // Hostile FIFO/symlink .hidden safety + missing/pre-cancelled errors.
    let hostile = tempfile::tempdir()?;
    let hfile = hostile.path().join(".hidden");
    rustix::fs::mkfifoat(
        rustix::fs::CWD,
        &hfile,
        rustix::fs::Mode::from_bits_truncate(0o600),
    )?;
    assert!(native_hidden_names(hostile.path()).is_empty());
    fs::remove_file(&hfile)?;
    fs::write(hostile.path().join("target"), b"secret\n")?;
    symlink(hostile.path().join("target"), &hfile)?;
    assert!(native_hidden_names(hostile.path()).is_empty());

    assert!(matches!(
        run_enumerate(directory_request(Location::local(
            dir.path().join("missing")
        )))
        .as_slice(),
        [DirectoryEvent::Failed { .. }]
    ));
    let cancel = gio::Cancellable::new();
    cancel.cancel();
    assert!(matches!(
        scan_native_directory(
            dir.path(),
            &directory_request(Location::local(dir.path())),
            &cancel,
            Instant::now() + Duration::from_secs(10),
            &Progress::unlaned(),
            oneshot::channel().0
        ),
        NativeEnumeration::Cancelled
    ));

    // FsQuirks seam: chunked listing, mid-listing IO error, and folder_stamp permission error.
    for (quirks, listed, chunks, failure) in [
        (
            Quirks {
                listing_chunk: Some(1),
                ..Quirks::default()
            },
            3,
            4,
            None,
        ),
        (
            Quirks {
                fail: vec![(FsOp::ListChunks, "*", 1, Errno::IO)],
                listing_chunk: Some(1),
                ..Quirks::default()
            },
            0,
            2,
            Some("A device input/output error occurred"),
        ),
        (
            Quirks {
                fail: vec![(FsOp::FolderStamp, "*", 0, Errno::ACCESS)],
                ..Quirks::default()
            },
            0,
            0,
            Some("Permission denied"),
        ),
    ] {
        let r = tempfile::tempdir()?;
        for n in ["a", "b", "c"] {
            fs::write(r.path().join(n), b"c")?;
        }
        let sc = FsQuirks::install(r.path(), quirks);
        let ev = run_enumerate(directory_request(Location::local(r.path())));
        assert_eq!(batched_entries(&ev).len(), listed);
        assert_eq!(sc.count(FsOp::ListChunks), chunks);
        assert_eq!(failure_message(&ev), failure);
    }

    // Operation fences skip background loads, numbered_names_in, identity lookup, and stop in-flight relists.
    let root = tempfile::tempdir()?;
    let folder = root.path().join("folder");
    fs::create_dir(&folder)?;
    fs::write(folder.join("#1234"), b"")?;
    let id = folder_identity(&folder)?;
    let activity = file_activity::begin(file_activity::OperationScope::default());
    let bg = DirectoryRequest {
        background: true,
        ..directory_request(Location::local(&folder))
    };
    let check_all = || {
        (
            numbered_names_in(&folder).is_ok_and(|ns| ns.contains(OsStr::new("#1234"))),
            native_entry_with_identity(
                root.path(),
                id,
                &MountTable::parse(b""),
                &Progress::unlaned(),
            )
            .as_ref()
                == Some(&folder),
            batched_entries(&run_enumerate(bg.clone())).len() == 1,
        )
    };
    assert_eq!(check_all(), (true, true, true));
    let fence = activity.fence([root.path().to_owned()]);
    assert_eq!(check_all(), (false, false, false));
    drop(fence);

    let _serial = serial();
    let gate = Gate::default();
    let _sc = FsQuirks::install(
        &folder,
        Quirks {
            before: vec![(FsOp::ListChunks, "*", 0, gate.racer())],
            ..Quirks::default()
        },
    );
    let ev = Events::default();
    let _load = LocalFileSource.enumerate(bg, recorder(&ev));
    drain_until(|| gate.reached());
    let fence = activity.fence([folder]);
    fence.stop_reads();
    gate.release();
    drain_until(|| outcome_of(&ev, 1).is_some());
    assert_eq!(
        outcome_of(&ev, 1),
        Some(Err(file_activity::HELD_FOR_OPERATION.to_owned()))
    );
    Ok(())
}
