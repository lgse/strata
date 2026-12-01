// SPDX-License-Identifier: MIT

use super::*;

fn dirs(second: &str) -> io::Result<(tempfile::TempDir, PathBuf, PathBuf)> {
    let root = tempfile::tempdir()?;
    let (a, b) = (root.path().join("origin"), root.path().join(second));
    fs::create_dir_all(&a)?;
    fs::create_dir_all(&b)?;
    Ok((root, a, b))
}

#[test]
fn undo_move_returns_handles_conflicts_and_flushes_cross_volume() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let (root, origin, archive) = dirs("archive")?;
    let _s = FsQuirks::install(root.path(), Quirks::vboxsf());
    let (first, second, blocked) = (
        archive.join("notes.txt"),
        archive.join("report.txt"),
        origin.join("report.txt"),
    );
    fs::write(&first, b"first")?;
    fs::write(&second, b"second")?;
    fs::write(&blocked, b"newer")?;
    let ino = inode(&first);
    let ev = undo_move(undo_request(
        41,
        vec![
            fail_if_exists(record(&origin.join("notes.txt"), &first)),
            fail_if_exists(record(&blocked, &second)),
        ],
    ));
    assert_eq!(completed_before_failing(&ev), [Location::local(&first)]);
    assert!(inode(&origin.join("notes.txt")) == ino && fs::read(&blocked)? == b"newer");
    let replace = UndoMoveItem {
        record: record(&blocked, &second),
        conflict: TransferConflict::ReplaceExisting,
    };
    assert_pasted(&undo_move(undo_request(42, vec![replace])), "replace");
    assert!(!second.exists() && fs::read(&blocked)? == b"second");
    drop(_s);

    let (_r, origin, archive) = dirs("archive")?;
    let pairs = ["a.txt", "b.txt"].map(|n| (origin.join(n), archive.join(n)));
    for (_, c) in &pairs {
        fs::write(c, b"c")?;
    }
    let during = Arc::new(std::sync::Mutex::new(Vec::new()));
    let cur: Vec<_> = pairs.iter().map(|(_, c)| c.clone()).collect();
    let (rec, watched) = (during.clone(), cur.clone());
    let _a = FsQuirks::install(&archive, Quirks::default());
    let _o = FsQuirks::install(
        &origin,
        Quirks {
            before: vec![(
                Op::SyncFs,
                "*",
                0,
                Box::new(move || {
                    rec.lock()
                        .expect("ok")
                        .push(watched.iter().all(|p| p.exists()))
                }),
            )],
            fail: vec![(Op::SyncFs, "*", 0, Errno::IO)],
            ..Quirks::ext4()
        },
    );
    let ev = undo_move(undo_request(
        98,
        pairs
            .iter()
            .map(|(o, c)| fail_if_exists(record(o, c)))
            .collect(),
    ));
    assert!(*during.lock().expect("ok") == [true] && cur.iter().all(|c| c.exists()));
    assert!(
        matches!(terminal_transfer(&ev), Some(OperationEvent::TransferFailed { message, .. }) if message.contains("writes may still be pending"))
    );

    let started = SystemTime::now();
    let run = |preset: Preset| -> Result<Vec<usize>, Box<dyn Error>> {
        let _clock = ClockGuard::set(started);
        let (_r, origin, share) = dirs("share")?;
        fs::create_dir_all(origin.join("p/sub"))?;
        fs::write(origin.join("n.txt"), b"n")?;
        fs::write(origin.join("p/sub/b.txt"), b"b")?;
        std::os::unix::fs::symlink("elsewhere", origin.join("p/link"))?;
        let s = FsQuirks::install(&share, preset());
        let ns = ["n.txt", "p"];
        for n in ns {
            paste1(
                &share,
                &origin.join(n),
                TransferConflict::FailIfExists,
                true,
            );
        }
        land_deferred_closes(&share)?;
        s.clear_calls();
        let ev = undo_move(undo_request(
            1594,
            ns.map(|n| fail_if_exists(record(&origin.join(n), &share.join(n))))
                .into(),
        ));
        assert_pasted(&ev, "share");
        assert!(followed_report(&ev).kept.is_empty() && names(&share)?.is_empty());
        let calls = s.calls();
        Ok(["n.txt", "b.txt", "link"]
            .iter()
            .map(|n| {
                calls
                    .iter()
                    .filter(|c| c.op == Op::Stat && c.forced && c.names.iter().any(|x| x == n))
                    .count()
            })
            .collect())
    };
    let on_ext4 = run(Quirks::ext4)?;
    assert_eq!(
        run(Quirks::cifs_posix)?,
        on_ext4.iter().map(|c| c + 1).collect::<Vec<_>>()
    );

    let (_r, orig, moved) = dirs("moved")?;
    let ns = ["big.bin", "next.bin"];
    for n in ns {
        fs::write(moved.join(n), vec![0x5a; 64 * 1024])?;
    }
    let cancel = CancelFromMain::default();
    let _m = FsQuirks::install(&moved, Quirks::default());
    let _o = FsQuirks::install(
        &orig,
        Quirks {
            before: vec![
                (Op::CopyRange, "*", 0, cancel.racer()),
                (Op::Write, "*", 0, cancel.racer()),
            ],
            reflink: Support::Rejected(Errno::OPNOTSUPP),
            ..Quirks::default()
        },
    );
    let items = ns
        .map(|n| fail_if_exists(record(&orig.join(n), &moved.join(n))))
        .into();
    let ev = drive_cancelled_undo(undo_request(1615, items), cancel);
    assert_eq!(
        cancelled_outcome(&ev),
        (
            vec![],
            vec![],
            ns.map(|n| Location::local(moved.join(n))).to_vec()
        )
    );
    assert!(
        fs::read_dir(&orig)?.count() == 0
            && ns
                .iter()
                .all(|n| fs::read(moved.join(n)).unwrap_or_default().len() == 64 * 1024)
    );
    Ok(())
}

#[test]
fn undoing_a_grouping_reports_the_trashed_group_folder() {
    crate::test_support::isolated_test(
        "adapters::local_operations::tests::undo::moves::undoing_a_grouping_reports_the_trashed_group_folder",
        || {
            let root = tempfile::tempdir().expect("root");
            let group = root.path().join("group");
            fs::create_dir(&group).expect("g");
            fs::write(group.join("r.txt"), b"c").expect("f");
            let id = numbers_at(&group);
            let item = fail_if_exists(record(&root.path().join("r.txt"), &group.join("r.txt")));
            let ev = undo_move(UndoMoveRequest {
                cleanup_locations: vec![Location::local(&group)],
                ..undo_request(42, vec![item])
            });
            assert_pasted(&ev, "group trash");
            assert!(!group.exists() && trashed_items(&ev) == [(Location::local(&group), id)]);
        },
    );
}

#[test]
fn undoing_a_grouping_without_trash_removes_only_an_empty_group_folder()
-> Result<(), Box<dyn Error>> {
    const NAME: &str = "adapters::local_operations::tests::undo::undoing_a_grouping_without_trash_removes_only_an_empty_group_folder";
    let _serial = serial()?;
    let Some((_h, vol)) = crate::test_support::distinct_device_dirs(NAME) else {
        return Ok(());
    };
    for arrived in [false, true] {
        let root = tempfile::TempDir::new_in(vol.path())?;
        let group = root.path().join("group");
        fs::create_dir(&group)?;
        fs::write(group.join("r.txt"), b"c")?;
        if arrived {
            fs::write(group.join("arrived.txt"), b"new")?;
        }
        let item = fail_if_exists(record(&root.path().join("r.txt"), &group.join("r.txt")));
        let ev = undo_move(UndoMoveRequest {
            cleanup_locations: vec![Location::local(&group)],
            ..undo_request(43, vec![item])
        });
        assert_pasted(&ev, "group no trash");
        assert!(
            trashed_items(&ev).is_empty()
                && fs::read(root.path().join("r.txt"))? == b"c"
                && group.exists() == arrived
        );
    }
    Ok(())
}
