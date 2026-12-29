// SPDX-License-Identifier: MIT

use super::super::super::{LeftOut, owed::Deletion};
use super::*;

const FIVE: [&str; 5] = ["a", "b", "c", "d", "e"];

struct BatchClockGuard;
impl Drop for BatchClockGuard {
    fn drop(&mut self) {
        super::super::super::owed::advance_batch_clock_for_test(None);
    }
}

#[test]
fn owed_deletions_close_by_item_byte_and_age_limits() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let _clock = BatchClockGuard;
    let tick = |n: &'static str| -> Before {
        (
            Op::OpenSource,
            n,
            0,
            Box::new(|| {
                super::super::super::owed::advance_batch_clock_for_test(Some(Duration::from_secs(
                    3,
                )))
            }),
        )
    };
    let ns: Vec<String> = FIVE.iter().map(|s| (*s).into()).collect();
    for (id, (row, limits, sizes, ticks, expected)) in (310..).zip([
        (
            "items",
            Limits {
                items: 2,
                ..NO_LIMITS
            },
            [1; 5],
            false,
            vec![
                seen(&[], &["a", "b"], false, 2),
                seen(&["a", "b"], &["a", "b", "c", "d"], false, 4),
                seen(&["a", "b", "c", "d"], &FIVE, true, 5),
            ],
        ),
        (
            "bytes",
            Limits {
                bytes: 10,
                ..NO_LIMITS
            },
            [10, 1, 1, 8, 12],
            false,
            vec![
                seen(&[], &["a"], false, 1),
                seen(&["a"], &["a", "b", "c", "d"], false, 4),
                seen(&["a", "b", "c", "d"], &FIVE, true, 5),
            ],
        ),
        (
            "age",
            Limits {
                age: Duration::from_secs(5),
                ..NO_LIMITS
            },
            [1; 5],
            true,
            vec![
                seen(&[], &["a", "b", "c", "d"], false, 4),
                seen(&["a", "b", "c", "d"], &FIVE, true, 5),
            ],
        ),
    ]) {
        let _l = LimitsGuard::set(limits);
        let root = tempfile::tempdir()?;
        let (src, dst) = make_dirs(root.path())?;
        let paths: Vec<_> = FIVE.iter().map(|n| src.join(n)).collect();
        for (p, sz) in paths.iter().zip(sizes) {
            fs::write(p, vec![b'x'; sz])?;
        }
        let b = Barriers::default();
        let src_before = if ticks {
            vec![tick("b"), tick("d")]
        } else {
            vec![]
        };
        let _s = FsQuirks::install(
            &src,
            Quirks {
                before: src_before,
                ..Quirks::default()
            },
        );
        let _d = FsQuirks::install(
            &dst,
            Quirks {
                before: b.racers(&src, &dst, &ns),
                ..Quirks::ext4()
            },
        );
        let (ev, early) = paste_moves(id, &dst, &paths, None, &b);
        assert_pasted(&ev, row);
        assert_eq!(b.seen(), expected, "{row}");
        assert!(
            paths.iter().all(|p| !p.exists()) && item_moves(&ev).len() == 5 && early.is_empty()
        );
    }
    Ok(())
}

#[test]
fn failed_cancelled_parallel_and_hard_link_batches() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    for cancel in [false, true] {
        let _l = LimitsGuard::set(if cancel {
            NO_LIMITS
        } else {
            Limits {
                items: 2,
                ..NO_LIMITS
            }
        });
        let root = tempfile::tempdir()?;
        let (src, dst) = make_dirs(root.path())?;
        let slice = if cancel { &FIVE[..3] } else { &FIVE[..] };
        let ns: Vec<String> = slice.iter().map(|s| (*s).into()).collect();
        let paths: Vec<_> = slice.iter().map(|n| src.join(n)).collect();
        for p in &paths {
            fs::write(p, b"x")?;
        }
        let b = Barriers::default();
        let _s = FsQuirks::install(&src, Quirks::default());
        let fail = if cancel {
            vec![]
        } else {
            vec![(Op::SyncFs, "*", 1, Errno::IO)]
        };
        let _d = FsQuirks::install(
            &dst,
            Quirks {
                before: b.racers(&src, &dst, &ns),
                fail,
                ..Quirks::ext4()
            },
        );
        let (ev, early) = paste_moves(320, &dst, &paths, cancel.then_some(2), &b);
        assert!(!paths[0].exists() && !paths[1].exists() && paths[2].exists() && early.is_empty());
        if cancel {
            assert!(
                matches!(terminal_transfer(&ev), Some(OperationEvent::Cancelled { result, .. })
                if result.completed.len() == 2 && result.failed.is_empty() && result.not_attempted == [Location::local(&paths[2])])
            );
            assert_eq!(b.seen(), [seen(&[], &["a", "b"], true, 2)]);
        } else {
            assert!(
                matches!(terminal_transfer(&ev), Some(OperationEvent::TransferFailed { completed_locations, message, .. })
                if completed_locations == &[Location::local(&paths[0]), Location::local(&paths[1])] && message.contains("writes may still be pending"))
            );
            assert!(b.seen().len() == 2 && item_moves(&ev).len() == 2);
        }
    }

    {
        let _l = LimitsGuard::set(Limits {
            items: 12,
            ..NO_LIMITS
        });
        for spins in [false, true] {
            let root = tempfile::tempdir()?;
            let (src, dst) = make_dirs(root.path())?;
            let paths: Vec<_> = (0..12)
                .map(|i| {
                    let p = src.join(format!("f{i:02}.txt"));
                    fs::write(&p, b"x").expect("ok");
                    p
                })
                .collect();
            let (st, par) = (
                Arc::new(AtomicUsize::new(0)),
                Arc::new(AtomicBool::new(false)),
            );
            let wait = Duration::from_millis(if spins { 150 } else { 3000 });
            let opens: Vec<Before> = (0..12)
                .map(|i| {
                    let (st, par) = (st.clone(), par.clone());
                    (
                        Op::OpenSource,
                        "*",
                        0,
                        Box::new(move || {
                            st.fetch_add(1, Ordering::SeqCst);
                            if i == 0 {
                                let t0 = Instant::now();
                                while st.load(Ordering::SeqCst) < 2 && t0.elapsed() < wait {
                                    thread::sleep(Duration::from_millis(5));
                                }
                                par.store(st.load(Ordering::SeqCst) >= 2, Ordering::SeqCst);
                            }
                        }) as Racer,
                    )
                })
                .collect();
            let changed = paths[3].clone();
            let rw = changed.clone();
            let _s = FsQuirks::install(
                &src,
                Quirks {
                    before: opens,
                    rotational: Some(spins),
                    ..Quirks::default()
                },
            );
            let _d = FsQuirks::install(
                &dst,
                Quirks {
                    before: vec![(
                        Op::SyncFs,
                        "*",
                        0,
                        Box::new(move || fs::write(&rw, b"rewritten").expect("ok")),
                    )],
                    rotational: Some(false),
                    ..Quirks::ext4()
                },
            );
            let (ev, _) = paste_moves(340, &dst, &paths, None, &Barriers::default());
            assert_pasted(&ev, "spinning");
            assert_eq!(
                par.load(Ordering::SeqCst),
                !spins && thread::available_parallelism().map_or(1, usize::from) > 1
            );
            assert!(paths.iter().all(|p| p.exists() == (*p == changed)));
            assert_eq!(
                kept_items(&ev),
                [KeptItem {
                    location: Location::local(&changed),
                    cause: KeptCause::Changed
                }]
            );
        }
    }

    let _l = LimitsGuard::set(Limits {
        items: 1,
        ..NO_LIMITS
    });
    let root = tempfile::tempdir()?;
    let (src, dst) = make_dirs(root.path())?;
    let paths: Vec<_> = ["a", "b", "c"]
        .iter()
        .map(|n| {
            let d = src.join(n);
            fs::create_dir(&d).expect("ok");
            d
        })
        .collect();
    fs::write(paths[0].join("f1"), "f1")?;
    for p in &paths[1..] {
        fs::hard_link(paths[0].join("f1"), p.join("f1"))?;
    }
    let _v = separate_volumes(&src, &dst);
    let (ev, _) = paste_moves(350, &dst, &paths, None, &Barriers::default());
    assert!(
        kept_items(&ev).is_empty()
            && fs::read_dir(&src)?.count() == 0
            && item_moves(&ev).len() == 3
    );
    Ok(())
}

fn run_two_dir_undo_move(
    id: u64,
    src: &Path,
    dst: &Path,
) -> Result<(PathBuf, PathBuf, Vec<OperationEvent>), Box<dyn Error>> {
    let (dir_a, dir_b) = (dst.join("dir_a"), dst.join("dir_b"));
    fs::create_dir(&dir_a)?;
    fs::create_dir(&dir_b)?;
    let (src_a, src_b) = (src.join("a.txt"), src.join("b.txt"));
    fs::write(&src_a, b"alpha")?;
    fs::write(&src_b, b"beta")?;

    let req = UndoMoveRequest {
        id: OperationRequestId(id),
        items: vec![
            UndoMoveItem {
                record: MoveRecord {
                    original: Location::local(dir_a.join("a.txt")),
                    current: Location::local(&src_a),
                    renamed: vec![],
                    replaced: None,
                },
                conflict: TransferConflict::FailIfExists,
            },
            UndoMoveItem {
                record: MoveRecord {
                    original: Location::local(dir_b.join("b.txt")),
                    current: Location::local(&src_b),
                    renamed: vec![],
                    replaced: None,
                },
                conflict: TransferConflict::FailIfExists,
            },
        ],
        cleanup_locations: vec![],
        names: NameMode::Keep,
    };
    let ev = Rc::new(RefCell::new(Vec::new()));
    let em = ev.clone();
    let _op = LocalOperationProvider.undo_move(req, Rc::new(move |e| em.borrow_mut().push(e)));
    pump_until_transfer(&ev);
    Ok((src_a, src_b, ev.take()))
}

fn synced_dir_names(calls: &[Call]) -> Vec<std::ffi::OsString> {
    calls
        .iter()
        .filter(|c| c.op == Op::SyncDir)
        .filter_map(|c| c.names.first().cloned())
        .collect()
}

fn assert_both_dirs_synced_before_unlink(
    id: u64,
    fs_type: &'static str,
) -> Result<(), Box<dyn Error>> {
    let root = tempfile::tempdir()?;
    let (src, dst) = make_dirs(root.path())?;
    let dq = FsQuirks::install(
        &dst,
        Quirks {
            mount_type: Some((fs_type, "rw")),
            ..Quirks::default()
        },
    );
    let (_sq, at_unlink) = calls_at_first_unlink(&src, dq.reader());
    let (src_a, src_b, ev) = run_two_dir_undo_move(id, &src, &dst)?;
    assert_pasted(&ev, fs_type);

    let before_unlink = at_unlink
        .lock()
        .expect("ok")
        .take()
        .ok_or("expected source unlink")?;
    let synced_dirs = synced_dir_names(&before_unlink);
    assert!(
        synced_dirs.iter().any(|n| n == "dir_a") && synced_dirs.iter().any(|n| n == "dir_b"),
        "{fs_type}: both dir_a and dir_b must be fsync'd before unlinking sources, got {synced_dirs:?}"
    );
    assert!(!src_a.exists() && !src_b.exists());
    Ok(())
}

fn assert_second_dir_sync_error_keeps_sources(
    id: u64,
    fs_type: &'static str,
) -> Result<(), Box<dyn Error>> {
    let root = tempfile::tempdir()?;
    let (src, dst) = make_dirs(root.path())?;
    let _sq = FsQuirks::install(&src, Quirks::default());
    let _dq = FsQuirks::install(
        &dst,
        Quirks {
            mount_type: Some((fs_type, "rw")),
            fail: vec![(Op::SyncDir, "dir_b", 0, Errno::IO)],
            ..Quirks::default()
        },
    );
    let (src_a, src_b, ev) = run_two_dir_undo_move(id, &src, &dst)?;
    assert!(
        matches!(
            terminal_transfer(&ev),
            Some(OperationEvent::TransferFailed { .. })
        ),
        "{fs_type}: SyncDir failure on dir_b must fail the batch, got {ev:?}"
    );
    assert!(
        src_a.exists() && src_b.exists(),
        "{fs_type}: sources must NOT be deleted when dir_b SyncDir fails"
    );
    Ok(())
}

#[test]
fn sync_dir_batches_flush_every_target_directory_before_deleting_sources()
-> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let _l = LimitsGuard::set(NO_LIMITS);
    for (id, fs_type) in (370..).zip(["vfat", "fuseblk"]) {
        assert_both_dirs_synced_before_unlink(id, fs_type)?;
        assert_second_dir_sync_error_keeps_sources(id + 100, fs_type)?;
    }
    Ok(())
}

fn copied_by_gio(path: &Path) -> Result<Deletion, glib::Error> {
    let source = gio::File::for_path(path);
    let info = source.query_info(
        "standard::type,standard::size,time::modified",
        gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS,
        gio::Cancellable::NONE,
    )?;
    let left = LeftOut::of_move();
    left.note_read(&source, &info);
    Ok(Deletion::Source(source, left.copied_sources()))
}

fn run_nested_sync_dir_failure_case(fs_type: &'static str) -> Result<(), Box<dyn Error>> {
    use super::super::super::{
        copy_engine,
        owed::{Done, Owed, Settling, Source},
        progress::TransferProgressTracker,
    };

    let root = tempfile::tempdir()?;
    let (src, dst) = make_dirs(root.path())?;
    let nested_mount = root.path().join("nested_mount");
    let (sub_a, sub_b) = (nested_mount.join("sub_a"), nested_mount.join("sub_b"));
    fs::create_dir_all(&sub_a)?;
    fs::create_dir_all(&sub_b)?;
    let (src_a, src_b) = (src.join("a.txt"), src.join("b.txt"));
    fs::write(&src_a, b"a")?;
    fs::write(&src_b, b"b")?;

    let _sq = FsQuirks::install(&src, Quirks::default());
    let _dq = FsQuirks::install(&dst, Quirks::ext4());
    let nq = FsQuirks::install(
        &nested_mount,
        Quirks {
            mount_type: Some((fs_type, "rw")),
            fail: vec![(Op::SyncDir, "sub_b", 0, Errno::IO)],
            ..Quirks::default()
        },
    );

    let emit: Rc<dyn Fn(OperationEvent)> = Rc::new(|_| {});
    let progress =
        TransferProgressTracker::new(OperationRequestId(490), Some(2), Some(2), emit.clone());
    let sources = vec![
        Source {
            location: Location::local(&src_a),
            merged: false,
        },
        Source {
            location: Location::local(&src_b),
            merged: false,
        },
    ];

    let mut settling = Settling::new(OperationRequestId(490), (sources, true), emit, progress);
    glib::MainContext::default().block_on(async {
        for (index, (src_file, sub_dir, last)) in [(&src_a, &sub_a, false), (&src_b, &sub_b, true)]
            .into_iter()
            .enumerate()
        {
            let mut owed = Owed::default();
            owed.barrier = Some(
                copy_engine::barrier(dst.clone())
                    .await
                    .expect("top barrier"),
            );
            owed.nested = vec![
                copy_engine::barrier(sub_dir.clone())
                    .await
                    .expect("nested barrier"),
            ];
            owed.owe(copied_by_gio(src_file).expect("source"));
            let done = Done {
                index,
                moved_to: None,
            };
            settling.owe(done, owed, 1, last).await;
        }
        settling.finish().await;
    });

    let synced_dirs = synced_dir_names(&nq.calls());
    assert!(
        synced_dirs.iter().any(|n| n == "sub_b"),
        "{fs_type}: nested barrier for sub_b must be fsync'd, got {synced_dirs:?}"
    );
    assert!(
        settling.failure().is_some(),
        "{fs_type}: SyncDir failure on nested sub_b must fail settling"
    );
    assert!(
        src_a.exists() && src_b.exists(),
        "{fs_type}: sources must NOT be deleted when nested sub_b SyncDir fails"
    );
    Ok(())
}

#[test]
fn sync_dir_nested_barriers_flush_every_nested_directory_before_deleting_sources()
-> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let _l = LimitsGuard::set(NO_LIMITS);
    for fs_type in ["vfat", "fuseblk"] {
        run_nested_sync_dir_failure_case(fs_type)?;
    }
    Ok(())
}
