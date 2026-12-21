// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn the_barrier_before_deleting_a_moved_source_follows_the_destination_family()
-> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    const FS: &[Op] = &[Op::SyncFs];
    const DIR: &[Op] = &[Op::SyncDir];
    const BOTH: &[Op] = &[Op::SyncDir, Op::SyncFs, Op::SyncDir];
    const FS_DIR: &[Op] = &[Op::SyncFs, Op::SyncDir];
    type Row = (
        &'static str,
        Option<&'static str>,
        Option<(u32, u32, u32)>,
        bool,
        bool,
        bool,
        &'static [Op],
    );
    let rows: [Row; 9] = [
        ("ext4", None, None, false, true, false, FS),
        ("vfat", None, None, false, true, false, BOTH),
        ("ntfs3", None, None, false, true, false, BOTH),
        ("fuseblk", None, None, false, true, true, DIR),
        ("fuseblk", Some("ntfs"), None, false, true, false, BOTH),
        ("cifs", None, None, false, true, true, &[]),
        ("cifs", None, None, false, false, false, &[]),
        ("ext4", None, None, true, true, false, FS_DIR),
        ("ext4", None, Some((5, 4, 0)), false, true, true, FS),
    ];
    for (id, (fs_type, dev, kernel, rem, moving, each_file, barrier)) in (300..).zip(rows) {
        let _k = KernelGuard::set(kernel);
        let root = tempfile::tempdir()?;
        let (src, dst) = make_dirs(root.path())?;
        let folder = src.join("folder");
        fs::create_dir(&folder)?;
        fs::write(folder.join("a.txt"), b"a")?;
        fs::write(folder.join("b.txt"), b"bb")?;
        let _rem = rem.then(|| RemovableFlushGuard::install(&dst, None));
        let dq = FsQuirks::install(
            &dst,
            Quirks {
                mount_type: Some((fs_type, "rw")),
                device_format: dev,
                ..Quirks::default()
            },
        );
        let (_s, at_unlink) = calls_at_first_unlink(&src, dq.reader());
        let (_op, ev) = paste_pumped(request(
            id,
            &dst,
            vec![item(&folder, TransferConflict::FailIfExists)],
            moving,
        ));
        assert_pasted(&ev, fs_type);
        assert_eq!(folder.exists(), !moving);
        assert_eq!(
            ev.iter()
                .any(|e| matches!(e, OperationEvent::FlushingToDevice { .. })),
            !barrier.is_empty()
        );
        let calls = if moving {
            at_unlink.lock().expect("ok").take().ok_or("unlink")?
        } else {
            dq.calls()
        };
        let pos = |op| {
            calls
                .iter()
                .position(|c| c.op == op && c.names.iter().any(|x| x == "a.txt"))
        };
        let s = pos(Op::SyncData);
        assert!(
            s.is_some() == each_file && s.is_none_or(|i| pos(Op::Close).is_some_and(|c| i < c))
        );
        let ops: Vec<Op> = calls
            .iter()
            .map(|c| c.op)
            .filter(|op| matches!(op, Op::SyncFs | Op::SyncDir))
            .collect();
        assert_eq!(ops, barrier, "{fs_type}");
    }
    Ok(())
}

#[test]
fn nested_merge_smb_unreadable_and_lost_writeback_barriers() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let root = tempfile::tempdir()?;
    let (src, dst) = make_dirs(root.path())?;
    fs::create_dir_all(src.join("m/sub"))?;
    fs::create_dir_all(dst.join("m/sub"))?;
    fs::write(src.join("m/sub/new.bin"), b"new")?;
    let outer = FsQuirks::install(&dst, Quirks::ext4());
    let nested = FsQuirks::install(&dst.join("m/sub"), Quirks::ext4());
    let (_s, at_unlink) = calls_at_first_unlink(&src, nested.reader());
    let (_op, ev) = paste_pumped(request(
        360,
        &dst,
        vec![item(&src.join("m"), TransferConflict::Merge)],
        true,
    ));
    assert_pasted(&ev, "merge");
    assert!(
        at_unlink
            .lock()
            .expect("ok")
            .take()
            .expect("ok")
            .iter()
            .any(|c| c.op == Op::SyncFs)
            && outer.calls().iter().any(|c| c.op == Op::SyncFs)
    );

    for (id, trash, want) in [(380, Trash::Supported, 0usize), (381, Trash::Refused, 1)] {
        let root = tempfile::tempdir()?;
        let (src, dst) = make_dirs(root.path())?;
        fs::create_dir(src.join("f"))?;
        fs::write(src.join("f/a.txt"), b"a")?;
        fs::create_dir(dst.join("f"))?;
        fs::write(dst.join("f/old.txt"), b"old")?;
        let _s = FsQuirks::install(&src, Quirks::default());
        let s = FsQuirks::install(
            &dst,
            Quirks {
                mount_type: Some(("cifs", "rw")),
                fs_type: Some(0xFF53_4D42),
                trash,
                ..Quirks::default()
            },
        );
        assert_pasted(
            &run_paste(request(
                id,
                &dst,
                vec![item(&src.join("f"), TransferConflict::ReplaceExisting)],
                false,
            )),
            "smb",
        );
        let calls = s.calls();
        let syncs: Vec<_> = calls
            .iter()
            .enumerate()
            .filter(|(_, c)| c.op == Op::SyncData)
            .map(|(i, _)| i)
            .collect();
        let disp = calls
            .iter()
            .position(|c| c.op == Op::Rename && c.names.first().is_some_and(|n| n == "f"));
        assert!(syncs.len() == want && syncs.iter().all(|i| disp.is_some_and(|d| *i < d)));
    }

    for (id, (fs_type, beneath, moved)) in
        (390..).zip([("ext4", true, true), ("vfat", false, false)])
    {
        let root = tempfile::tempdir()?;
        let (src, mount) = make_dirs(root.path())?;
        let dst = if beneath {
            let d = mount.join("drop");
            fs::create_dir(&d)?;
            d
        } else {
            mount.clone()
        };
        let f = src.join("a.txt");
        fs::write(&f, b"a")?;
        let _s = FsQuirks::install(&src, Quirks::default());
        let _m = FsQuirks::install(
            &mount,
            Quirks {
                mount_type: Some((fs_type, "rw")),
                fail: vec![(Op::OpenDir, ".", 0, Errno::ACCESS)],
                ..Quirks::default()
            },
        );
        let (ev, _) = paste_moves(
            id,
            &dst,
            std::slice::from_ref(&f),
            None,
            &Barriers::default(),
        );
        assert_eq!(f.exists(), !moved);
        if moved {
            assert_pasted(&ev, fs_type);
        } else {
            assert!(
                matches!(terminal_transfer(&ev), Some(OperationEvent::TransferFailed { message, .. }) if message.contains("Could not safely open"))
            );
        }
    }

    let _limits = LimitsGuard::set(NO_LIMITS);
    let root = tempfile::tempdir()?;
    let (src, dst) = make_dirs(root.path())?;
    let paths: Vec<_> = ["a", "b"]
        .iter()
        .map(|n| {
            let p = src.join(n);
            fs::write(&p, n).expect("ok");
            p
        })
        .collect();
    let _s = FsQuirks::install(&src, Quirks::default());
    let loser: Arc<std::sync::Mutex<Option<Racer>>> = Arc::default();
    let l2 = loser.clone();
    let s = FsQuirks::install(
        &dst,
        Quirks {
            tmpfile: Support::Rejected(Errno::OPNOTSUPP),
            after: vec![(
                Op::Rename,
                "*",
                0,
                Box::new(move || {
                    if let Some(f) = &mut *l2.lock().expect("ok") {
                        f();
                    }
                }),
            )],
            ..Quirks::ext4()
        },
    );
    *loser.lock().expect("ok") = Some(Box::new(s.writeback_loser()));
    let (ev, early) = paste_moves(440, &dst, &paths, None, &Barriers::default());
    assert!(
        matches!(terminal_transfer(&ev), Some(OperationEvent::TransferFailed { message, .. }) if message.contains("writes may still be pending"))
    );
    assert!(paths.iter().all(|p| p.exists()) && item_moves(&ev).is_empty() && early.is_empty());
    Ok(())
}

#[test]
fn unreadable_target_dir_on_sync_dir_mount_does_not_climb_to_parent() -> Result<(), Box<dyn Error>>
{
    let _serial = serial()?;
    for (id, fs_type) in (450..).zip(["vfat", "fuseblk"]) {
        let root = tempfile::tempdir()?;
        let (src, mount) = make_dirs(root.path())?;
        let drop = mount.join("drop");
        fs::create_dir(&drop)?;
        let f = src.join("a.txt");
        fs::write(&f, b"a")?;

        let _s = FsQuirks::install(&src, Quirks::default());
        // Only `drop` refuses to open; its parent `mount` stays readable.
        let mq = FsQuirks::install(
            &mount,
            Quirks {
                mount_type: Some((fs_type, "rw")),
                fail: vec![(Op::OpenDir, ".", 0, Errno::ACCESS)],
                ..Quirks::default()
            },
        );
        let (ev, _) = paste_moves(
            id,
            &drop,
            std::slice::from_ref(&f),
            None,
            &Barriers::default(),
        );
        assert!(
            f.exists(),
            "{fs_type}: source must NOT be deleted when target dir `drop` could not be opened for sync_dir"
        );
        assert!(
            matches!(
                terminal_transfer(&ev),
                Some(OperationEvent::TransferFailed { message, .. })
                    if message.contains("Could not safely open")
            ),
            "{fs_type}: expected open failure instead of climbing to parent, got {ev:?}"
        );
        let synced: Vec<std::ffi::OsString> = mq
            .calls()
            .iter()
            .filter(|c| c.op == Op::SyncDir)
            .filter_map(|c| c.names.first().cloned())
            .collect();
        assert!(
            synced.is_empty(),
            "{fs_type}: must not SyncDir parent directory instead of target dir, got {synced:?}"
        );
    }
    Ok(())
}
