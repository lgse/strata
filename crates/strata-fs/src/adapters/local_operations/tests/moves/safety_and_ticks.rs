// SPDX-License-Identifier: MIT

use std::sync::{Condvar, Mutex, atomic::AtomicUsize};

use super::*;

mod gio_manifest;

#[test]
fn guarded_replace_preserves_other_sources_and_their_access_paths() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    for through_link in [false, true] {
        let (root, src, dst) = dirs()?;
        let _q = fq_at(
            root.path(),
            Quirks {
                trash: fq::Trash::Unsupported,
                ..Quirks::default()
            },
        );
        let incoming = src.join("holder");
        let holder = dst.join("holder");
        if through_link {
            fs::write(&incoming, b"new")?;
            symlink(&src, &holder)?;
        } else {
            fs::create_dir(&incoming)?;
            fs::create_dir(&holder)?;
        }
        let alias = root.path().join("alias");
        symlink(&holder, &alias)?;
        let nested = alias.join("child");
        let first = src.join("first");
        fs::write(&nested, b"nested")?;
        fs::write(&first, b"first")?;
        let items = vec![
            paste_item(&first, TC::FailIfExists),
            paste_item(&incoming, TC::ReplaceExisting),
            paste_item(&nested, TC::ReplaceExisting),
        ];
        let locations: Vec<_> = items.iter().map(|i| i.source.clone()).collect();
        let captured = block_on(super::super::super::probes::sources(
            &locations,
            &gio::Cancellable::new(),
        ));
        let mut request = paste_req(85, &dst, items, true);
        request.expected = Some(Arc::new(
            locations
                .into_iter()
                .zip(
                    captured
                        .into_iter()
                        .map(|answer| answer.expect("source").expected),
                )
                .collect(),
        ));
        let events = paste_events(request);
        assert!(events.iter().any(|e| matches!(e,
            OperationEvent::TransferFailed { completed_locations, .. } if completed_locations.is_empty()
        )));
        assert_eq!(fs::read(&first)?, b"first");
        assert_eq!(fs::read(&nested)?, b"nested");
        assert!(incoming.exists());
        assert!(!dst.join("first").exists());
    }
    Ok(())
}

#[test]
fn cross_volume_move_safety_changes_rewrites_and_swaps() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    // 1. Deletes every copied entry (folder with hardlinks/symlink/FIFO, standalone symlink & FIFO).
    for selected in ["folder", "link", "pipe"] {
        let (_r, src_dir, dst) = dirs()?;
        let folder = src_dir.join("folder");
        fs::create_dir_all(folder.join("sub"))?;
        fs::write(folder.join("a"), b"linked")?;
        fs::hard_link(folder.join("a"), folder.join("sub/b"))?;
        let out = src_dir.join("outside");
        fs::write(&out, b"outside")?;
        fs::hard_link(&out, folder.join("c"))?;
        symlink("../a", folder.join("sub/link"))?;
        make_fifo(&folder.join("sub/pipe"))?;
        symlink("folder/a", src_dir.join("link"))?;
        make_fifo(&src_dir.join("pipe"))?;
        let _v = separate_volumes(&src_dir, &dst);
        let src = src_dir.join(selected);
        let ev = run_move(&dst, &src, TC::FailIfExists);
        assert_pasted(&ev, selected);
        assert!(fs::symlink_metadata(&src).is_err() && reported(&ev) == TransferReport::default());
        let moved = dst.join(selected);
        match selected {
            "folder" => {
                let (a, b) = (
                    fs::metadata(moved.join("a"))?,
                    fs::metadata(moved.join("sub/b"))?,
                );
                assert!(
                    (a.ino(), a.nlink(), fs::metadata(&out)?.nlink()) == (b.ino(), 2, 1)
                        && names(&moved.join("sub"))? == ["b", "link", "pipe"]
                );
            }
            "link" => assert_eq!(fs::read_link(moved)?, Path::new("folder/a")),
            _ => assert!(fs::symlink_metadata(moved)?.file_type().is_fifo()),
        }
    }

    // 2. Rewritten-as-read retried whole; virtual zero-size file moved whole; unstable cifs keeps only changed.
    for (row, kernel) in [("same size", (6, 13, 0)), ("shrinks", (6, 12, 0))] {
        let _k = KernelGuard::set(Some(kernel));
        let tick = SystemTime::now() - Duration::from_secs(1);
        let _c = ClockGuard::set(tick);
        let (_r, folder) = mk_folder()?;
        let db = folder.join("db");
        fs::write(&db, b"first")?;
        let (q, exp): (Quirks, &[u8]) = if row == "same size" {
            set_times(
                &db,
                tick.duration_since(SystemTime::UNIX_EPOCH)?.as_secs() - 3600,
                0,
            )?;
            (
                Quirks {
                    before: vec![(Op::Read, "db", 1, rewrite(&db, b"other"))],
                    coarse_clock: Some(tick),
                    ..Quirks::ext4()
                },
                b"other",
            )
        } else {
            (
                Quirks {
                    before: vec![
                        (Op::Read, "db", 0, rewrite(&db, b"longer version")),
                        (Op::Read, "db", 0, rewrite(&db, b"short")),
                    ],
                    coarse_clock: Some(tick),
                    ..Quirks::ext4()
                },
                b"short",
            )
        };
        let (moved, rep, ev, _) = move_across(&folder, q)?;
        assert!(
            fs::read(moved.join("db"))? == exp
                && !folder.exists()
                && rep == TransferReport::default()
        );
        if row == "same size" {
            let last = ev.iter().rev().find_map(|e| match e {
                OperationEvent::TransferProgress {
                    transferred_bytes, ..
                } => Some(*transferred_bytes),
                _ => None,
            });
            assert_eq!(last, Some(5));
        }
    }
    let (_r, folder) = mk_folder()?;
    let file = folder.join("cpuinfo");
    fs::write(&file, b"processor : 0\n")?;
    set_times(&file, an_hour_ago()?, 0)?;
    let (moved, rep, _, _) = move_across(
        &folder,
        Quirks {
            virtual_sizes: true,
            ..q_mt("fuse.lxcfs", "rw")
        },
    )?;
    assert!(
        rep == TransferReport::default()
            && !file.exists()
            && fs::read(moved.join("cpuinfo"))? == b"processor : 0\n"
    );

    let (_r, folder) = mk_folder()?;
    write_files(&folder, &[("a.txt", "a"), ("sub/b.txt", "b")])?;
    for (a, b) in [("x", "sub/y"), ("m", "sub/n"), ("p", "sub/q")] {
        fs::write(folder.join(a), a)?;
        fs::hard_link(folder.join(a), folder.join(b))?;
    }
    let hour = an_hour_ago()?;
    for f in ["a.txt", "sub/b.txt", "x", "m", "p"] {
        set_times(&folder.join(f), hour, 0)?;
    }
    let f2 = folder.clone();
    let rels = [
        "",
        "a.txt",
        "sub",
        "sub/b.txt",
        "x",
        "sub/y",
        "m",
        "sub/n",
        "p",
        "sub/q",
    ];
    let (moved, rep, _, _) = move_across(
        &folder,
        q_before(
            q_mt("cifs", "rw,vers=3.1.1"),
            Op::OpenDir,
            "folder",
            1,
            move || {
                fs::write(f2.join("sub/b.txt"), b"rewritten").expect("ok");
                fs::write(f2.join("m"), b"M").expect("ok");
                let p = f2.join("p");
                let b = fs::metadata(&p).expect("ok");
                fs::write(&p, b"longer").expect("ok");
                put_times_back(&p, &b).expect("ok");
                for rel in rels {
                    fq::renumbered(&f2.join(rel));
                }
            },
        ),
    )?;
    assert_files(&moved, &[("sub/b.txt", "b"), ("sub/y", "x")], "unstable")?;
    assert_eq!(
        kept_in_order(rep.kept),
        ["m", "p", "sub/b.txt", "sub/n", "sub/q"].map(|p| kept(folder.join(p), KC::Changed))
    );

    // 3. Entries changed/added after copy kept across Fail/Merge/Replace; rewritten during move; linked/same-size/swapped.
    for conflict in MOVES {
        let (root, folder) = mk_folder()?;
        write_files(&folder, &[("a.txt", "a"), ("sub/b.txt", "b")])?;
        let (ch, add) = (folder.join("sub/b.txt"), folder.join("added.txt"));
        let (c2, a2) = (ch.clone(), add.clone());
        let _s = fq_at(
            &root.path().join("source"),
            q_before(qd(), Op::OpenDir, "folder", 1, move || {
                fs::write(&c2, b"rewritten").expect("ok");
                fs::write(&a2, b"added").expect("ok");
            }),
        );
        let (dst, _d) = destination_for(root.path(), conflict)?;
        let ev = run_move(&dst, &folder, conflict);
        assert_pasted(&ev, "changed");
        assert_eq!(
            reported(&ev).kept,
            [kept(ch, KC::Changed), kept(folder, KC::Changed)]
        );
    }
    for (kind, rewrites, dq) in [
        ("folder", 1, qd()),
        ("linked", 2, Quirks::nfs3()),
        ("selected", 2, qd()),
    ] {
        let (_r, src_dir, dst) = dirs()?;
        let folder = src_dir.join("folder");
        fs::create_dir(&folder)?;
        let db = folder.join("db");
        fs::write(&db, b"first")?;
        let reads = if kind == "linked" {
            fs::hard_link(&db, folder.join("DB"))?;
            "*"
        } else {
            fs::write(folder.join("notes.txt"), b"notes")?;
            "db"
        };
        let mut before = vec![(Op::Read, reads, 0, rewrite(&db, b"second write"))];
        if rewrites == 2 {
            before.push((Op::Read, reads, 1, rewrite(&db, b"third")));
        }
        let _m = fq_pair(&src_dir, Quirks { before, ..qd() }, &dst, dq);
        let ev = run_move(
            &dst,
            if kind == "selected" { &db } else { &folder },
            TC::FailIfExists,
        );
        if kind == "selected" {
            assert!(matches!(
                terminal_transfer(&ev.borrow()),
                Some(OperationEvent::TransferFailed { message, .. })
                if *message == rust_i18n::t!("%{name} changed while it was being copied", name = "db")
            ));
            assert!(names(&dst)?.is_empty() && fs::read(&db)? == b"third");
        } else if rewrites == 1 {
            assert!(!folder.exists() && fs::read(dst.join("folder/db"))? == b"second write");
        } else {
            assert_eq!(fs::read(&db)?, b"third");
            assert_eq!(
                kept_in_order(reported(&ev).kept),
                ["DB", "db"].map(|n| kept(folder.join(n), KC::Changed))
            );
        }
    }

    // Linked file second name changed after first removed (cifs serverino off + evicted).
    let root = tempfile::tempdir()?;
    let (src_dir, folder) = (
        root.path().join("source"),
        root.path().join("source/folder"),
    );
    fs::create_dir_all(&folder)?;
    fs::write(folder.join("a"), b"linked")?;
    let hour = an_hour_ago()?;
    set_times(&folder.join("a"), hour, 0)?;
    if hard_linked(&folder.join("a"), &folder.join("b"))?
        && a_later_change_time(&folder.join("b"), &folder.join("a"), hour)?
    {
        let (deleting, checked, went) = (
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicUsize::new(0)),
            Arc::new(AtomicBool::new(false)),
        );
        let (d2, w2, links) = (
            deleting.clone(),
            went.clone(),
            [folder.join("a"), folder.join("b")],
        );
        let (w3, at) = (went.clone(), src_dir.clone());
        let mut q = q_before(
            q_before(
                Quirks {
                    mount_type: Quirks::cifs().mount_type,
                    ..qd()
                },
                Op::OpenDir,
                "folder",
                1,
                move || {
                    w2.fetch_and(links.iter().all(|p| fq::evict(p)), Ordering::AcqRel);
                    d2.store(true, Ordering::Release);
                },
            ),
            Op::Stat,
            "folder",
            0,
            move || w3.store(fq::autodisable_serverino(&at), Ordering::Release),
        );
        for name in ["a", "b", "a", "b", "a", "b"] {
            let (d, c, p, probe) = (
                deleting.clone(),
                checked.clone(),
                folder.join(name),
                root.path().join("probe"),
            );
            q = q_before(q, Op::Stat, name, 0, move || {
                if d.load(Ordering::Acquire) && c.fetch_add(1, Ordering::SeqCst) == 2 {
                    let b = fs::metadata(&p).expect("ok");
                    wait_later_ctime(&probe, &b);
                    fs::write(&p, b"LINKED").expect("ok");
                    set_times(&p, hour, 0).expect("ok");
                }
            });
        }
        let (moved, rep, _, _) = move_across(&folder, q)?;
        assert!(went.load(Ordering::Acquire));
        assert_files(&moved, &[("a", "linked"), ("b", "linked")], "linked")?;
        let left = names(&folder)?;
        assert!(left.len() == 1 && rep.kept == [kept(folder.join(&left[0]), KC::Changed)]);
    }

    // Same-size-same-time rewrite on cifs.
    let (root, folder) = mk_folder()?;
    let ch = folder.join("b.txt");
    fs::write(&ch, b"b1")?;
    let (c2, probe) = (ch.clone(), root.path().join("probe"));
    let (moved, rep, _, _) = move_across(
        &folder,
        q_before(
            q_mt("cifs", "rw,vers=3.1.1"),
            Op::OpenDir,
            "folder",
            1,
            move || {
                let b = fs::metadata(&c2).expect("ok");
                wait_later_ctime(&probe, &b);
                fs::write(&c2, b"B2").expect("ok");
                put_times_back(&c2, &b).expect("ok");
            },
        ),
    )?;
    assert!(
        fs::read(moved.join("b.txt"))? == b"b1"
            && fs::read(&ch)? == b"B2"
            && rep.kept == [kept(ch, KC::Changed)]
    );

    for (row, base) in [
        ("swapped", qd()),
        ("removed", qd()),
        ("put back", q_mt("vfat", "rw")),
    ] {
        let (_r, folder) = mk_folder()?;
        fs::create_dir(folder.join("sub"))?;
        fs::write(folder.join("a.txt"), b"a")?;
        fs::write(folder.join("sub/b.txt"), b"b")?;
        let at = folder.clone();
        let q = match row {
            "swapped" => q_before(base, Op::OpenDir, "sub", 1, move || {
                fs::remove_dir_all(at.join("sub")).expect("ok");
                fs::write(at.join("sub"), b"file").expect("ok");
            }),
            "removed" => q_before(base, Op::OpenDir, "folder", 1, move || {
                fs::remove_file(at.join("a.txt")).expect("ok")
            }),
            _ => q_after(base, Op::Unlink, "a.txt", 0, move || {
                fs::rename(&at, at.with_file_name("emptied")).expect("ok");
                fs::create_dir(&at).expect("ok");
            }),
        };
        let (moved, rep, _, _) = move_across(&folder, q)?;
        assert_eq!(fs::read(moved.join("sub/b.txt"))?, b"b");
        match row {
            "swapped" => assert_eq!(rep.kept, [kept(folder.join("sub"), KC::Changed)]),
            "removed" => assert!(!folder.exists() && rep == TransferReport::default()),
            _ => assert_eq!(rep.kept, [kept(folder, KC::Changed)]),
        }
    }
    Ok(())
}

#[test]
fn copy_gone_close_restamp_special_identity_and_still_open() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    // 1. Moved source stays if copy disappears or is replaced before deletion.
    #[derive(Clone, Copy, PartialEq)]
    enum Rep {
        No,
        Yes,
        InPlace,
        InTickNtfs,
    }
    let (f, r) = (TC::FailIfExists, TC::ReplaceExisting);
    for (conflict, pub_op, rep) in [
        (f, None, Rep::No),
        (f, None, Rep::Yes),
        (f, Some(Op::LinkFd), Rep::Yes),
        (f, Some(Op::Rename), Rep::Yes),
        (r, Some(Op::Exchange), Rep::Yes),
        (f, None, Rep::InPlace),
        (f, None, Rep::InTickNtfs),
    ] {
        if pub_op == Some(Op::LinkFd) && !base_offers(&UNNAMED_FILES)? {
            continue;
        }
        let in_tick = rep == Rep::InTickNtfs;
        let tick = SystemTime::now() - Duration::from_secs(1);
        let _c = in_tick.then(|| ClockGuard::set(tick));
        let _k = in_tick.then(|| KernelGuard::set(Some((6, 13, 0))));
        let cc = in_tick.then_some(tick);
        let (_r, sources, dst) = dirs()?;
        let src = sources.join("notes.txt");
        fs::write(&src, b"notes")?;
        if rep == Rep::InPlace {
            set_times(&src, an_hour_ago()?, 0)?;
        }
        if conflict == TC::ReplaceExisting {
            fs::write(dst.join("notes.txt"), b"old")?;
        }
        let copy_p = dst.join("notes.txt");
        let racer: Racer = Box::new(move || {
            if matches!(rep, Rep::No | Rep::Yes) {
                fs::remove_file(&copy_p).expect("ok");
            }
            if rep != Rep::No {
                fs::write(&copy_p, b"other").expect("ok");
            }
        });
        let mut dq = Quirks {
            trash: super::fs_quirks::Trash::Unsupported,
            coarse_clock: cc,
            ..if in_tick {
                Quirks::ntfs3()
            } else {
                Quirks::ext4()
            }
        };
        match pub_op {
            None => dq.before.push((Op::SyncFs, "*", 0, racer)),
            Some(op) => {
                dq.after.push((op, "notes.txt", 0, racer));
                if op == Op::Rename {
                    dq.tmpfile = Support::Rejected(Errno::OPNOTSUPP);
                }
            }
        }
        let _m = fq_pair(
            &sources,
            Quirks {
                coarse_clock: cc,
                ..Quirks::ext4()
            },
            &dst,
            dq,
        );
        let ev = run_move(&dst, &src, conflict);
        assert_pasted(&ev, "copy_gone");
        assert!(fs::read(&src)? == b"notes" && reported(&ev).kept == [kept(src, KC::CopyGone)]);
    }

    // 2. Restamped at close deletes source; copy replaced before times settled keeps source; special identity & vboxsf.
    let reset_sshfs = Quirks {
        times_reset_at_close: true,
        ..Quirks::sshfs()
    };
    for (dq, mode, recent) in [
        (reset_sshfs, None, true),
        (Quirks::nfs42(), Some(0o044), false),
    ] {
        let (_r, sources, dst) = dirs()?;
        let src = sources.join("notes.txt");
        fs::write(&src, b"notes")?;
        if !recent {
            set_times(&src, an_hour_ago()?, 0)?;
        }
        let _m = fq_pair(
            &sources,
            Quirks {
                reported_mode: mode.map(|m| ("notes.txt", m)),
                ..qd()
            },
            &dst,
            dq,
        );
        let ev = run_move(&dst, &src, TC::FailIfExists);
        let moved = dst.join("notes.txt");
        assert!(!src.exists(), "{:?}", reported(&ev).kept);
        set_mode(&moved, 0o644)?;
        assert_eq!(fs::read(moved)?, b"notes");
    }
    let (_r, sources, dst) = dirs()?;
    let src = sources.join("folder");
    fs::create_dir(&src)?;
    let notes = src.join("notes.txt");
    fs::write(&notes, b"notes")?;
    set_times(&notes, an_hour_ago()?, 500_000_000)?;
    let rep = Arc::new(AtomicBool::new(false));
    let (r2, d2) = (rep.clone(), dst.clone());
    let _m = fq_pair(
        &sources,
        Quirks::ext4(),
        &dst,
        q_after(Quirks::sshfs(), Op::Close, "notes.txt", 0, move || {
            for e in fs::read_dir(&d2).expect("ok") {
                let p = e.expect("ok").path().join("notes.txt");
                if p.exists() {
                    fs::write(&p, b"another program's file").expect("ok");
                    set_mode(&p, 0o044).expect("ok");
                    r2.store(true, Ordering::Release);
                    return;
                }
            }
        }),
    );
    let ev = run_move(&dst, &src, TC::FailIfExists);
    assert!(
        rep.load(Ordering::Acquire)
            && fs::read(&notes)? == b"notes"
            && reported(&ev).kept == [kept(src, KC::CopyGone)]
    );

    for (pipe, can_place, replace) in [
        (false, true, true),
        (false, false, false),
        (true, false, false),
    ] {
        let (root, sources, dst) = dirs()?;
        let src = sources.join("special");
        if pipe {
            make_fifo(&src)?;
        } else {
            symlink("orig", &src)?;
        }
        let arrival = root.path().join("arrival");
        fs::write(&arrival, b"other")?;
        set_mode(&arrival, 0o640)?;
        let rep = Arc::new(AtomicBool::new(false));
        let pub_p = dst.join("special");
        let after = std::iter::once(if pipe { Op::CreateNode } else { Op::Symlink })
            .chain(can_place.then_some(Op::Rename))
            .filter(|_| replace)
            .map(|op| {
                let (a, t, r) = (arrival.clone(), pub_p.clone(), rep.clone());
                (
                    op,
                    "special",
                    0,
                    Box::new(move || {
                        if !r.swap(true, Ordering::AcqRel) {
                            fs::rename(&a, &t).expect("ok");
                        }
                    }) as Racer,
                )
            })
            .collect();
        let base = if can_place {
            qd()
        } else {
            Quirks::without_placement()
        };
        let _m = fq_pair(&sources, qd(), &dst, Quirks { after, ..base });
        let ev = run_move(&dst, &src, TC::FailIfExists);
        let proven = !pipe && !replace;
        assert!(
            rep.load(Ordering::Acquire) == replace && fs::symlink_metadata(&src).is_ok() == !proven
        );
        if replace {
            assert_eq!(fs::read(&pub_p)?, b"other");
        } else if !proven {
            assert_eq!(reported(&ev).kept, [kept(src, KC::CopyGone)]);
        }
    }
    let (_r, sources, dst) = dirs()?;
    let src = sources.join("folder");
    fs::create_dir(&src)?;
    fs::create_dir(dst.join("folder"))?;
    fs::write(src.join("notes.txt"), b"notes")?;
    fs::write(dst.join("folder/old.txt"), b"old")?;
    let _s = fq_at(&sources, qd());
    let d_scope = fq_at(
        &dst,
        Quirks {
            exchange: fq::Exchange::Rejected,
            ..Quirks::vboxsf()
        },
    );
    let ev = run_move(&dst, &src, TC::ReplaceExisting);
    assert_pasted(&ev, "vboxsf");
    assert!(
        d_scope
            .calls()
            .iter()
            .any(|c| c.op == Op::Mkdir && c.names.iter().any(|n| n == "folder"))
            && !src.exists()
            && reported(&ev).kept.is_empty()
    );

    // 3. Still-open source folder (closes, swapped, stays open on nfs42/cifs_posix, deleted before).
    #[derive(Clone, Copy)]
    enum Open {
        Closes,
        Swapped,
        Stays(Option<&'static str>),
        DelBefore(bool),
    }
    for (mount, base, mode) in [
        ("nfs42", Quirks::nfs42(), Open::Closes),
        ("nfs42", Quirks::nfs42(), Open::Swapped),
        ("nfs42", Quirks::nfs42(), Open::Stays(Some("Text Editor"))),
        ("cifs-posix", Quirks::cifs_posix(), Open::Stays(None)),
        ("nfs42", Quirks::nfs42(), Open::DelBefore(true)),
        ("sshfs", Quirks::sshfs(), Open::DelBefore(false)),
    ] {
        let _clk = ClockGuard::set(SystemTime::now());
        let (_r, src_dir, dst) = dirs()?;
        let (folder, moved) = (src_dir.join("folder"), src_dir.join("folder.moved"));
        fs::create_dir(&folder)?;
        fs::write(folder.join("open.txt"), b"open")?;
        fs::write(folder.join("other.txt"), b"other")?;
        let held = Arc::new(std::sync::Mutex::new(None));
        let (h2, f2, m2) = (held.clone(), folder.clone(), moved.clone());
        let holder = match mode {
            Open::Stays(Some(p)) => Some(Holder::Program(p.into())),
            _ => None,
        };
        let mut sq = Quirks {
            holder: holder.clone(),
            ..base
        };
        match mode {
            Open::Swapped => {
                sq = q_after(sq, Op::Unlink, "folder", 0, move || {
                    fs::rename(&f2, &m2).expect("ok");
                    fs::create_dir(&f2).expect("ok");
                })
            }
            Open::Closes | Open::DelBefore(true) => {
                sq = q_after(sq, Op::Unlink, "folder", 0, move || {
                    drop(h2.lock().expect("ok").take())
                });
            }
            _ => {}
        }
        let _s = fq_at(&src_dir, sq);
        *held.lock().expect("ok") = Some(hold(&folder.join("open.txt")));
        if matches!(mode, Open::DelBefore(_)) {
            let dir = open_local_parent_directory(&folder)?;
            super::super::super::fs_ops::fs().unlink(
                super::super::super::fs_ops::Entry::new(&dir, OsStr::new("open.txt")),
                rustix::fs::AtFlags::empty(),
            )?;
        }
        let _d = fq_at(&dst, qd());
        let ev = run_move(&dst, &folder, TC::FailIfExists);
        assert_pasted(&ev, mount);
        let rep = reported(&ev);
        match mode {
            Open::Closes | Open::DelBefore(true) => {
                assert!(!folder.exists() && rep.kept.is_empty())
            }
            Open::Swapped => assert_eq!(rep.kept, [kept(folder, KC::Changed)]),
            Open::DelBefore(false) => {
                assert!(
                    rep.kept == [kept(folder.clone(), KC::StillOpen(None))]
                        && crate::model::hidden_names::foreign_leftover(OsStr::new(
                            &names(&folder)?[0]
                        ))
                        .is_some()
                );
            }
            Open::Stays(_) => {
                let cause = if mount == "cifs-posix" && holder.is_none() {
                    KC::Undeletable(Errno::ACCESS.raw_os_error())
                } else {
                    KC::StillOpen(holder)
                };
                assert_eq!(rep.kept, [kept(folder, cause)]);
            }
        }
        drop(held.lock().expect("ok").take());
    }
    Ok(())
}

#[test]
fn coarse_ticks_kernel_ticks_inode_numbers_and_renumbered_copies() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    // 1. Coarse-tick comparisons across representative mounts and rewrite states.
    #[derive(Clone, Copy, PartialEq)]
    enum Rw {
        Never,
        Deleting,
        Comparing,
        Grown,
        RenamedOver,
        ChunkCompared,
        ClockSetBack,
    }
    let vfat = || Quirks {
        ctime_is_mtime: true,
        ..Quirks::vfat()
    };
    let exfat_f = || Quirks {
        ctime_is_mtime: true,
        ..Quirks::exfat_fuse()
    };
    let sshfs_c = || Quirks {
        ctime_is_mtime: true,
        ..Quirks::sshfs()
    };
    let chunked = || Quirks {
        short_io: Some(4),
        ..vfat()
    };
    let epoch = SystemTime::UNIX_EPOCH;
    let sec = SystemTime::now().duration_since(epoch)?.as_secs() / 2 * 2;
    fn kclock() -> Duration {
        (super::super::super::copy_engine::clock_for_test() - Duration::from_millis(10))
            .duration_since(SystemTime::UNIX_EPOCH)
            .expect("ok")
    }
    for (base, offset_ms, rw, exp_reread) in [
        (vfat(), 500i64, Rw::Deleting, true),
        (exfat_f(), 500, Rw::RenamedOver, true),
        (vfat(), 500, Rw::Comparing, true),
        (vfat(), 500, Rw::Grown, true),
        (chunked(), 500, Rw::ChunkCompared, true),
        (vfat(), 500, Rw::ClockSetBack, false),
        (vfat(), 3_600_000, Rw::Never, false),
        (sshfs_c(), -3_600_000, Rw::Never, true),
        (Quirks::ext4(), 500, Rw::Never, false),
    ] {
        let (_r, folder) = mk_folder()?;
        let file = folder.join("a.txt");
        fs::write(&file, b"original")?;
        let frac = match base.mount_type {
            Some(("ext4", _)) => 250_000_000,
            Some(("fuseblk", _)) => 500_000_000,
            _ => 0,
        };
        set_times(&file, sec, frac)?;
        let _clk = ClockGuard::set(
            epoch + Duration::from_millis(u64::try_from(i64::try_from(sec)? * 1000 + offset_ms)?),
        );
        let mk_rw = |data: &'static [u8]| -> Racer {
            let p = file.clone();
            Box::new(move || {
                fs::write(&p, data).expect("ok");
                set_times(&p, sec, frac).expect("ok");
            })
        };
        let sel_file = rw == Rw::Comparing;
        let q = match rw {
            Rw::Never => base,
            Rw::Deleting => Quirks {
                before: vec![(Op::OpenDir, "folder", 1, mk_rw(b"ORIGINAL"))],
                ..base
            },
            Rw::Comparing => Quirks {
                before: vec![(Op::OpenSource, "a.txt", 1, mk_rw(b"ORIGINAL"))],
                ..base
            },
            Rw::Grown => Quirks {
                before: vec![
                    (Op::Read, "a.txt", 0, mk_rw(b"original, grown")),
                    (Op::OpenDir, "folder", 1, mk_rw(b"ORIGINAL, GROWN")),
                ],
                ..base
            },
            Rw::RenamedOver => {
                let (p, sv) = (file.clone(), folder.join(".a.txt.save"));
                q_after(base, Op::OpenSource, "a.txt", 1, move || {
                    fs::write(&sv, b"ORIGINAL").expect("ok");
                    set_times(&sv, sec, frac).expect("ok");
                    fs::rename(&sv, &p).expect("ok");
                })
            }
            Rw::ChunkCompared => {
                let p = file.clone();
                q_after(base, Op::Read, "a.txt", 3, move || {
                    std::os::unix::fs::FileExt::write_at(
                        &fs::OpenOptions::new().write(true).open(&p).expect("ok"),
                        b"ORIG",
                        0,
                    )
                    .expect("ok");
                    set_times(&p, kclock().as_secs() / 2 * 2, 0).expect("ok");
                })
            }
            Rw::ClockSetBack => q_before(base, Op::OpenDir, "folder", 1, move || {
                super::super::super::copy_engine::set_clock_for_test(Some(
                    epoch + Duration::from_secs(sec - 3600),
                ));
            }),
        };
        let item = if sel_file { &file } else { &folder };
        let (moved, rep, _, calls) = move_across(item, q)?;
        assert_eq!(
            fs::read(if sel_file { moved } else { moved.join("a.txt") })?,
            if rw == Rw::Grown {
                b"original, grown".as_slice()
            } else {
                b"original"
            }
        );
        if rw == Rw::Never {
            assert!(!item.exists() && rep.kept.is_empty());
        } else {
            assert_eq!(rep.kept, [kept(file.clone(), KC::Changed)]);
        }
        let reopened = calls
            .iter()
            .enumerate()
            .filter(|(_, c)| c.op == Op::OpenSource && c.names == ["a.txt"])
            .nth(1)
            .map(|(i, _)| i);
        let reread = reopened.is_some_and(|i| {
            calls[i..].iter().any(|c| {
                c.op == Op::Read && (c.names == ["a.txt"] || c.names == ["a.txt (deleted)"])
            })
        });
        assert_eq!(reread, exp_reread);
    }

    // 2. Kernel 6.12 vs 6.13 tick window, SMB FirstOnly hardlinks, vfat reused inode, growing compare, nested exFAT.
    for (kernel, base, after_ms, rewritten, reread) in [
        ((6, 12, 0), Quirks::ext4(), 5u64, true, true),
        ((6, 13, 0), Quirks::ext4(), 5, false, false),
        ((6, 13, 0), Quirks::nfs42(), 5, true, true),
    ] {
        let _k = KernelGuard::set(Some(kernel));
        let tick = SystemTime::now() - Duration::from_secs(1);
        let _c = ClockGuard::set(tick + Duration::from_millis(after_ms));
        let (_r, folder) = mk_folder()?;
        let file = folder.join("a.txt");
        fs::write(&file, b"original")?;
        let q = Quirks {
            before: if rewritten {
                vec![(Op::OpenDir, "folder", 1, rewrite(&file, b"ORIGINAL"))]
            } else {
                vec![]
            },
            coarse_clock: Some(tick),
            ..base
        };
        let (moved, rep, _, calls) = move_across(&folder, q)?;
        assert!(fs::read(moved.join("a.txt"))? == b"original" && rep.kept.is_empty() == !rewritten);
        assert_eq!(
            calls
                .iter()
                .filter(|c| c.op == Op::OpenSource && c.names == ["a.txt"])
                .count()
                > 1,
            reread
        );
    }

    let _k = KernelGuard::set(Some((6, 12, 0)));
    let (_r, folder) = mk_folder()?;
    fs::create_dir(folder.join("sub"))?;
    fs::write(folder.join("a"), b"linked")?;
    set_times(&folder.join("a"), an_hour_ago()?, 0)?;
    fs::hard_link(folder.join("a"), folder.join("sub/b"))?;
    fs::hard_link(folder.join("a"), folder.join("sub/c"))?;
    let (moved, rep, _, _) = move_across(
        &folder,
        Quirks {
            name_opens: NameOpens::FirstOnly,
            ..q_mt("cifs", "rw")
        },
    )?;
    assert!(rep == TransferReport::default() && fs::metadata(moved.join("a"))?.nlink() == 3);

    for (base, later_kept) in [
        (Quirks::ext4(), false),
        (
            Quirks {
                name_opens: NameOpens::OneAtATime,
                ..q_mt("cifs", "rw")
            },
            true,
        ),
    ] {
        let tick = SystemTime::now() - Duration::from_secs(1);
        let _clk = ClockGuard::set(tick);
        let (_r, folder) = mk_folder()?;
        fs::create_dir(folder.join("sub"))?;
        for (a, b) in [("x", "sub/y"), ("m", "sub/n")] {
            fs::write(folder.join(a), a)?;
            fs::hard_link(folder.join(a), folder.join(b))?;
        }
        let rw = folder.join("m");
        let (moved, rep, _, _) = move_across(
            &folder,
            Quirks {
                before: vec![(Op::OpenDir, "folder", 1, rewrite(&rw, b"M"))],
                coarse_clock: Some(tick),
                ..base
            },
        )?;
        assert_eq!(fs::read(moved.join("sub/n"))?, b"m");
        let left = kept_in_order(rep.kept);
        let pair = [folder.join("x"), folder.join("sub/y")];
        let later: Vec<_> = pair
            .iter()
            .filter(|n| left.iter().any(|i| i.location == Location::local(n)))
            .collect();
        let mut exp = vec![
            kept(folder.join("m"), KC::Changed),
            kept(folder.join("sub/n"), KC::Changed),
        ];
        exp.extend(later.iter().map(|n| kept((*n).clone(), KC::Changed)));
        assert!(
            later.len() == usize::from(later_kept)
                && left == kept_in_order(exp)
                && pair.iter().all(|n| n.exists() == later.contains(&n))
        );
    }

    let (_r, folder) = mk_folder()?;
    let f = folder.join("a.txt");
    fs::write(&f, b"original")?;
    let f2 = f.clone();
    let base = Quirks {
        ctime_is_mtime: true,
        reused_inodes: Some("a.txt"),
        ..q_mt("vfat", "rw")
    };
    let (_, rep, _, _) = move_across(
        &folder,
        q_before(base, Op::OpenDir, "folder", 1, move || {
            let b = fs::metadata(&f2).expect("ok");
            let o = f2.with_file_name("other");
            fs::write(&o, b"newfile!").expect("ok");
            put_times_back(&o, &b).expect("ok");
            fs::rename(&o, &f2).expect("ok");
            fq::recreated(&f2);
        }),
    )?;
    assert_eq!(rep.kept, [kept(f, KC::Changed)]);

    let (_r, folder) = mk_folder()?;
    let fg = folder.join("a.txt");
    fs::write(&fg, b"original")?;
    set_times(&fg, sec, 0)?;
    let _c = ClockGuard::set(epoch + Duration::from_secs(sec) + Duration::from_millis(500));
    let fg2 = fg.clone();
    let (_, rep, _, calls) = move_across(
        &folder,
        q_after(vfat(), Op::OpenSource, "a.txt", 1, move || {
            fs::OpenOptions::new()
                .write(true)
                .open(&fg2)
                .expect("ok")
                .set_len(64 << 20)
                .expect("ok");
        }),
    )?;
    let idx = calls
        .iter()
        .enumerate()
        .filter(|(_, c)| c.op == Op::OpenSource && c.names == ["a.txt"])
        .nth(1)
        .expect("ok")
        .0;
    assert!(
        rep.kept == [kept(fg, KC::Changed)]
            && calls[idx..]
                .iter()
                .filter(|c| c.op == Op::Read && c.names == ["a.txt"])
                .count()
                <= 2
    );

    let _k2 = KernelGuard::set(Some((6, 13, 0)));
    let (_r, s4, dst4) = dirs()?;
    let (f4, inner) = (s4.join("folder"), s4.join("folder/inner"));
    fs::create_dir_all(&inner)?;
    fs::write(f4.join("outer.txt"), b"outer")?;
    let fi = inner.join("a.txt");
    fs::write(&fi, b"original")?;
    set_times(&fi, sec, 500_000_000)?;
    let _c2 = ClockGuard::set(epoch + Duration::new(sec, 500_000_000) + Duration::from_millis(500));
    let fi2 = fi.clone();
    let outer = fq_at(
        &s4,
        q_before(Quirks::ext4(), Op::OpenDir, "folder", 1, move || {
            fs::write(&fi2, b"ORIGINAL").expect("ok");
            set_times(&fi2, sec, 500_000_000).expect("ok");
        }),
    );
    let calls_fn = outer.reader();
    let inner_base = Quirks {
        device_format: Some("exfat"),
        ctime_is_mtime: true,
        no_birth_time: true,
        ..q_mt("fuseblk", "rw")
    };
    let _inner = fq_at(
        &inner,
        q_before(inner_base, Op::OpenSource, "a.txt", 0, move || {
            let t0 = Instant::now();
            while !calls_fn()
                .iter()
                .any(|c| c.op == Op::Read && c.names == ["outer.txt"])
            {
                assert!(t0.elapsed() < Duration::from_secs(5));
                thread::sleep(Duration::from_millis(5));
            }
        }),
    );
    let _d4 = fq_at(&dst4, qd());
    assert_eq!(
        reported(&run_move(&dst4, &f4, TC::FailIfExists)).kept,
        [kept(fi, KC::Changed)]
    );

    // 3. Inode number comparisons (sshfs, cifs with/without serverino autodisable, replaced-alike).
    let cifs_q = || Quirks {
        mount_type: Quirks::cifs().mount_type,
        ..qd()
    };
    for (q, turned_off, replaced, kept_rel) in [
        (Quirks::sshfs(), false, false, None),
        (cifs_q(), false, false, Some("folder")),
        (cifs_q(), true, false, None),
        (cifs_q(), false, true, Some("folder/a.txt")),
    ] {
        let (root, src_dir, dst) = dirs()?;
        let folder = src_dir.join("folder");
        fs::create_dir_all(folder.join("sub"))?;
        fs::write(folder.join("a.txt"), b"a")?;
        fs::write(folder.join("sub/b.txt"), b"b")?;
        let arrival = root.path().join("arrival");
        if replaced {
            if !hard_linked(&folder.join("a.txt"), &src_dir.join("backup.txt"))? {
                continue;
            }
            fs::write(&arrival, b"z")?;
            let hour = an_hour_ago()?;
            set_times(&folder.join("a.txt"), hour, 123_456_789)?;
            set_times(&arrival, hour, 123_456_789)?;
        }
        let switched = Arc::new(AtomicBool::new(false));
        let evicted = [
            folder.clone(),
            folder.join("a.txt"),
            folder.join("sub"),
            folder.join("sub/b.txt"),
        ];
        let (sw2, at, probe, file, arr) = (
            switched.clone(),
            src_dir.clone(),
            root.path().join("probe"),
            folder.join("a.txt"),
            arrival.clone(),
        );
        let (mut sq, mut dq) = (q, qd());
        if !replaced && !turned_off {
            sq = q_before(sq, Op::OpenDir, "folder", 1, move || {
                for p in &evicted {
                    fq::renumbered(p);
                }
                sw2.store(true, Ordering::Release);
            });
        } else {
            dq = q_after(dq, Op::Rename, "folder", 0, move || {
                let ok = (!turned_off || fq::autodisable_serverino(&at))
                    && if !replaced {
                        evicted.iter().all(|p| fq::evict(p))
                    } else {
                        let b = fs::metadata(&file).expect("ok");
                        wait_later_ctime(&probe, &b);
                        fs::rename(&arr, &file).is_ok()
                    };
                sw2.store(ok, Ordering::Release);
            });
        }
        let _m = fq_pair(&src_dir, sq, &dst, dq);
        let ev = run_move(&dst, &folder, TC::FailIfExists);
        assert_pasted(&ev, "inodes");
        let exp: Vec<_> = kept_rel
            .map(|r| kept(src_dir.join(r), KC::Changed))
            .into_iter()
            .collect();
        assert!(switched.load(Ordering::Acquire) && reported(&ev).kept == exp);
    }

    // 4. Copies & symlinks renumbered afresh at destination.
    let _k = KernelGuard::set(Some((6, 13, 0)));
    let fail = TC::FailIfExists;
    let merge = TC::Merge;
    // change: 0=None, 1=Rewritten, 2=ReplacedWithinTick, 3=ReplacedAlike, 4=FolderReplaced
    for (base, item, conflict, change, deleted) in [
        (Quirks::sshfs(), "notes.txt", fail, 0, false),
        (Quirks::vfat(), "folder", fail, 0, true),
        (Quirks::exfat(), "folder", fail, 1, false),
        (Quirks::exfat_fuse(), "folder", fail, 2, false),
        (Quirks::exfat(), "folder", merge, 3, false),
        (Quirks::vfat(), "folder", merge, 4, false),
    ] {
        let tick = SystemTime::now() - Duration::from_secs(1);
        let _c = (change == 2).then(|| ClockGuard::set(tick));
        let cc = (change == 2).then_some(tick);
        let (root, sources, dst) = dirs()?;
        let (src, copy) = (sources.join(item), dst.join(item));
        let mut copied = vec![copy.clone()];
        let notes = if item == "folder" {
            fs::create_dir_all(src.join("sub"))?;
            fs::write(src.join("sub/b.txt"), b"b")?;
            copied.extend(["notes.txt", "sub", "sub/b.txt"].map(|p| copy.join(p)));
            src.join("notes.txt")
        } else {
            src.clone()
        };
        if conflict == TC::Merge {
            fs::create_dir(&copy)?;
            fs::write(copy.join("stays.txt"), b"stays")?;
        }
        fs::write(&notes, b"notes")?;
        let arrival = root.path().join("arrival");
        fs::write(&arrival, b"other")?;
        if matches!(change, 1 | 3) {
            let hour = an_hour_ago()?;
            set_times(&notes, hour, 0)?;
            set_times(&arrival, hour, 0)?;
        }
        let probe = root.path().join("probe");
        if change == 3 {
            wait_for_a_later_birth_time(&probe, &fs::metadata(&arrival)?);
        }
        if change == 4 {
            wait_for_a_later_birth_time(&probe, &fs::metadata(&copy)?);
        }
        let (rep_p, merged_p) = (
            if item == "folder" {
                copy.join("notes.txt")
            } else {
                copy.clone()
            },
            copy.clone(),
        );
        let dq = q_after(
            Quirks {
                rename_flags: Support::Supported,
                tmpfile: Support::Rejected(Errno::OPNOTSUPP),
                coarse_clock: cc,
                ..base
            },
            Op::Rename,
            if conflict == TC::Merge { "sub" } else { item },
            0,
            move || {
                match change {
                    1 => fs::write(&rep_p, b"NOTES").expect("ok"),
                    2 | 3 => fs::rename(&arrival, &rep_p).expect("ok"),
                    4 => {
                        fs::rename(&merged_p, merged_p.with_file_name("old")).expect("ok");
                        fs::create_dir(&merged_p).expect("ok");
                    }
                    _ => {}
                }
                for p in &copied {
                    fq::renumbered(p);
                }
            },
        );
        let _m = fq_pair(
            &sources,
            Quirks {
                coarse_clock: cc,
                ..Quirks::ext4()
            },
            &dst,
            dq,
        );
        let ev = run_move(&dst, &src, conflict);
        assert_pasted(&ev, "afresh");
        assert_eq!(!src.exists(), deleted);
        if !deleted {
            assert_eq!(reported(&ev).kept, [kept(src, KC::CopyGone)]);
        }
    }

    let sshfs_ren = Quirks {
        rename_flags: Support::Supported,
        ..Quirks::sshfs()
    };
    for (base, replaced) in [(sshfs_ren, true), (Quirks::sshfs(), false)] {
        let (root, sources, dst) = dirs()?;
        let (src, copy) = (sources.join("link"), dst.join("link"));
        symlink("orig", &src)?;
        let arrival = root.path().join("arrival");
        symlink("other", &arrival)?;
        let op = if matches!(base.rename_flags, Support::Rejected(_)) {
            Op::Symlink
        } else {
            Op::Rename
        };
        let c2 = copy.clone();
        let dq = q_after(
            Quirks {
                tmpfile: Support::Rejected(Errno::OPNOTSUPP),
                ..base
            },
            op,
            "link",
            0,
            move || {
                if replaced {
                    fs::rename(&arrival, &c2).expect("ok");
                }
                fq::renumbered(&c2);
            },
        );
        let _m = fq_pair(&sources, Quirks::ext4(), &dst, dq);
        let ev = run_move(&dst, &src, fail);
        if replaced {
            assert_eq!(reported(&ev).kept, [kept(src, KC::CopyGone)]);
        } else {
            assert!(
                fs::symlink_metadata(&src).is_err() && fs::read_link(&copy)? == Path::new("orig")
            );
        }
    }

    // 5. On exFAT, whose folders' birth times reset, another folder put in the copy's place
    //    before the source is deleted keeps the source.
    {
        let (_r, sources, dst) = dirs()?;
        let src = sources.join("empty_folder");
        fs::create_dir(&src)?;
        let copy = dst.join("empty_folder");
        let moved_aside = dst.join("old_empty_folder");
        let dq = q_after(
            Quirks {
                rename_flags: Support::Supported,
                tmpfile: Support::Rejected(Errno::OPNOTSUPP),
                ..Quirks::exfat()
            },
            Op::Rename,
            "empty_folder",
            0,
            move || {
                fs::rename(&copy, &moved_aside).expect("ok");
                fs::create_dir(&copy).expect("ok");
            },
        );
        let _m = fq_pair(&sources, Quirks::ext4(), &dst, dq);
        let ev = run_move(&dst, &src, fail);
        assert_pasted(&ev, "exfat replaced folder");
        assert!(
            src.is_dir(),
            "source folder must not be deleted when copy was replaced"
        );
        assert_eq!(reported(&ev).kept, [kept(src, KC::CopyGone)]);
    }
    Ok(())
}

fn wait_for_signal(signal: &(Mutex<bool>, Condvar), case: &str) {
    let (lock, cvar) = signal;
    let (done, _) = cvar
        .wait_timeout_while(lock.lock().expect("lock"), Duration::from_secs(5), |done| {
            !*done
        })
        .expect("wait");
    assert!(
        *done,
        "{case}: Role::First never finished before Role::Later"
    );
}

#[test]
fn hardlink_modified_between_first_and_later_keeps_all_source_links() -> Result<(), Box<dyn Error>>
{
    let _serial = serial()?;
    let hour = an_hour_ago()?;
    for (case, conflict, restore_mtime, coarse) in [
        ("modified", TC::FailIfExists, false, false),
        ("merge modified", TC::Merge, false, false),
        ("restored mtime", TC::FailIfExists, true, false),
        ("same coarse tick", TC::FailIfExists, false, true),
    ] {
        let tick = SystemTime::now() - Duration::from_secs(1);
        let _clk = coarse.then(|| ClockGuard::set(tick));
        let _k = coarse.then(|| KernelGuard::set(Some((6, 12, 0))));
        let (root, src_dir, dst) = dirs()?;
        let folder = src_dir.join("folder");
        fs::create_dir(&folder)?;
        if conflict == TC::Merge {
            fs::create_dir(dst.join("folder"))?;
        }
        let (link_a, link_b) = (folder.join("link-a"), folder.join("link-b"));
        fs::write(&link_a, b"old")?;
        if !coarse {
            set_times(&link_a, hour, 0)?;
        }
        fs::hard_link(&link_a, &link_b)?;

        let first_done = Arc::new((Mutex::new(false), Condvar::new()));
        let signal = first_done.clone();
        let dq = q_after(qd(), Op::Close, "link-*", 0, move || {
            *signal.0.lock().expect("lock") = true;
            signal.1.notify_all();
        });
        let (wait, target, probe) = (first_done, link_a.clone(), root.path().join("probe"));
        let new_bytes: &[u8] = if restore_mtime || coarse {
            b"new"
        } else {
            b"new-content"
        };
        let sq = q_before(
            Quirks {
                coarse_clock: coarse.then_some(tick),
                ..Quirks::ext4()
            },
            Op::OpenSource,
            "link-*",
            1,
            move || {
                wait_for_signal(&wait, case);
                let before = fs::metadata(&target).expect("before");
                if restore_mtime {
                    wait_later_ctime(&probe, &before);
                }
                fs::write(&target, new_bytes).expect("rewrite");
                if restore_mtime {
                    put_times_back(&target, &before).expect("restore mtime");
                }
            },
        );

        let _m = fq_pair(&src_dir, sq, &dst, dq);
        let ev = run_move(&dst, &folder, conflict);
        assert_pasted(&ev, case);

        let moved = dst.join("folder");
        let (dst_a, dst_b) = (moved.join("link-a"), moved.join("link-b"));
        assert!(
            fs::read(&dst_a)? == b"old"
                && fs::read(&dst_b)? == b"old"
                && fs::metadata(&dst_a)?.ino() == fs::metadata(&dst_b)?.ino(),
            "{case}: destination links should hold the copied bytes on one inode"
        );
        assert!(
            link_a.exists()
                && link_b.exists()
                && fs::read(&link_a)? == new_bytes
                && fs::read(&link_b)? == new_bytes,
            "{case}: both modified source hardlinks must be preserved"
        );
        assert_eq!(
            kept_in_order(reported(&ev).kept),
            [kept(link_a, KC::Changed), kept(link_b, KC::Changed)],
            "{case}: both source links must be reported kept as Changed"
        );
    }
    Ok(())
}

fn evict_staged_on_close(
    mut quirks: Quirks,
    copy: &Path,
    evicted: &Arc<AtomicUsize>,
    targets: &[(&'static str, &'static [&'static str])],
) -> Quirks {
    for &(name, rels) in targets {
        let (dir, count) = (copy.to_path_buf(), evicted.clone());
        quirks = q_after(quirks, Op::Close, name, 0, move || {
            for entry in fs::read_dir(&dir).expect("read destination") {
                let stage = entry.expect("stage entry").path();
                if stage.join(rels[0]).exists() {
                    for rel in rels {
                        fq::renumbered(&stage.join(rel));
                    }
                    count.fetch_add(1, Ordering::AcqRel);
                    return;
                }
            }
        });
    }
    quirks
}

#[test]
fn merge_move_on_vfat_preserves_copy_digest() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let epoch = SystemTime::UNIX_EPOCH;
    let sec = SystemTime::now().duration_since(epoch)?.as_secs() / 2 * 2;
    let _clk = ClockGuard::set(epoch + Duration::from_secs(sec) + Duration::from_millis(500));

    for (case, evict, overwrite) in [
        ("direct child overwritten", false, Some(("f", &b"XXXX"[..]))),
        (
            "nested child overwritten",
            false,
            Some(("sub/g", &b"YYYY"[..])),
        ),
        (
            "evicted direct child overwritten",
            true,
            Some(("f", &b"XXXX"[..])),
        ),
        (
            "evicted nested child overwritten",
            true,
            Some(("sub/g", &b"YYYY"[..])),
        ),
        ("evicted unmodified", true, None),
        ("unmodified", false, None),
    ] {
        let (_r, sources, dst) = dirs()?;
        let (src, copy) = (sources.join("folder"), dst.join("folder"));
        write_files(&src, &[("f", "orig"), ("sub/g", "deep")])?;
        write_files(&copy, &[("stays.txt", "stays")])?;
        for rel in ["f", "sub/g"] {
            set_times(&src.join(rel), sec, 0)?;
        }

        let hooked = Arc::new(AtomicBool::new(false));
        let h2 = hooked.clone();
        let target = overwrite.map(|(rel, bytes)| (copy.join(rel), bytes));
        let mut dq = q_after(Quirks::vfat(), Op::Rename, "sub", 0, move || {
            if let Some((path, bytes)) = &target {
                let before = fs::metadata(path).expect("metadata before overwrite");
                fs::write(path, bytes).expect("overwrite destination copy");
                put_times_back(path, &before).expect("restore mtime");
            }
            h2.store(true, Ordering::Release);
        });
        let evicted = Arc::new(AtomicUsize::new(0));
        if evict {
            dq = evict_staged_on_close(
                dq,
                &copy,
                &evicted,
                &[("f", &["f"]), ("g", &["sub/g", "sub"])],
            );
        }
        let _m = fq_pair(&sources, Quirks::ext4(), &dst, dq);
        let ev = run_move(&dst, &src, TC::Merge);
        assert_pasted(&ev, case);
        assert!(hooked.load(Ordering::Acquire), "{case}: rename hook ran");
        assert_eq!(
            evicted.load(Ordering::Acquire),
            if evict { 2 } else { 0 },
            "{case}: evicted"
        );

        if let Some((rel, bytes)) = overwrite {
            assert_eq!(fs::read(copy.join(rel))?, bytes, "{case}: copy overwritten");
            assert_eq!(fs::read(src.join("f"))?, b"orig", "{case}: src/f kept");
            assert_eq!(
                fs::read(src.join("sub/g"))?,
                b"deep",
                "{case}: src/sub/g kept"
            );
            assert_eq!(
                reported(&ev).kept,
                [kept(src, KC::CopyGone)],
                "{case}: kept as CopyGone"
            );
        } else {
            assert!(!src.exists(), "{case}: unmodified source deleted");
            assert!(
                reported(&ev).kept.is_empty(),
                "{case}: unmodified keeps nothing"
            );
            assert_files(
                &copy,
                &[("f", "orig"), ("sub/g", "deep"), ("stays.txt", "stays")],
                case,
            )?;
        }
    }
    Ok(())
}
