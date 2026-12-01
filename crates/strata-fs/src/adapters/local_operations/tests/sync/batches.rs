// SPDX-License-Identifier: MIT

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
    // Failed second barrier deletes nothing in its batch; cancel flushes its pending batch.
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

    // Bulk move copies in parallel unless a disk spins, and keeps a rewritten source.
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

    // Hard-linked folders moved as separate items are all deleted across chunked batches.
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
