// SPDX-License-Identifier: MIT

use super::*;
use crate::services::{RenameCause, RenamedItem};

fn cancels(c: &gio::Cancellable) -> Racer {
    let c = c.clone();
    Box::new(move || c.cancel())
}

fn locs(paths: &[&Path]) -> Vec<Location> {
    paths.iter().map(Location::local).collect()
}

#[test]
fn merge_undo_cancellation_accounting_and_path_checks() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    // 1. Pre-cancelled undo reports everything as not_attempted.
    let root = tempfile::tempdir()?;
    let target = root.path().join("target");
    write_files(&target, &[("shared.txt", "in"), ("incoming.txt", "new")])?;
    let (sh, inc) = (target.join("shared.txt"), target.join("incoming.txt"));
    let c = gio::Cancellable::new();
    c.cancel();
    let ev = undo_merge(
        93,
        (locs(&[&inc]), locs(&[&sh]), HashMap::new()),
        c,
        no_staged(),
    );
    let [done, _, skip] = cancel_outcome(&ev, "pre");
    assert!(done.is_empty() && skip == locs(&[&sh, &inc]));
    assert_files(
        &target,
        &[("shared.txt", "in"), ("incoming.txt", "new")],
        "pre",
    )?;

    // 2. Cut-off during Trash/compare vs delete; kept item counts as failed when later cut off; unreadable URI not counted undone.
    for (row, check) in [("Trash", None), ("compare", Some(1)), ("delete", Some(2))] {
        let root = tempfile::tempdir()?;
        let [a, b] = ["first.txt", "second.txt"].map(|n| root.path().join(n));
        for p in [&a, &b] {
            fs::write(p, b"merged")?;
        }
        let placed = placed_now(&[&a, &b]);
        let c = gio::Cancellable::new();
        let q = match check {
            None => Quirks {
                before: vec![(Op::Trash, "first.txt", 0, cancels(&c))],
                ..qd()
            },
            Some(n) => without_trash(Quirks {
                after: vec![(Op::Stat, "first.txt", n, cancels(&c))],
                ..qd()
            }),
        };
        let _s = fq_at(root.path(), q);
        let ev = undo_merge(1615, (locs(&[&a, &b]), vec![], placed), c, no_staged());
        let [done, fail, skip] = cancel_outcome(&ev, row);
        assert!(done.is_empty() && fs::read(&b)? == b"merged");
        if row == "delete" {
            assert!(!a.exists() && (fail, skip) == (locs(&[&a]), locs(&[&b])));
        } else {
            assert!(fail.is_empty() && skip == locs(&[&a, &b]) && fs::read(&a)? == b"merged");
        }
    }

    let root = tempfile::tempdir()?;
    let [a, b] = ["first.txt", "second.txt"].map(|n| root.path().join(n));
    for p in [&a, &b] {
        fs::write(p, b"merged")?;
    }
    let bad = Location::uri("strata-test-no-backend:///odd.txt");
    let _s = fq_at(root.path(), without_trash(qd()));
    let ev = undo_merge_cancelling(
        1615,
        (
            vec![loc(&a), bad.clone(), loc(&b)],
            vec![],
            placed_now(&[&a, &b]),
        ),
        (gio::Cancellable::new(), no_staged()),
        |e| matches!(e, OperationEvent::DeleteProgress { completed: 2, .. }),
    );
    assert!(
        cancel_outcome(&ev, "bad") == [locs(&[&a]), vec![bad], locs(&[&b])]
            && !a.exists()
            && fs::read(&b)? == b"merged"
    );

    // 3. Cancel during restore of an original (with incoming & stuck unlink).
    for (incoming, stuck) in [(true, false), (false, true)] {
        let root = tempfile::tempdir()?;
        let [a, b] = ["first.bin", "second.bin"].map(|n| root.path().join(n));
        let orig = vec![0x5a; 4 * 1024 * 1024];
        fs::write(&a, b"in")?;
        if incoming {
            fs::write(&b, b"in")?;
        }
        let c = gio::Cancellable::new();
        let mut q = Quirks {
            before: vec![
                (Op::CopyRange, "second.bin", 0, cancels(&c)),
                (Op::Write, "second.bin", 0, cancels(&c)),
            ],
            reflink: Support::Rejected(Errno::OPNOTSUPP),
            ..Quirks::without_placement()
        };
        if stuck {
            q = q_fail(q, Op::Unlink, "second.bin", 0, Errno::IO);
        }
        let _s = fq_at(root.path(), q);
        let ev = undo_merge(
            1615,
            (vec![], locs(&[&a, &b]), placed_now(&[&a, &b])),
            c,
            staged_map(
                root.path(),
                &[("first.bin", &a, b"first orig"), ("second.bin", &b, &orig)],
            )?,
        );
        assert!(
            cancel_outcome(&ev, "restore") == [locs(&[&a]), locs(&[&b]), vec![]]
                && fs::read(&a)? == b"first orig"
                && fs::symlink_metadata(&b).is_ok() == stuck
        );
        assert_eq!(
            fs::read(trash_in(root.path()).join("files/second.bin"))?,
            orig
        );
    }

    // 4. Restores only over a path it checked (failed URI check, cancelled check, missing target).
    for case in ["failed", "cancelled", "missing"] {
        let root = tempfile::tempdir()?;
        let [a, b] = ["first.txt", "second.txt"].map(|n| root.path().join(n));
        fs::write(&a, b"merged")?;
        if case == "cancelled" {
            fs::write(&b, b"merged")?;
        }
        let target = if case == "failed" {
            Location::uri("strata-test-no-backend:///second.txt")
        } else {
            loc(&b)
        };
        let entries = RefCell::new(HashMap::from([
            (
                loc(&a),
                staged_trash_fixture(root.path(), "first.txt", &a, b"first")?,
            ),
            (
                target.clone(),
                staged_trash_fixture(root.path(), "second.txt", &b, b"second")?,
            ),
        ]));
        let lookup: StagedOriginalLookup = Rc::new(move |loc, _| {
            let e = entries.borrow_mut().remove(&loc);
            Box::pin(async move { e.ok_or_else(|| io_error("not staged")) })
        });
        let cancelling = case == "cancelled";
        let ev = undo_merge_cancelling(
            1615,
            (vec![], vec![loc(&a), target], placed_now(&[&a])),
            (gio::Cancellable::new(), lookup),
            move |e| {
                cancelling && matches!(e, OperationEvent::RestoreProgress { completed: 1, .. })
            },
        );
        assert_eq!(fs::read(&a)?, b"first");
        let staged_b = fs::read(trash_in(root.path()).join("files/second.txt"));
        match (case, ev.last()) {
            ("failed", Some(OperationEvent::CompletedWithErrors { .. })) => {
                assert!(staged_b? == b"second" && fs::symlink_metadata(&b).is_err())
            }
            ("cancelled", Some(OperationEvent::Cancelled { result, .. })) => {
                assert!(
                    [&result.completed, &result.failed, &result.not_attempted]
                        == [&locs(&[&a]), &vec![], &locs(&[&b])]
                );
                assert!(staged_b? == b"second" && fs::read(&b)? == b"merged");
            }
            ("missing", Some(OperationEvent::Restored { .. })) => {
                assert!(fs::read(&b)? == b"second" && staged_b.is_err())
            }
            other => panic!("{other:?}"),
        }
    }
    Ok(())
}

#[test]
fn merge_paste_cancellation_and_no_trash_rollback() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let run_merge_cancel = |id, dst: &Path, src: &Path, mv, cancel: &CancelFromMain| {
        let req = paste_req(id, dst, vec![paste_item(src, TC::Merge)], mv);
        let events = Rc::new(RefCell::new(Vec::new()));
        let em = events.clone();
        let mut op =
            Some(LocalOperationProvider.paste(req, Rc::new(move |e| em.borrow_mut().push(e))));
        let (ctx, deadline) = (
            glib::MainContext::default(),
            Instant::now() + Duration::from_secs(20),
        );
        while !events.borrow().iter().any(transfer_settled) {
            assert!(Instant::now() < deadline);
            cancel.serve(|| drop(op.take()));
            ctx.iteration(false);
            thread::sleep(Duration::from_millis(1));
        }
        events.take()
    };

    // 1. Mid-copy cancel counts merged folder as failed and preserves existing target.
    let (_r, sources, dst) = dirs()?;
    fs::create_dir_all(sources.join("run"))?;
    write_files(&dst, &[("run/old.txt", "old")])?;
    fs::write(sources.join("run/big.bin"), vec![0x5a; 4 * 1024 * 1024])?;
    let cancel = CancelFromMain::default();
    let _m = fq_pair(
        &sources,
        qd(),
        &dst,
        Quirks {
            before: vec![
                (Op::CopyRange, "*", 0, cancel.racer()),
                (Op::Write, "*", 0, cancel.racer()),
            ],
            reflink: Support::Rejected(Errno::OPNOTSUPP),
            ..qd()
        },
    );
    let ev = run_merge_cancel(1615, &dst, &sources.join("run"), false, &cancel);
    assert!(
        cancel.served()
            && fs::read(dst.join("run/old.txt"))? == b"old"
            && cancel_outcome(&ev, "mid") == [vec![], vec![loc(sources.join("run"))], vec![]]
    );

    // 2. Without Trash, cancel after placing puts original back if unchanged, keeps aside if rewritten/renamed over.
    for (moving, mode, base) in [
        (true, 0, Quirks::exfat()),
        (false, 1, qd()),
        (false, 2, qd()),
    ] {
        let (root, sources, dst) = dirs()?;
        let run = dst.join("run");
        let inc = [("a.txt", "na"), ("b.txt", "nb"), ("c.txt", "nc")];
        write_files(&sources.join("run"), &inc)?;
        write_files(&run, &[("a.txt", "oa"), ("b.txt", "ob")])?;
        let cancel = CancelFromMain::default();
        let (placed, theirs, mut c_racer) = (
            run.join("a.txt"),
            root.path().join("theirs"),
            cancel.racer(),
        );
        let _m = fq_pair(
            &sources,
            qd(),
            &dst,
            without_trash(q_after(base, Op::Rename, "a.txt", 1, move || {
                if mode == 1 {
                    fs::write(&placed, b"theirs, longer").expect("ok");
                } else if mode == 2 {
                    fs::write(&theirs, b"theirs, longer").expect("ok");
                    fs::rename(&theirs, &placed).expect("ok");
                }
                c_racer();
            })),
        );
        let ev = run_merge_cancel(1729, &dst, &sources.join("run"), moving, &cancel);
        assert!(cancel.served() && fs::read(run.join("b.txt"))? == b"ob");
        if mode == 0 {
            let [done, fail, _] = cancel_outcome(&ev, "put back");
            assert!(
                done.is_empty()
                    && fail == [loc(sources.join("run"))]
                    && fs::read(run.join("a.txt"))? == b"oa"
                    && names(&run)? == ["a.txt", "b.txt"]
            );
        } else {
            let Some(OperationEvent::TransferFailed { message, .. }) = ev.last() else {
                panic!("{ev:?}")
            };
            let left = names(&run)?;
            assert!(
                left.len() == 3
                    && left[0].starts_with(".strata-merge-")
                    && message.contains(&left[0])
            );
            assert_files(
                &run,
                &[
                    ("a.txt", "theirs, longer"),
                    (&format!("{}/a.txt", left[0]), "oa"),
                ],
                "aside",
            )?;
        }
        assert_files(&sources.join("run"), &inc, "src")?;
    }
    Ok(())
}

#[test]
fn merge_undo_restores_staged_originals_and_removes_created() {
    crate::test_support::isolated_test(
        "adapters::local_operations::tests::merge::undo_restore::merge_undo_restores_staged_originals_and_removes_created",
        || check_restore_and_bookmarks().expect("merge undo"),
    );
}

fn check_restore_and_bookmarks() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let root = tempfile::tempdir()?;
    let target = root.path().join("target");
    write_files(
        &target,
        &[
            ("shared.txt", "in wins"),
            ("incoming.txt", "new"),
            ("stays.txt", "keep"),
        ],
    )?;
    let (sh, inc, stays) = (
        target.join("shared.txt"),
        target.join("incoming.txt"),
        target.join("stays.txt"),
    );
    let pin = |p: &Path| format!("{} Pin\n", gf(p).uri());
    let bookmarks = crate::adapters::bookmarks::pinned_places_path();
    fs::create_dir_all(bookmarks.parent().expect("ok"))?;
    fs::write(
        &bookmarks,
        format!("{}{}{}", pin(&sh), pin(&inc), pin(&stays)),
    )?;
    let inc_id = numbers_at(&inc);
    let staged = staged_trash_fixture(root.path(), "shared.txt", &sh, b"old")?;
    let staged_p = staged.source.native_path().expect("ok").to_path_buf();
    let ev = undo_merge(
        90,
        (locs(&[&inc]), locs(&[&sh]), placed_now(&[&sh])),
        gio::Cancellable::new(),
        staged_lookup(HashMap::from([(sh.clone(), staged)])),
    );
    assert!(ev.iter().any(|e| matches!(
        e,
        OperationEvent::RestoreProgress {
            source_location: Some(source),
            restored_location: Some(destination),
            ..
        } if *source == loc(&staged_p) && *destination == loc(&sh)
    )));
    assert!(matches!(
        ev.last(),
        Some(OperationEvent::Restored { locations, .. })
            if locations.contains(&loc(&staged_p)) && locations.contains(&loc(&inc))
    ));
    assert!(
        fs::read(&sh)? == b"old"
            && !inc.exists()
            && !staged_p.exists()
            && fs::read(&stays)? == b"keep"
    );
    assert_eq!(trashed_items(&ev), [(loc(&inc), inc_id)]);
    crate::storage::writer::settle();
    assert_eq!(
        fs::read_to_string(bookmarks)?,
        format!("{}{}", pin(&sh), pin(&stays))
    );
    Ok(())
}

#[test]
fn merge_undo_aliases_missing_originals_and_trash_identity_lookup() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    // 1. Numbered aliases on ciopfs undo cleanly; missing staged original preserves incoming; missing created tolerated.
    let (_r, sources, dst) = dirs()?;
    let folder = dst.join("folder");
    write_files(
        &sources.join("folder"),
        &[("Makefile", "Makefile"), ("makefile", "makefile")],
    )?;
    write_files(&folder, &[("keep.txt", "keep")])?;
    let _s = fq_at(
        &dst,
        without_trash(Quirks {
            case_insensitive: true,
            ..q_mt("fuse.ciopfs", "rw")
        }),
    );
    let ev = run_paste(paste_req(
        94,
        &dst,
        vec![paste_item(sources.join("folder"), TC::Merge)],
        false,
    ));
    let saved_as = loc(folder.join("makefile (1)"));
    assert_eq!(
        followed_report(&ev).renamed,
        [RenamedItem {
            requested: loc(folder.join("makefile")),
            saved_as: saved_as.clone(),
            cause: RenameCause::Alias
        }]
    );
    let placed: HashMap<_, _> = ev
        .into_iter()
        .filter_map(|e| match e {
            OperationEvent::Merged { placed, .. } => Some(placed),
            _ => None,
        })
        .flatten()
        .collect();
    let undone = run_undo(
        (
            vec![loc(folder.join("Makefile")), saved_as.clone()],
            vec![],
            placed.clone(),
        ),
        no_staged(),
    );
    assert!(
        placed.contains_key(&saved_as)
            && matches!(undone.last(), Some(OperationEvent::Restored { .. }))
            && names(&folder)? == ["keep.txt"]
    );

    let root = tempfile::tempdir()?;
    let sh = root.path().join("shared.txt");
    fs::write(&sh, b"in wins")?;
    let ev = run_undo((vec![], locs(&[&sh]), placed_now(&[&sh])), no_staged());
    assert!(
        matches!(ev.last(), Some(OperationEvent::CompletedWithErrors { .. }))
            && fs::read(&sh)? == b"in wins"
    );
    let gone = root.path().join("gone.txt");
    let ev = run_undo((locs(&[&gone]), vec![], HashMap::new()), no_staged());
    assert!(
        matches!(ev.last(), Some(OperationEvent::Restored { locations, .. }) if locations == &locs(&[&gone]))
    );

    // 2. Recorded identity disambiguates colliding trash timestamps; purged entry leaves incoming intact.
    for chosen in ["older.zip", "purged.zip"] {
        let root = tempfile::tempdir()?;
        let target = root.path().join("archive.zip");
        fs::write(&target, b"incoming")?;
        let mut staged = HashMap::new();
        for name in ["older.zip", "current.zip", "purged.zip"] {
            let e = staged_trash_fixture(root.path(), name, &target, name.as_bytes())?;
            staged.insert(name, e.source.native_path().expect("ok").to_owned());
        }
        let orig_id = identity_off_main(&staged[chosen]).ok_or("id")?;
        let purged = chosen == "purged.zip";
        if purged {
            fs::remove_file(&staged[chosen])?;
        }
        let trash_root = trash_in(root.path());
        let loc = loc(&target);
        let originals = HashMap::from([(loc.clone(), orig_id)]);
        let lookup: StagedOriginalLookup = Rc::new(move |l, c| {
            let (p, tr, origs) = (
                l.native_path().expect("ok").to_owned(),
                trash_root.clone(),
                originals.clone(),
            );
            Box::pin(async move {
                gio::spawn_blocking(move || {
                    trash_entries_at(&[tr], &HashSet::from([p.clone()]), &c, &origs).remove(&p)
                })
                .await
                .ok()
                .flatten()
                .unwrap_or_else(|| Err(io_error("missing")))
            })
        });
        let ev = run_undo((vec![], vec![loc], placed_now(&[&target])), lookup);
        if purged {
            assert!(
                matches!(ev.last(), Some(OperationEvent::CompletedWithErrors { .. }))
                    && fs::read(&target)? == b"incoming"
            );
        } else {
            assert!(
                matches!(ev.last(), Some(OperationEvent::Restored { .. }))
                    && fs::read(&target)? == chosen.as_bytes()
            );
        }
    }

    // 3. Trashed original passed over only when mount proves another (vfat/sshfs renumber, ext4 reuse, exfat same tick).
    if base_offers(&FILE_HANDLES)? {
        let reusing_ext4 = Quirks {
            reused_inodes: Some("report*"),
            ..Quirks::ext4()
        };
        let exfat_tick = Quirks {
            coarse_clock: Some(SystemTime::now() - Duration::from_secs(1)),
            ..Quirks::exfat()
        };
        for (quirks, folder, mode, expected_kind) in [
            (Quirks::vfat(), false, 0, Some(Ok("report"))),
            (Quirks::sshfs(), true, 2, Some(Ok("report"))),
            (reusing_ext4, false, 1, None),
            (
                exfat_tick,
                false,
                4,
                Some(Err(
                    "More than one item in Trash could be “report”, so they were left there",
                )),
            ),
        ] {
            let root = tempfile::tempdir()?;
            let _q = fq_at(root.path(), quirks);
            let (trash, orig) = (trash_in(root.path()), root.path().join("report"));
            let mk = |p: &Path, b: &[u8]| {
                if folder {
                    fs::create_dir(p)
                } else {
                    fs::write(p, b)
                }
            };
            let info = |n: &str, d: &str| {
                fs::write(
                    trash.join("info").join(format!("{n}.trashinfo")),
                    format!(
                        "[Trash Info]\nPath={}\nDeletionDate={d}T00:00:00\n",
                        orig.display()
                    ),
                )
            };
            mk(&orig, b"original")?;
            let rec = super::super::super::native_fs::identity_at_path(&orig).ok_or("id")?;
            fs::create_dir_all(trash.join("files"))?;
            fs::create_dir_all(trash.join("info"))?;
            if mode == 4 {
                mk(&trash.join("files/report.1"), b"original")?;
                info("report.1", "2026-01-01")?;
            }
            info("report", "2026-01-01")?;
            let trashed = trash.join("files/report");
            let mtime = fs::symlink_metadata(&orig)?.modified()?;
            fs::rename(&orig, &trashed)?;
            super::super::super::native_fs::identity_at_path(&trashed).ok_or("seen")?;
            match mode {
                0 => assert!(fq::evict(&trashed)),
                1 => {
                    fs::remove_file(&trashed)?;
                    mk(&trashed, b"original")?;
                    fs::File::options()
                        .write(true)
                        .open(&trashed)?
                        .set_modified(mtime)?;
                    fq::recreated(&trashed);
                }
                2 => {
                    mk(&trash.join("files/report.2"), b"later")?;
                    info("report.2", "2026-01-02")?;
                }
                _ => {
                    mk(&trash.join("files/report.2"), b"original")?;
                    info("report.2", "2026-01-01")?;
                }
            }
            let entries = trash_entries_at(
                std::slice::from_ref(&trash),
                &HashSet::from([orig.clone()]),
                &gio::Cancellable::new(),
                &HashMap::from([(loc(&orig), rec)]),
            );
            let exp = expected_kind.map(|r| r.map(|n| loc(trash.join("files").join(n))));
            assert_eq!(
                entries.get(&orig).map(|f| f
                    .as_ref()
                    .map(|e| e.source.clone())
                    .map_err(glib::Error::message)),
                exp
            );
        }
    }
    Ok(())
}

#[test]
fn undo_finds_an_original_in_the_trash_of_its_own_mount() {
    crate::test_support::isolated_test(
        "adapters::local_operations::tests::merge::undo_restore::undo_finds_an_original_in_the_trash_of_its_own_mount",
        || check_own_mount_cases().expect("own mount trash"),
    );
}

fn check_own_mount_cases() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let uid = rustix::process::getuid().as_raw();
    // mode: 0=Original, 2=BehindLink, 3=OnlyAnother, 4=TwoAlike
    for (shared_layout, is_replace, mode) in [
        (false, true, 0),
        (true, true, 0),
        (false, false, 2),
        (false, false, 3),
        (false, false, 4),
    ] {
        let root = tempfile::tempdir()?;
        let _q = (mode == 4).then(|| {
            fq_at(
                root.path(),
                Quirks {
                    coarse_clock: Some(SystemTime::now() - Duration::from_secs(1)),
                    ..Quirks::exfat()
                },
            )
        });
        crate::adapters::mount_watch::publish_for_isolated_test(Some(
            crate::adapters::MountTable::parse(format!(
                "1 0 8:1 / / rw - ext4 /dev/root rw\n4242 1 8:2 / {} rw - ext4 /dev/sdb1 rw\n",
                root.path().display()
            )),
        ));
        let shared = root.path().join(".Trash");
        let trash = if shared_layout {
            fs::create_dir(&shared)?;
            set_mode(&shared, 0o1777)?;
            shared.join(uid.to_string())
        } else {
            root.path().join(format!(".Trash-{uid}"))
        };
        for d in [
            trash.join("files"),
            trash.join("info"),
            root.path().join("folder"),
        ] {
            fs::create_dir_all(d)?;
        }
        let (orig, other, planted) = (
            root.path().join("folder/report.txt"),
            root.path().join("folder/other.txt"),
            root.path().join("planted"),
        );
        let put = |tr: &Path, name: &str, from: &str, body: &str, date: &str| -> io::Result<()> {
            fs::write(tr.join("files").join(name), body)?;
            fs::write(
                tr.join("info").join(format!("{name}.trashinfo")),
                format!("[Trash Info]\nPath=folder/{from}\nDeletionDate={date}T00:00:00\n"),
            )
        };
        let mut originals = HashMap::new();
        match mode {
            0 => put(&trash, "report.txt", "report.txt", "original", "2026-01-01")?,
            1 => {}
            2 => {
                put(&trash, "report.txt", "report.txt", "original", "2026-01-01")?;
                fs::create_dir_all(planted.join("files"))?;
                fs::create_dir_all(planted.join("info"))?;
                put(
                    &planted,
                    "report.txt",
                    "report.txt",
                    "planted",
                    "2099-01-01",
                )?;
                fs::create_dir(&shared)?;
                set_mode(&shared, 0o1777)?;
                std::os::unix::fs::symlink(&planted, shared.join(uid.to_string()))?;
            }
            3 => {
                fs::write(&orig, b"original")?;
                originals.insert(loc(&orig), identity_off_main(&orig).ok_or("id")?);
                put(&trash, "report.txt", "report.txt", "another", "2099-01-01")?;
                fs::remove_file(&orig)?;
            }
            _ => {
                for (p, b) in [(&orig, "original"), (&other, "other")] {
                    fs::write(p, b)?;
                    originals.insert(loc(p), identity_off_main(p).ok_or("id")?);
                    fs::remove_file(p)?;
                }
                put(&trash, "report.txt", "report.txt", "original", "2026-01-01")?;
                put(
                    &trash,
                    "report.2.txt",
                    "report.txt",
                    "original",
                    "2026-01-01",
                )?;
                put(&trash, "other.txt", "other.txt", "other", "2026-01-01")?;
            }
        }
        let events = Rc::new(RefCell::new(Vec::new()));
        let em = events.clone();
        let emit: Rc<dyn Fn(OperationEvent)> = Rc::new(move |e| em.borrow_mut().push(e));
        let _op = if is_replace {
            fs::write(&orig, b"incoming")?;
            LocalOperationProvider.undo_merge(
                crate::services::UndoMergeRequest {
                    id: OperationRequestId(1729),
                    created: vec![],
                    overwritten: vec![loc(&orig)],
                    originals,
                    placed: placed_now(&[&orig]),
                },
                emit,
            )
        } else {
            let locations = if mode == 4 {
                locs(&[&orig, &other])
            } else {
                locs(&[&orig])
            };
            LocalOperationProvider.restore(
                RestoreRequest {
                    id: OperationRequestId(1729),
                    source: RestoreSource::OriginalLocations {
                        locations,
                        originals,
                    },
                },
                emit,
            )
        };
        wait_for_operation(&events, |e| {
            matches!(
                e,
                OperationEvent::Restored { .. }
                    | OperationEvent::RestoreCompletedWithErrors { .. }
                    | OperationEvent::CompletedWithErrors { .. }
                    | OperationEvent::Failed { .. }
                    | OperationEvent::Cancelled { .. }
            )
        });
        let ev = events.take();
        match mode {
            1 | 3 => {
                assert!(
                    matches!(ev.last(), Some(OperationEvent::Failed { message, .. }) if message == "Unable to find items in Trash: One or more recently trashed items are no longer available")
                );
                if mode == 3 {
                    assert_eq!(fs::read(trash.join("files/report.txt"))?, b"another");
                }
            }
            4 => {
                let other_loc = loc(&other);
                assert!(
                    matches!(ev.last(), Some(OperationEvent::RestoreCompletedWithErrors { restored, message, .. }) if restored == &[other_loc] && message.ends_with("• report.txt: More than one item in Trash could be “report.txt”, so they were left there"))
                );
                assert!(fs::read(&other)? == b"other" && fs::symlink_metadata(&orig).is_err());
            }
            _ => {
                assert!(
                    matches!(ev.last(), Some(OperationEvent::Restored { .. }))
                        && fs::read(&orig)? == b"original"
                        && !trash.join("info/report.txt.trashinfo").exists()
                );
                if mode == 2 {
                    assert_eq!(fs::read(planted.join("files/report.txt"))?, b"planted");
                }
            }
        }
    }
    Ok(())
}
