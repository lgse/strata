// SPDX-License-Identifier: MIT

use super::*;
use crate::app::{Browser, BrowserEvent};
use fq::{Aside, Silly};

fn aside_folder(target: &Path) -> io::Result<Option<String>> {
    Ok(names(target)?
        .into_iter()
        .find(|n| n.starts_with(".strata-merge-")))
}

fn merge_through_trash(
    src: &Path,
    dst: &Path,
    moving: bool,
    copy: CopyStep,
) -> (Result<(), glib::Error>, Vec<MergePlan>) {
    let (plans, on_merged) = recorded_plans();
    let res = block_on(merge_local_with(
        gf(src),
        gf(dst),
        moving,
        gio::Cancellable::new(),
        None,
        hooks(
            NamePolicy::default(),
            copy,
            Rc::new(trash_stage_overwrite),
            &on_merged,
        ),
    ));
    (res, plans.take())
}

fn reported_kept(events: &[OperationEvent]) -> Vec<KeptItem> {
    events
        .iter()
        .filter_map(|e| match e {
            OperationEvent::ItemsReported { report, .. } => Some(report.kept.clone()),
            _ => None,
        })
        .flatten()
        .collect()
}

fn merge_req(id: u64, dest: &Path, src: &Path, moving: bool) -> PasteRequest {
    paste_req(id, dest, vec![paste_item(src, TC::Merge)], moving)
}

#[test]
fn merge_without_trash_set_aside_rollback_flush_and_still_open() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    // 1. Set aside and remove after success across mounts & trash modes.
    for (trash, quirks, moving) in [
        (Trash::Unsupported, qd(), false),
        (Trash::FalseWithoutError, qd(), false),
        (Trash::Unsupported, Quirks::without_rename_flags(), true),
    ] {
        let (root, src, dst) = dirs()?;
        write_files(
            &src,
            &[
                ("sh.txt", "new"),
                ("nested/deep/sh.txt", "new d"),
                ("in.txt", "in"),
            ],
        )?;
        write_files(
            &dst,
            &[
                ("sh.txt", "old"),
                ("nested/deep/sh.txt", "old d"),
                ("nested/st.txt", "keep"),
            ],
        )?;
        let scope = fq_at(root.path(), Quirks { trash, ..quirks });
        let (res, plans) = merge_through_trash(&src, &dst, moving, real_copy());
        res?;
        assert!(scope.used_name(".strata-merge-*") && src.exists() == !moving);
        assert_files(
            &dst,
            &[
                ("sh.txt", "new"),
                ("nested/deep/sh.txt", "new d"),
                ("nested/st.txt", "keep"),
            ],
            "aside",
        )?;
        let (_, over, placed) = undo_parts(plans);
        assert!(
            over.is_empty()
                && placed.into_keys().collect::<Vec<_>>()
                    == if moving {
                        vec![]
                    } else {
                        vec![loc(dst.join("in.txt"))]
                    }
        );
    }

    // 2. Original put back when merge leaves nothing in its place (skipped socket, changing source, put-back failure/race).
    for row in ["left out", "kept at source", "put back fails", "name taken"] {
        let (_r, src, dst) = dirs()?;
        fs::create_dir(&src)?;
        write_files(&dst, &[("x", "original"), ("y", "kept")])?;
        let moving = row == "kept at source";
        let mut sq = qd();
        let _sock = if !moving {
            Some(std::os::unix::net::UnixListener::bind(src.join("x"))?)
        } else {
            fs::write(src.join("x"), b"in")?;
            let (p1, p2) = (src.join("x"), src.join("x"));
            sq = q_before(
                q_before(sq, Op::Read, "x", 0, move || {
                    fs::write(&p1, b"second").expect("ok")
                }),
                Op::Read,
                "x",
                1,
                move || fs::write(&p2, b"third").expect("ok"),
            );
            None
        };
        let mut dq = without_trash(qd());
        if row == "put back fails" {
            dq = q_fail(dq, Op::Rename, "x", 1, Errno::IO);
        } else if row == "name taken" {
            let p = dst.join("x");
            dq = q_before(dq, Op::Rename, "x", 1, move || {
                fs::write(&p, b"theirs").expect("ok")
            });
        }
        let _m = fq_pair(&src, sq, &dst, dq);
        let (res, _) = merge_through_trash(&src, &dst, moving, real_copy());
        if matches!(row, "put back fails" | "name taken") {
            let aside = aside_folder(&dst)?.ok_or("aside")?;
            let err = res.expect_err("put-back failure should fail merge");
            let msg = err.message();
            assert!(
                msg.contains(&aside)
                    && msg.contains("originals that could not be put back")
                    && !msg.contains("replaced originals could not be removed")
                    && fs::read(dst.join(&aside).join("x"))? == b"original",
                "{row}: unexpected error {msg:?}"
            );
            if row == "name taken" {
                assert_eq!(fs::read(dst.join("x"))?, b"theirs");
            }
        } else {
            res?;
            assert!(names(&dst)? == ["x", "y"] && fs::read(dst.join("x"))? == b"original");
        }
    }

    // 3. Still-open original reports kept aside folder (copy fails, no links, left out, replaced on nfs3 & cifs_posix).
    let no_links = Quirks {
        links: Support::Rejected(Errno::PERM),
        ..Quirks::nfs3()
    };
    let ed = Some("Text Editor");
    for (row, moving, orig, dq, holder) in [
        ("copy fails", false, "x", no_links, ed),
        ("left out", true, "sub/x", Quirks::nfs3(), ed),
        ("replaced", true, "x", Quirks::cifs_posix(), None),
    ] {
        let (root, sources, dst) = dirs()?;
        let (src, target) = (sources.join("run"), dst.join("run"));
        write_files(&src, &[("y.txt", "new y")])?;
        write_files(&target, &[(orig, "original")])?;
        fs::create_dir_all(src.join(orig).parent().expect("ok"))?;
        let (left_out, replaced, copy_fails) =
            (row == "left out", row == "replaced", row == "copy fails");
        let _sock = if left_out {
            match std::os::unix::net::UnixListener::bind(src.join(orig)) {
                Ok(s) => Some(s),
                Err(e) if matches!(Errno::from_io_error(&e), Some(Errno::PERM | Errno::IO)) => {
                    continue;
                }
                Err(e) => return Err(e.into()),
            }
        } else {
            fs::write(src.join(orig), b"incoming")?;
            None
        };
        let sq = if copy_fails {
            q_fail(qd(), Op::OpenSource, "x", 0, Errno::IO)
        } else {
            qd()
        };
        let listed = !matches!(
            dq.silly_rename,
            Some(Silly {
                aside: Aside::Unlisted(_),
                ..
            })
        );
        let linked_back =
            matches!(dq.links, Support::Supported) && base_links_keep_their_number(root.path())?;
        let holder_val = holder.map(|h| crate::services::Holder::Program(h.into()));
        let _m = fq_pair(
            &sources,
            sq,
            &dst,
            without_trash(Quirks {
                holder: holder_val.clone(),
                ..dq
            }),
        );
        let _clk = ClockGuard::set(SystemTime::now());
        let _held = hold(&target.join(orig));
        let events = Rc::new(RefCell::new(Vec::new()));
        let em = events.clone();
        let _op = LocalOperationProvider.paste(
            merge_req(1729, &dst, &src, moving),
            Rc::new(move |e| em.borrow_mut().push(e)),
        );
        drive_until_transfer_settles(&events);
        let ev = events.take();
        let folder = aside_folder(&target)?;
        assert_eq!(folder.is_none(), !replaced && !linked_back, "{row}");
        let cause = match holder_val {
            None if !listed => KeptCause::Undeletable(Errno::ACCESS.raw_os_error()),
            h => KeptCause::StillOpen(h),
        };
        let mut exp: Vec<_> = folder
            .as_deref()
            .map(|f| KeptItem {
                location: loc(target.join(f)),
                cause,
            })
            .into_iter()
            .collect();
        if left_out {
            exp.push(KeptItem {
                location: loc(src.join(orig)),
                cause: KeptCause::Skipped(crate::services::SpecialKind::Socket),
            });
        }
        assert!(
            reported_kept(&ev) == exp
                && fs::read(target.join(orig))?
                    == if replaced {
                        b"incoming".as_slice()
                    } else {
                        b"original"
                    }
        );
        assert_eq!(
            matches!(
                terminal_transfer(&ev),
                Some(OperationEvent::TransferFailed { .. })
            ),
            copy_fails
        );
    }

    // 4. Failed merge without Trash puts back what it can & names the rest; failed aside rolls back before copy.
    let (root, src, dst) = dirs()?;
    write_files(&src, &[("a.txt", "new a"), ("b.txt", "new b")])?;
    write_files(
        &dst,
        &[
            ("a.txt", "old a"),
            ("b.txt", "old b"),
            ("stays.txt", "keep"),
        ],
    )?;
    let _s = fq_at(root.path(), without_trash(qd()));
    let step: CopyStep = Rc::new(|_, t, _, _| {
        Box::pin(async move {
            fs::write(t.path().expect("ok").join("a.txt"), b"partial").map_err(io_error)?;
            Err(glib::Error::new(
                gio::IOErrorEnum::Failed,
                "injected copy failure",
            ))
        })
    });
    let (res, plans) = merge_through_trash(&src, &dst, false, step);
    let aside = aside_folder(&dst)?.ok_or("aside")?;
    let err = res.expect_err("err");
    assert!(
        err.message().contains(&aside)
            && err.message().contains("injected copy failure")
            && plans.iter().all(|p| p.overwritten.is_empty())
    );
    assert_files(
        &dst,
        &[
            (&format!("{aside}/a.txt"), "old a"),
            ("a.txt", "partial"),
            ("b.txt", "old b"),
            ("stays.txt", "keep"),
        ],
        "fail",
    )?;

    for case in ["no placement", "second aside fails"] {
        let (root, src, dst) = dirs()?;
        let orig = [("a.txt", "oa"), ("b.txt", "ob")];
        write_files(&src, &[("a.txt", "na"), ("b.txt", "nb")])?;
        write_files(&dst, &orig)?;
        let q = if case == "no placement" {
            Quirks::without_placement()
        } else {
            q_fail(qd(), Op::Rename, "*", 1, Errno::IO)
        };
        let scope = fq_at(root.path(), without_trash(q));
        if case == "second aside fails" {
            let nr = probe(
                &System,
                fs::File::open(root.path())?.as_fd(),
                true,
                false,
                false,
            )?
            .no_replace;
            learn_mount_capability(scope.key(), |c| c.no_replace = nr);
        }
        let copied = Rc::new(Cell::new(false));
        let c2 = copied.clone();
        let (res, plans) = merge_through_trash(
            &src,
            &dst,
            false,
            Rc::new(move |_, _, _, _| {
                c2.set(true);
                Box::pin(async { Ok(MergeCopied::default()) })
            }),
        );
        assert!(
            res.expect_err("err").message().contains("out of the way")
                && !copied.get()
                && plans.iter().all(|p| p.overwritten.is_empty())
        );
        assert_files(&dst, &orig, case)?;
    }

    // 5. Flushed merge move keeps sources if published entries vanish/replaced; failed flush leaves aside & source.
    for (missing, replaced) in [("nested", true), ("nested/a (1).txt", false)] {
        let root = tempfile::tempdir()?;
        let (src, dst) = (
            root.path().join("sources/target"),
            root.path().join("destination"),
        );
        let target = dst.join("target");
        write_files(&src, &[("nested/a.txt", "in")])?;
        fs::create_dir_all(target.join("nested"))?;
        let mut q = without_trash(qd());
        if missing.ends_with("(1).txt") {
            let taken = target.join("nested/a.txt");
            q = q_before(q, Op::Rename, "a.txt", 0, move || {
                fs::write(&taken, b"arrival").expect("ok")
            });
        }
        let gone = target.join(missing);
        q = q_before(q, Op::SyncFs, "*", 0, move || {
            if gone.is_dir() {
                fs::remove_dir_all(&gone).expect("ok");
                if replaced {
                    fs::create_dir(&gone).expect("ok");
                }
            } else {
                fs::remove_file(&gone).expect("ok");
            }
        });
        let _q = fq_at(root.path(), q);
        let ev = run_paste(merge_req(1619, &dst, &src, true));
        assert!(
            reported_kept(&ev)
                == [KeptItem {
                    location: loc(&src),
                    cause: KeptCause::CopyGone
                }]
                && fs::read(src.join("nested/a.txt"))? == b"in"
        );
    }
    let (root, src, dst) = dirs()?;
    write_files(&src, &[("shared.txt", "new")])?;
    write_files(&dst, &[("shared.txt", "old")])?;
    let seen = Arc::new(AtomicBool::new(false));
    let (s2, d2) = (seen.clone(), dst.clone());
    let q = q_fail(
        q_before(without_trash(qd()), Op::SyncFs, "*", 0, move || {
            s2.store(
                aside_folder(&d2).is_ok_and(|f| f.is_some()),
                Ordering::Release,
            )
        }),
        Op::SyncFs,
        "*",
        0,
        Errno::IO,
    );
    let _q = fq_at(root.path(), q);
    let (res, _) = merge_through_trash(&src, &dst, true, real_copy());
    let aside = aside_folder(&dst)?.ok_or("aside")?;
    let err = res.expect_err("err");
    assert!(
        seen.load(Ordering::Acquire)
            && fs::read(dst.join("shared.txt"))? == b"new"
            && err.message().contains(&aside)
            && err.message().contains("writes may still be pending")
            && fs::read(src.join("shared.txt"))? == b"new"
    );
    Ok(())
}

#[test]
fn merge_and_replace_undo_comparison_coarse_ticks_and_cancellation() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    // 1. Merge undo deletes only what stayed unchanged (untouched, linked, edited, touched, replaced).
    for change in ["untouched", "linked", "edited", "touched", "replaced"] {
        let (root, src, dst) = dirs()?;
        write_files(&src, &[("docs/a.txt", "in a"), ("docs/b.txt", "in b")])?;
        if change == "linked" {
            fs::remove_file(src.join("docs/b.txt"))?;
            fs::hard_link(src.join("docs/a.txt"), src.join("docs/b.txt"))?;
        }
        write_files(
            &dst,
            &[
                ("docs/a.txt", "old a"),
                ("docs/b.txt", "old b"),
                ("docs/stays.txt", "keep"),
            ],
        )?;
        let (stage, _) = rename_stage(root.path().join("staging"));
        let (plans, on_merged) = recorded_plans();
        merge_staged(&src, &dst, stage, &on_merged)?;
        let (a, b) = (dst.join("docs/a.txt"), dst.join("docs/b.txt"));
        match change {
            "linked" => assert_eq!(fs::metadata(&a)?.nlink(), 2),
            "edited" => fs::write(&a, b"edited")?,
            "touched" => set_times(&a, 1_000_000_000, 0)?,
            "replaced" => {
                let m = fs::metadata(&a)?;
                let other = a.with_file_name("a.new");
                fs::write(&other, fs::read(&a)?)?;
                set_times(
                    &other,
                    u64::try_from(m.mtime())?,
                    u32::try_from(m.mtime_nsec())?,
                )?;
                fs::rename(&other, &a)?;
            }
            _ => {}
        }
        let ev = run_undo(
            undo_parts(plans.take()),
            staged_map(
                root.path(),
                &[("a.txt", &a, b"old a"), ("b.txt", &b, b"old b")],
            )?,
        );
        assert_files(
            &dst,
            &[("docs/b.txt", "old b"), ("docs/stays.txt", "keep")],
            change,
        )?;
        if matches!(change, "untouched" | "linked") {
            assert!(fs::read(&a)? == b"old a" && kept_in_trash(&ev).is_empty());
        } else {
            assert!(
                fs::read(&a)?
                    == if change == "edited" {
                        b"edited".as_slice()
                    } else {
                        b"in a"
                    }
                    && restored(&ev) == Some(vec![loc(&b)])
            );
            assert_kept_in_trash(&ev, (&trash_in(root.path()), "a.txt"), &a);
        }
    }

    // 2. Replace undo deletes placed item only if unchanged; handles undeletable & still-open i18n errors.
    for (dir, change) in [
        (false, "untouched"),
        (false, "edited"),
        (true, "added"),
        (true, "undeletable"),
        (true, "still open"),
    ] {
        let (root, src, dst) = dirs()?;
        if dir {
            write_files(&src, &[("a.txt", "new a"), ("sub/b.txt", "new b")])?;
            write_files(&dst, &[("old.txt", "old")])?;
        } else {
            fs::write(&src, b"new")?;
            fs::write(&dst, b"old")?;
        }
        let replaced = RefCell::new(None);
        block_on(replace_local_with(
            gf(&src),
            gf(&dst),
            false,
            gio::Cancellable::new(),
            None,
            super::super::super::Copying::default(),
            &|orig, p| *replaced.borrow_mut() = Some((orig, p)),
        ))?;
        let Some((ReplacedOriginal::Trashed(_), Some(placed))) = replaced.take() else {
            return Err("not replaced via Trash".into());
        };
        match (dir, change) {
            (false, "edited") => fs::write(&dst, b"edited")?,
            (true, "added") => fs::write(dst.join("sub/c.txt"), b"added")?,
            _ => {}
        }
        let original = if dir {
            staged_trash_folder(root.path(), "target", &dst, &[("old.txt", "old")])?
        } else {
            staged_trash_fixture(root.path(), "target", &dst, b"old")?
        };
        let _uq = match change {
            "undeletable" => Some(fq_at(
                root.path(),
                q_fail(qd(), Op::Unlink, "a.txt", 0, Errno::ACCESS),
            )),
            "still open" => Some(fq_at(
                root.path(),
                Quirks {
                    silly_rename: Some(Silly::nfs()),
                    holder: Some(crate::services::Holder::Program("Text Editor".into())),
                    ..q_mt("nfs4", "rw,vers=4.2")
                },
            )),
            _ => None,
        };
        let _clk = (change == "still open").then(|| ClockGuard::set(SystemTime::now()));
        let _held = (change == "still open").then(|| hold(&dst.join("sub/b.txt")));
        let (loc, trash) = (loc(&dst), trash_in(root.path()));
        let undo = || {
            run_undo(
                (
                    vec![],
                    vec![loc.clone()],
                    HashMap::from([(loc.clone(), placed.clone())]),
                ),
                staged_lookup(HashMap::from([(dst.clone(), original.clone())])),
            )
        };
        let ev = undo();
        match change {
            "still open" => {
                let Some(OperationEvent::CompletedWithErrors { message, .. }) = ev.last() else {
                    panic!("{ev:?}")
                };
                let expected = rust_i18n::t!(
                    "Could not delete “%{name}”: %{error}",
                    name = "sub",
                    error = rust_i18n::t!(
                        "A file in it is still open in %{program}. Close it there and try again.",
                        program = "Text Editor"
                    )
                );
                assert!(
                    message.contains(&*expected) && trash.join("info/target.trashinfo").exists()
                );
            }
            "undeletable" => {
                let Some(OperationEvent::CompletedWithErrors { message, .. }) = ev.last() else {
                    panic!("{ev:?}")
                };
                let denied = crate::services::io_error_detail(&io::Error::from_raw_os_error(
                    Errno::ACCESS.raw_os_error(),
                ));
                assert!(message.contains(&*rust_i18n::t!(
                    "Could not delete “%{name}”: %{error}",
                    name = "a.txt",
                    error = denied
                )));
                assert!(restored(&undo()) == Some(vec![loc]) && names(&dst)? == ["old.txt"]);
            }
            "untouched" => {
                assert!(
                    restored(&ev) == Some(vec![loc])
                        && fs::read(if dir {
                            dst.join("old.txt")
                        } else {
                            dst.clone()
                        })? == b"old"
                        && !trash.join("info/target.trashinfo").exists()
                );
            }
            _ => {
                assert_eq!(restored(&ev), Some(vec![]));
                assert_kept_in_trash(&ev, (&trash, "target"), &dst);
            }
        }
    }

    // 3. Merge undo compares placed items across cifs/vfat coarse ticks & handles cancellation during compare.
    let epoch = SystemTime::UNIX_EPOCH;
    let sec = SystemTime::now().duration_since(epoch)?.as_secs() / 2 * 2;
    let coarse = || Quirks {
        ctime_is_mtime: true,
        ..Quirks::vfat()
    };
    for (quirks, change, undone) in [
        (q_mt("cifs", "rw,vers=3.1.1"), "evicted", true),
        (q_mt("cifs", "rw,vers=3.1.1,serverino"), "evicted", false),
        (coarse(), "rewritten", false),
        (
            q_fail(coarse(), Op::OpenSource, "merged.txt", 0, Errno::ACCESS),
            "unread",
            false,
        ),
    ] {
        let _clk = ClockGuard::set(epoch + Duration::from_secs(sec) + Duration::from_millis(500));
        let root = tempfile::tempdir()?;
        let merged = root.path().join("merged.txt");
        fs::write(&merged, b"merged")?;
        set_times(&merged, sec, 0)?;
        let _s = fq_at(root.path(), quirks);
        let placed = placed_now(&[&merged]);
        if change == "evicted" {
            fq::renumbered(&merged);
        } else if change == "rewritten" {
            fs::write(&merged, b"MERGED")?;
            set_times(&merged, sec, 0)?;
        }
        let ev = run_undo(
            (vec![], vec![loc(&merged)], placed),
            staged_map(root.path(), &[("merged.txt", &merged, b"original")])?,
        );
        assert!(restored(&ev).is_some());
        if undone {
            assert!(fs::read(&merged)? == b"original" && kept_in_trash(&ev).is_empty());
        } else {
            assert_ne!(fs::read(&merged)?, b"original");
            assert_kept_in_trash(&ev, (&trash_in(root.path()), "merged.txt"), &merged);
        }
    }
    let _clk = ClockGuard::set(epoch + Duration::from_secs(sec) + Duration::from_millis(500));
    let root = tempfile::tempdir()?;
    let [merged, edited] = ["merged.txt", "edited.txt"].map(|n| root.path().join(n));
    for p in [&merged, &edited] {
        fs::write(p, b"merged")?;
        set_times(p, sec, 0)?;
    }
    let c = gio::Cancellable::new();
    let c2 = c.clone();
    let _s = fq_at(
        root.path(),
        q_before(coarse(), Op::OpenSource, "merged.txt", 1, move || {
            c2.cancel()
        }),
    );
    let placed = placed_now(&[&merged, &edited]);
    fs::write(&edited, b"edited")?;
    let ev = undo_merge(
        1616,
        (vec![], vec![loc(&edited), loc(&merged)], placed),
        c,
        staged_map(
            root.path(),
            &[
                ("edited.txt", &edited, b"original"),
                ("merged.txt", &merged, b"original"),
            ],
        )?,
    );
    assert!(
        cancel_outcome(&ev, "compare") == [vec![loc(&edited)], vec![], vec![loc(&merged)]]
            && fs::read(&merged)? == b"merged"
    );
    Ok(())
}

#[test]
fn no_trash_undo_created_items_paste_copies_and_recording_budgets() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    // 1. Created items deleted without Trash only when unchanged; with Trash trashed even if edited.
    for (change, trash) in [
        ("untouched", Trash::Unsupported),
        ("edited", Trash::Unsupported),
        ("added", Trash::Unsupported),
        ("edited", Trash::Supported),
    ] {
        let (root, src, dst) = dirs()?;
        write_files(
            &src,
            &[
                ("docs/new.txt", "in"),
                ("docs/sub/a.txt", "a"),
                ("docs/sub/b.txt", "b"),
            ],
        )?;
        write_files(&dst, &[("docs/stays.txt", "keep")])?;
        let _scope = fq_at(root.path(), Quirks { trash, ..qd() });
        let (merged, plans) = merge_through_trash(&src, &dst, false, real_copy());
        merged?;
        let (file, folder) = (dst.join("docs/new.txt"), dst.join("docs/sub"));
        if change == "edited" {
            fs::write(&file, b"ed")?;
            fs::write(folder.join("a.txt"), b"ed")?;
        } else if change == "added" {
            fs::write(folder.join("c.txt"), b"add")?;
        }
        let ev = run_undo(undo_parts(plans), no_staged());
        let kept_exp: Vec<&Path> = match (change, trash) {
            (_, Trash::Supported) | ("untouched", _) => vec![],
            ("added", _) => vec![&folder],
            _ => vec![&file, &folder],
        };
        let mut got_kept = kept_items(&ev);
        got_kept.sort_by_key(Location::display_name);
        assert!(
            file.exists() == kept_exp.contains(&file.as_path())
                && folder.exists() == kept_exp.contains(&folder.as_path())
        );
        assert_eq!(
            got_kept,
            kept_exp.iter().map(Location::local).collect::<Vec<_>>()
        );
        if matches!(trash, Trash::Supported) {
            assert_eq!(trashed_items(&ev).len(), 2);
        } else if kept_exp.is_empty() {
            assert!(matches!(ev.last(), Some(OperationEvent::Restored { .. })));
        } else {
            let Some(OperationEvent::CompletedWithErrors { message, .. }) = ev.last() else {
                panic!("{ev:?}")
            };
            assert!(message.contains(&crate::i18n::tr(
                "It was kept, as it may have changed since it was copied"
            )));
        }
    }

    // 2. Paste-copied items raced before recording are kept; concurrent dir addition fails NOTEMPTY.
    let (root, sources, dst) = dirs()?;
    write_files(
        &sources,
        &[
            ("notes.txt", "n"),
            ("docs/new.txt", "in"),
            ("keep.txt", "in k"),
            ("plain/a.txt", "a"),
        ],
    )?;
    write_files(&dst, &[("docs/stays.txt", "keep"), ("keep.txt", "orig k")])?;
    let mut q = without_trash(Quirks {
        tmpfile: Support::Rejected(Errno::OPNOTSUPP),
        ..qd()
    });
    for (name, rel) in [("notes.txt", "notes.txt"), ("plain", "plain/a.txt")] {
        let over = dst.join(rel);
        q = q_after(q, Op::Rename, name, 0, move || {
            fs::write(&over, b"concurrent").expect("ok")
        });
    }
    let _s = fq_at(root.path(), q);
    let items = [
        ("notes.txt", TC::FailIfExists),
        ("docs", TC::Merge),
        ("keep.txt", TC::KeepBoth),
        ("plain", TC::FailIfExists),
    ]
    .map(|(n, c)| paste_item(sources.join(n), c))
    .into();
    let mut parts = UndoParts::default();
    for ev in run_paste(paste_req(1619, &dst, items, false)) {
        match ev {
            OperationEvent::TransferProgress {
                created_location, ..
            } => parts.0.extend(created_location),
            OperationEvent::Merged {
                created, placed, ..
            } => {
                parts.0.extend(created);
                parts.2.extend(placed);
            }
            _ => {}
        }
    }
    let undone = run_undo(parts, no_staged());
    let mut got_kept = kept_items(&undone);
    got_kept.sort_by_key(Location::display_name);
    assert!(
        names(&dst)? == ["docs", "keep.txt", "notes.txt", "plain"]
            && names(&dst.join("docs"))? == ["stays.txt"]
            && got_kept == [loc(dst.join("notes.txt")), loc(dst.join("plain"))]
    );
    let root = tempfile::tempdir()?;
    let folder = root.path().join("sub");
    write_files(&folder, &[("a.txt", "a"), ("b.txt", "b")])?;
    let placed = placed_now(&[&folder]);
    let added = folder.join("c.txt");
    let _s = fq_at(
        root.path(),
        q_after(without_trash(qd()), Op::Unlink, "a.txt", 0, move || {
            fs::write(&added, b"c").expect("ok")
        }),
    );
    let ev = run_undo((vec![loc(&folder)], vec![], placed), no_staged());
    let Some(OperationEvent::CompletedWithErrors {
        deleted_locations,
        message,
        ..
    }) = ev.last()
    else {
        panic!("{ev:?}")
    };
    let ne = crate::services::io_error_detail(&io::Error::from_raw_os_error(
        Errno::NOTEMPTY.raw_os_error(),
    ));
    assert!(
        names(&folder)? == ["c.txt"]
            && deleted_locations.is_empty()
            && message.contains(&super::super::super::item_error("sub", &ne))
    );

    // 3. Recording tick cutoff, cancel during recording, and entry budget limits.
    let epoch = SystemTime::UNIX_EPOCH;
    let sec = SystemTime::now().duration_since(epoch)?.as_secs() / 2 * 2;
    let _clk = ClockGuard::set(epoch + Duration::from_secs(sec) + Duration::from_millis(500));
    let root = tempfile::tempdir()?;
    let arch = root.path().join("archive.zip");
    fs::write(&arch, b"0123456789abcdef")?;
    set_times(&arch, sec, 0)?;
    let past = epoch + Duration::from_secs(sec + 3);
    let read_on = Arc::new(AtomicBool::new(false));
    let r2 = read_on.clone();
    let base = Quirks {
        ctime_is_mtime: true,
        short_io: Some(4),
        ..Quirks::vfat()
    };
    let q = q_before(
        q_before(base, Op::Read, "archive.zip", 1, move || {
            super::super::super::copy_engine::set_clock_for_test(Some(past))
        }),
        Op::Read,
        "archive.zip",
        2,
        move || r2.store(true, Ordering::Release),
    );
    let _s = fq_at(root.path(), q);
    let placed = placed_now(&[&arch]);
    assert!(!read_on.load(Ordering::Acquire));
    fs::write(&arch, b"0123XXXX89abcdef")?;
    set_times(&arch, sec, 0)?;
    let orig = staged_trash_fixture(root.path(), "archive.zip", &arch, b"original")?;
    let ev = run_undo(
        (vec![], vec![loc(&arch)], placed),
        staged_lookup(HashMap::from([(arch.clone(), orig)])),
    );
    assert!(fs::read(&arch)? == b"0123XXXX89abcdef" && !kept_in_trash(&ev).is_empty());
    drop(_s);

    let p = root.path().join("placed");
    write_files(&p, &[("a.txt", "a"), ("sub/b.txt", "b")])?;
    let c = gio::Cancellable::new();
    let c2 = c.clone();
    let _s = fq_at(
        root.path(),
        q_before(qd(), Op::Stat, "sub", 0, move || c2.cancel()),
    );
    let rec = block_on(super::super::super::copy_engine::placed(
        p.clone(),
        super::super::super::copy_engine::placed_budget(),
        &c,
    ));
    let p_loc = loc(&p);
    let orig = staged_trash_fixture(root.path(), "placed", &p, b"original")?;
    let ev = run_undo(
        (
            vec![],
            vec![p_loc.clone()],
            rec.map(|r| HashMap::from([(p_loc, r)])).unwrap_or_default(),
        ),
        staged_lookup(HashMap::from([(p.clone(), orig)])),
    );
    assert_eq!(kept_in_trash(&ev), changed_after(&p));
    drop(_s);

    // Budget limits: oversized created tree leaves budget to siblings + multi-merge cap + trash-available skip.
    let _lim = PlacedEntriesGuard::set(3);
    let (root2, src, dst) = dirs()?;
    write_files(
        &src,
        &[
            ("big/1.txt", "1"),
            ("big/2.txt", "2"),
            ("big/3.txt", "3"),
            ("z.txt", "z"),
        ],
    )?;
    write_files(&dst, &[("stays.txt", "keep")])?;
    let _s = fq_at(root2.path(), without_trash(qd()));
    let (m, plans) = merge_through_trash(&src, &dst, false, real_copy());
    m?;
    let parts = undo_parts(plans);
    assert_eq!(placed_paths(&parts.2), [dst.join("z.txt")]);
    let ev = run_undo(parts, no_staged());
    assert!(!dst.join("z.txt").exists() && kept_items(&ev) == [loc(dst.join("big"))]);
    for overwrites in [true, false] {
        let (root3, src, dst) = dirs()?;
        write_files(
            &src,
            &[
                ("big/1.txt", "1"),
                ("big/2.txt", "2"),
                ("big/3.txt", "3"),
                ("z.txt", "in z"),
            ],
        )?;
        write_files(&dst, &[("stays.txt", "keep")])?;
        let z = dst.join("z.txt");
        if overwrites {
            fs::write(&z, b"old z")?;
        }
        let _s = (!overwrites).then(|| {
            fq_at(
                root3.path(),
                Quirks {
                    trash: Trash::Refused,
                    ..qd()
                },
            )
        });
        let (stage, _) = rename_stage(root3.path().join("staging"));
        let (plans, on_merged) = recorded_plans();
        merge_staged(&src, &dst, stage, &on_merged)?;
        let parts = undo_parts(plans.take());
        assert_eq!(
            placed_paths(&parts.2),
            if overwrites { vec![z] } else { vec![] }
        );
    }
    drop(_lim);

    let _lim = PlacedEntriesGuard::set(1);
    let (root3, sources, dst) = dirs()?;
    write_files(&sources, &[("a/first.txt", "1"), ("b/second.txt", "2")])?;
    write_files(&dst, &[("a/stays.txt", "k"), ("b/stays.txt", "k")])?;
    let _s = fq_at(root3.path(), without_trash(qd()));
    let items = ["a", "b"]
        .map(|n| paste_item(sources.join(n), TC::Merge))
        .into();
    let placed: HashMap<_, _> = run_paste(paste_req(1618, &dst, items, false))
        .into_iter()
        .filter_map(|e| match e {
            OperationEvent::Merged { placed, .. } => Some(placed),
            _ => None,
        })
        .flatten()
        .collect();
    assert_eq!(placed_paths(&placed), [dst.join("a/first.txt")]);
    drop(_lim);

    // vfat renumbers a staged entry when it is renamed into place; the merge still records it
    // for Undo.
    for is_dir in [false, true] {
        let (_r, sources, dst) = dirs()?;
        let name = if is_dir { "sub" } else { "notes.txt" };
        if is_dir {
            write_files(&sources, &[("a/sub/child.txt", "hello")])?;
        } else {
            write_files(&sources, &[("a/notes.txt", "hello")])?;
        }
        write_files(&dst, &[("a/stays.txt", "keep")])?;
        let published = dst.join("a").join(name);
        let published_child = published.join("child.txt");
        let dq = without_trash(q_after(
            Quirks {
                tmpfile: Support::Rejected(Errno::OPNOTSUPP),
                ..Quirks::vfat()
            },
            Op::Rename,
            name,
            0,
            move || {
                fq::renumbered(&published);
                if is_dir {
                    fq::renumbered(&published_child);
                }
            },
        ));
        let _m = fq_pair(&sources, Quirks::ext4(), &dst, dq);
        let items = vec![paste_item(sources.join("a"), TC::Merge)];
        let placed: HashMap<_, _> = run_paste(paste_req(1619, &dst, items, false))
            .into_iter()
            .filter_map(|e| match e {
                OperationEvent::Merged { placed, .. } => Some(placed),
                _ => None,
            })
            .flatten()
            .collect();
        assert_eq!(
            placed_paths(&placed),
            [dst.join("a").join(name)],
            "vfat renumbered merge copy must keep undo snapshot (is_dir={is_dir})"
        );
    }
    Ok(())
}

struct Listing(bool);

impl crate::services::FileSource for Listing {
    fn validate_location(
        &self,
        l: &Location,
    ) -> Result<(), crate::services::LocationValidationError> {
        crate::adapters::LocalFileSource.validate_location(l)
    }
    fn validate_location_async(
        &self,
        l: Location,
        e: Rc<dyn Fn(Result<(), crate::services::LocationValidationError>)>,
    ) -> LoadHandle {
        crate::adapters::LocalFileSource.validate_location_async(l, e)
    }
    fn enumerate(
        &self,
        r: crate::services::DirectoryRequest,
        e: Rc<dyn Fn(crate::services::DirectoryEvent)>,
    ) -> LoadHandle {
        crate::adapters::LocalFileSource.enumerate(r, e)
    }
    fn start_watch(
        &self,
        r: crate::services::WatchRequest,
        n: Rc<dyn Fn(crate::services::DirectoryChange)>,
        rep: Rc<dyn Fn(crate::services::Watching)>,
    ) -> LoadHandle {
        if self.0 {
            crate::adapters::LocalFileSource.start_watch(r, n, rep)
        } else {
            rep(crate::services::Watching::Unavailable);
            LoadHandle::new(|| {})
        }
    }
}

fn pump_until(what: &str, done: impl Fn() -> bool) -> Result<(), String> {
    let (ctx, deadline) = (
        glib::MainContext::default(),
        Instant::now() + Duration::from_secs(10),
    );
    while !done() {
        if Instant::now() > deadline {
            return Err(format!("timed out waiting until {what}"));
        }
        ctx.iteration(false);
        thread::sleep(Duration::from_millis(1));
    }
    Ok(())
}

fn wait_ev(
    ev: &RefCell<Vec<BrowserEvent>>,
    what: &str,
    pred: impl Fn(&BrowserEvent) -> bool,
) -> Result<(), String> {
    pump_until(what, || ev.borrow().iter().any(&pred))
}

fn observed_browser(watched: bool) -> (Rc<Browser>, Rc<RefCell<Vec<BrowserEvent>>>) {
    let browser = Browser::new(Rc::new(Listing(watched)));
    browser.set_operation_provider(Rc::new(LocalOperationProvider));
    let events = Rc::new(RefCell::new(Vec::new()));
    let obs = events.clone();
    browser.observe(move |e| {
        obs.borrow_mut()
            .push(crate::test_support::operations::operation_event(e).clone())
    });
    (browser, events)
}

fn listed_names(browser: &Rc<Browser>) -> Vec<String> {
    let mut n = browser
        .with_column_entries(0, |es| {
            es.iter()
                .map(|e| e.display_name.clone())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    n.sort();
    n
}

#[test]
fn a_merge_undo_drops_from_view_only_what_it_removed() {
    crate::test_support::isolated_test(
        "adapters::local_operations::tests::merge::undo_cleanup::a_merge_undo_drops_from_view_only_what_it_removed",
        || check_viewed_undo_cases().expect("merge undo view"),
    );
}

fn check_viewed_undo_cases() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let sandbox = glib::user_data_dir()
        .parent()
        .ok_or("data dir")?
        .to_path_buf();
    for (failing, bg, watched) in [(false, false, false), (true, true, true)] {
        let root = tempfile::tempdir_in(glib::home_dir())?;
        let (src, folder) = (
            root.path().join("source"),
            root.path().join("destination/folder"),
        );
        let inc = [
            ("folder/a.txt", "in a"),
            ("folder/b.txt", "in b"),
            ("folder/c.txt", "in c"),
            ("folder/d.txt", "in d"),
            ("folder/new.txt", "new"),
        ];
        let orig = [
            ("a.txt", "orig a"),
            ("b.txt", "orig b"),
            ("c.txt", "orig c"),
            ("d.txt", "orig d"),
        ];
        write_files(&src, &inc)?;
        write_files(&folder, &orig)?;
        let q = if failing {
            q_fail(qd(), Op::Unlink, "c.txt", 0, Errno::ACCESS)
        } else {
            qd()
        };
        let _s = fq_at(&sandbox, q);
        let (browser, events) = observed_browser(watched);
        browser.transfer(
            loc(folder.parent().expect("ok")),
            vec![paste_item(src.join("folder"), TC::Merge)],
            false,
            false,
        );
        if bg {
            assert!(
                browser.background_file_operation(browser.last_started_operation().ok_or("op")?)
            );
        }
        wait_ev(&events, "merge", |e| {
            matches!(e, BrowserEvent::TransferCompleted)
        })?;
        fs::write(folder.join("b.txt"), "edited")?;
        fs::remove_file(folder.join("d.txt"))?;
        browser.navigate(loc(&folder));
        pump_until("list", || {
            listed_names(&browser) == ["a.txt", "b.txt", "c.txt", "new.txt"]
        })?;
        let (generation, created, over) = browser.pending_undo_merge().ok_or("undo")?;
        events.borrow_mut().clear();
        assert!(browser.undo_merge(generation, created, over));
        wait_ev(&events, "undo", |e| {
            matches!(e, BrowserEvent::RestorationFinished { .. })
        })?;
        assert_eq!(
            events
                .borrow()
                .iter()
                .any(|e| matches!(e, BrowserEvent::OperationCompletedWithErrors { .. })),
            failing
        );
        let after = [
            ("a.txt", "orig a"),
            ("b.txt", "edited"),
            ("c.txt", if failing { "in c" } else { "orig c" }),
            ("d.txt", "orig d"),
        ];
        assert_files(&folder, &after, "view")?;
        assert!(!folder.join("new.txt").exists());
        pump_until("view", || {
            listed_names(&browser) == ["a.txt", "b.txt", "c.txt", "d.txt"]
        })?;
        assert_eq!(
            browser.pending_undo_merge().map(|(_, c, o)| (c, o)),
            failing.then(|| (vec![], vec![loc(folder.join("c.txt"))]))
        );
    }
    Ok(())
}

#[test]
fn an_undo_never_brings_back_another_item_trashed_later_from_the_same_path() {
    crate::test_support::isolated_test(
        "adapters::local_operations::tests::merge::undo_cleanup::an_undo_never_brings_back_another_item_trashed_later_from_the_same_path",
        || check_never_brings_back_later_trashed().expect("undo trashed later"),
    );
}

fn check_never_brings_back_later_trashed() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    for merge in [false, true] {
        let root = tempfile::tempdir_in(glib::home_dir())?;
        let target = root.path().join("folder/report.txt");
        write_files(root.path(), &[("folder/report.txt", "original")])?;
        let (browser, events) = observed_browser(false);
        if !merge {
            browser.delete(vec![file_entry(&target)], false);
            wait_ev(&events, "del", |e| {
                matches!(e, BrowserEvent::DeletionFinished { .. })
            })?;
        } else {
            write_files(
                &root.path().join("incoming"),
                &[("folder/report.txt", "incoming")],
            )?;
            browser.transfer(
                loc(root.path()),
                vec![paste_item(root.path().join("incoming/folder"), TC::Merge)],
                false,
                false,
            );
            wait_ev(&events, "paste", |e| {
                matches!(e, BrowserEvent::TransferCompleted)
            })?;
        }
        let trash = glib::user_data_dir().join("Trash");
        let ours = fs::read_dir(trash.join("info"))?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .find(|p| {
                fs::read_to_string(p)
                    .ok()
                    .and_then(|s| {
                        s.lines()
                            .find_map(|l| l.strip_prefix("Path="))
                            .and_then(crate::adapters::trash_restore::decode_trashinfo_path)
                    })
                    .as_deref()
                    == Some(target.as_path())
            })
            .ok_or("trashinfo")?;
        let text: Vec<_> = fs::read_to_string(&ours)?
            .lines()
            .map(|l| {
                if l.starts_with("DeletionDate=") {
                    "DeletionDate=2000-01-01T00:00:00".into()
                } else {
                    l.to_owned()
                }
            })
            .collect();
        fs::write(&ours, text.join("\n"))?;
        let later = trash.join("files/report.later.txt");
        fs::write(&later, "trashed later")?;
        fs::write(
            trash.join("info/report.later.txt.trashinfo"),
            format!(
                "[Trash Info]\nPath={}\nDeletionDate=2099-01-01T00:00:00\n",
                target.display()
            ),
        )?;
        events.borrow_mut().clear();
        if !merge {
            assert!(browser.undo_last_trash());
        } else {
            let (g, c, o) = browser.pending_undo_merge().ok_or("undo")?;
            assert!(browser.undo_merge(g, c, o));
        }
        wait_ev(&events, "restore", |e| {
            matches!(e, BrowserEvent::RestorationFinished { .. })
        })?;
        assert!(
            fs::read_to_string(&target)? == "original"
                && fs::read_to_string(&later)? == "trashed later"
        );
        fs::remove_file(later)?;
        fs::remove_file(trash.join("info/report.later.txt.trashinfo"))?;
    }
    Ok(())
}

#[test]
fn merge_aside_preserves_unreplaced_originals_when_stat_fails() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    for errno in [Errno::IO, Errno::ACCESS, Errno::STALE] {
        let (_r, src, dst) = dirs()?;
        fs::create_dir(&src)?;
        let _sock_x = std::os::unix::net::UnixListener::bind(src.join("x"))?;
        let _sock_z = std::os::unix::net::UnixListener::bind(src.join("z"))?;
        write_files(
            &dst,
            &[("x", "original x"), ("z", "original z"), ("y", "kept")],
        )?;
        // Fail the stat in put_back_unreplaced after set_aside and copy have finished.
        let dq = q_fail(without_trash(qd()), Op::Stat, "x", 5, errno);
        let _m = fq_pair(&src, qd(), &dst, dq);
        let (res, _) = merge_through_trash(&src, &dst, false, real_copy());
        let err = res.expect_err("stat failure in put_back_unreplaced must fail merge");
        let aside = aside_folder(&dst)?.ok_or("aside folder must be preserved")?;
        let msg = err.message();
        assert!(
            msg.contains(&aside)
                && msg.contains("originals that could not be put back")
                && !msg.contains("replaced originals could not be removed"),
            "{errno:?}: unexpected error {msg:?}"
        );
        assert!(
            !dst.join("x").exists()
                && fs::read(dst.join(&aside).join("x"))? == b"original x"
                && fs::read(dst.join("z"))? == b"original z"
                && !dst.join(&aside).join("z").exists()
                && fs::read(dst.join("y"))? == b"kept",
            "{errno:?}: aside or restored files in unexpected state"
        );
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum PutBackDisruption {
    RemoveAsideEntry { cancel: bool },
    PostMoveUnconfirmed,
    RenameAsideFolder,
}

fn disrupt_aside_during_copy(
    target: &Path,
    aside: &str,
    disruption: PutBackDisruption,
) -> Result<(), glib::Error> {
    match disruption {
        PutBackDisruption::RemoveAsideEntry { .. } => {
            fs::remove_file(target.join(aside).join("a.txt")).map_err(io_error)?;
        }
        PutBackDisruption::RenameAsideFolder => {
            fs::rename(target.join(aside), target.join("moved-aside")).map_err(io_error)?;
            fs::write(target.join("a.txt"), b"theirs").map_err(io_error)?;
        }
        PutBackDisruption::PostMoveUnconfirmed => {}
    }
    Err(match disruption {
        PutBackDisruption::RemoveAsideEntry { cancel: false } => {
            glib::Error::new(gio::IOErrorEnum::Failed, "injected copy failure")
        }
        _ => super::super::super::cancelled_local_operation(),
    })
}

fn run_disrupted_put_back_case(
    label: &str,
    disruption: PutBackDisruption,
    expected_detail: &str,
) -> Result<(), Box<dyn Error>> {
    let (_r, src, dst) = dirs()?;
    write_files(&src, &[("a.txt", "new a"), ("b.txt", "new b")])?;
    write_files(&dst, &[("a.txt", "old a"), ("b.txt", "old b")])?;
    let mut dq = without_trash(qd());
    if matches!(disruption, PutBackDisruption::PostMoveUnconfirmed) {
        let dst_a = dst.join("a.txt");
        dq = q_after(dq, Op::Rename, "a.txt", 1, move || {
            fs::remove_file(&dst_a).expect("remove restored a.txt before verify");
        });
    }
    let _m = fq_pair(&src, qd(), &dst, dq);
    let seen_aside = Rc::new(RefCell::new(None));
    let recorded = seen_aside.clone();
    let step: CopyStep = Rc::new(move |_, target, _, _| {
        let recorded = recorded.clone();
        Box::pin(async move {
            let target = target.path().expect("target path");
            let aside = aside_folder(&target)
                .map_err(io_error)?
                .ok_or_else(|| io_error("aside folder missing"))?;
            *recorded.borrow_mut() = Some(aside.clone());
            disrupt_aside_during_copy(&target, &aside, disruption)?;
            Ok(MergeCopied::default())
        })
    });
    let (res, _) = merge_through_trash(&src, &dst, false, step);
    let aside = seen_aside.take().ok_or("recorded aside folder")?;
    let err = res.expect_err("put_back failure must fail abandoned merge");
    assert!(
        aside_folder(&dst)?.is_none()
            && !was_cancelled(&err)
            && err.message().contains(&aside)
            && err
                .message()
                .contains("Originals that could not be put back")
            && err.message().contains(expected_detail),
        "{label}: unexpected error {:?} (cancelled={})",
        err.message(),
        was_cancelled(&err)
    );
    assert_eq!(fs::read(dst.join("b.txt"))?, b"old b", "{label}");
    if matches!(disruption, PutBackDisruption::RenameAsideFolder) {
        assert_eq!(fs::read(dst.join("a.txt"))?, b"theirs", "{label}");
        assert_eq!(
            fs::read(dst.join("moved-aside/a.txt"))?,
            b"old a",
            "{label}"
        );
    } else {
        assert!(!dst.join("a.txt").exists(), "{label}");
    }
    Ok(())
}

#[test]
fn merge_aside_put_back_surfaces_failure_when_aside_folder_disappears() -> Result<(), Box<dyn Error>>
{
    use super::super::super::{placement::PlaceError, placement_reason};

    let _serial = serial()?;
    let unconfirmed = crate::services::error_detail(placement_reason(PlaceError::Unconfirmed));
    let exists = crate::services::error_detail(placement_reason(PlaceError::Exists));
    for (label, disruption, expected_detail) in [
        (
            "entry disappeared (cancelled)",
            PutBackDisruption::RemoveAsideEntry { cancel: true },
            unconfirmed.as_str(),
        ),
        (
            "entry disappeared (copy error)",
            PutBackDisruption::RemoveAsideEntry { cancel: false },
            "injected copy failure",
        ),
        (
            "post-move unconfirmed",
            PutBackDisruption::PostMoveUnconfirmed,
            unconfirmed.as_str(),
        ),
        (
            "aside folder renamed",
            PutBackDisruption::RenameAsideFolder,
            exists.as_str(),
        ),
    ] {
        run_disrupted_put_back_case(label, disruption, expected_detail)?;
    }
    Ok(())
}

fn has_copy_stage(dir: &Path) -> io::Result<bool> {
    Ok(names(dir)?.iter().any(|n| n.starts_with(".strata-copy-")))
}

fn merge_gio_with(
    src: gio::File,
    dst: &Path,
    copy: CopyStep,
    cancellable: gio::Cancellable,
) -> (Result<(), glib::Error>, Vec<MergePlan>) {
    let (plans, on_merged) = recorded_plans();
    let res = block_on(merge_local_with(
        src,
        gf(dst),
        false,
        cancellable,
        None,
        hooks(
            NamePolicy::default(),
            copy,
            Rc::new(trash_stage_overwrite),
            &on_merged,
        ),
    ));
    (res, plans.take())
}

#[cfg(feature = "test-support")]
#[test]
fn gio_resource_merge_without_trash_rolls_back_overwritten_files_on_abort()
-> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    register_test_resources();
    let src = || gio::File::for_uri("resource:///io/github/lgse/Strata/icons/scalable");
    let orig = [
        ("actions/strata-arrow-down.svg", "original action"),
        ("apps/io.github.lgse.Strata.svg", "original app"),
        ("stays.txt", "keep"),
    ];

    // 1. Mid-merge cancel after placing the first overwritten resource file rolls it back cleanly.
    let root = tempfile::tempdir()?;
    let dst = root.path().join("scalable");
    write_files(&dst, &orig)?;
    let cancel = gio::Cancellable::new();
    let saw_placed = Arc::new(AtomicBool::new(false));
    let mut q = without_trash(qd());
    for (name, rel, old) in [
        (
            "strata-arrow-down.svg",
            "actions/strata-arrow-down.svg",
            b"original action".as_slice(),
        ),
        (
            "io.github.lgse.Strata.svg",
            "apps/io.github.lgse.Strata.svg",
            b"original app".as_slice(),
        ),
    ] {
        let (c2, seen, path) = (cancel.clone(), saw_placed.clone(), dst.join(rel));
        q = q_after(q, Op::Rename, name, 1, move || {
            if fs::read(&path).is_ok_and(|bytes| bytes != old) {
                seen.store(true, Ordering::Release);
                c2.cancel();
            }
        });
    }
    let _s = fq_at(root.path(), q);
    let (res, plans) = merge_gio_with(src(), &dst, real_copy(), cancel);
    let err = res.expect_err("mid-merge cancel must fail");
    let (_, over, placed) = undo_parts(plans);
    assert!(
        saw_placed.load(Ordering::Acquire)
            && was_cancelled(&err)
            && aside_folder(&dst)?.is_none()
            && !has_copy_stage(&dst.join("actions"))?
            && !has_copy_stage(&dst.join("apps"))?
            && over.is_empty()
            && placed.is_empty()
    );
    assert_files(&dst, &orig, "resource cancel rollback")?;

    // 2. Post-copy sync_written failure rolls back both overwritten resource files cleanly.
    let root = tempfile::tempdir()?;
    let dst = root.path().join("scalable");
    write_files(&dst, &orig)?;
    let _s = fq_at(
        root.path(),
        q_fail(
            without_trash(Quirks::cifs_posix()),
            Op::SyncData,
            "*",
            0,
            Errno::IO,
        ),
    );
    let (res, _) = merge_gio_with(src(), &dst, real_copy(), gio::Cancellable::new());
    let err = res.expect_err("sync failure must fail merge");
    assert!(
        !err.message()
            .contains("Originals that could not be put back")
            && aside_folder(&dst)?.is_none()
    );
    assert_files(&dst, &orig, "resource sync rollback")?;
    Ok(())
}

fn check_gio_file_and_symlink_rollback(
    label: &str,
    base: Quirks,
    symlinks: bool,
    skip: usize,
) -> Result<(), Box<dyn Error>> {
    let (root, src, dst) = dirs()?;
    write_files(
        &src,
        &[
            ("a.txt", "new a"),
            ("b.txt", "new b"),
            ("new.txt", "created"),
            ("new_sub/c.txt", "nested"),
        ],
    )?;
    write_files(
        &dst,
        &[
            ("a.txt", "old a"),
            ("b.txt", "old b"),
            ("stays.txt", "keep"),
        ],
    )?;
    if symlinks {
        std::os::unix::fs::symlink("new-a", src.join("link_a"))?;
        std::os::unix::fs::symlink("new-b", src.join("link_b"))?;
        std::os::unix::fs::symlink("old-a", dst.join("link_a"))?;
        std::os::unix::fs::symlink("old-b", dst.join("link_b"))?;
    }
    let cancel = gio::Cancellable::new();
    let saw_placed = Arc::new(AtomicBool::new(false));
    let op = if symlinks && label == "sshfs-links" {
        Op::Symlink
    } else {
        Op::Rename
    };
    let mut q = without_trash(base);
    if symlinks {
        for (name, target) in [("link_a", "new-a"), ("link_b", "new-b")] {
            let (c2, seen, path) = (cancel.clone(), saw_placed.clone(), dst.join(name));
            q = q_after(q, op, name, skip, move || {
                if fs::read_link(&path).ok().as_deref() == Some(Path::new(target)) {
                    seen.store(true, Ordering::Release);
                    c2.cancel();
                }
            });
        }
    } else {
        for (name, body) in [
            ("a.txt", b"new a".as_slice()),
            ("b.txt", b"new b".as_slice()),
        ] {
            let (c2, seen, path) = (cancel.clone(), saw_placed.clone(), dst.join(name));
            q = q_after(q, op, name, skip, move || {
                if fs::read(&path).ok().as_deref() == Some(body) {
                    seen.store(true, Ordering::Release);
                    c2.cancel();
                }
            });
        }
    }
    let _s = fq_at(root.path(), q);
    let gio_copy = super::super::super::gio_merge_copy(NamePolicy::default());
    let (res, _) = merge_gio_with(gf(&src), &dst, gio_copy, cancel);
    let err = res.expect_err(label);
    assert!(
        saw_placed.load(Ordering::Acquire)
            && was_cancelled(&err)
            && aside_folder(&dst)?.is_none()
            && !has_copy_stage(&dst)?,
        "{label}: unexpected rollback state, err={:?}",
        err.message()
    );
    assert_files(
        &dst,
        &[
            ("a.txt", "old a"),
            ("b.txt", "old b"),
            ("stays.txt", "keep"),
        ],
        label,
    )?;
    if symlinks {
        assert_eq!(
            fs::read_link(dst.join("link_a"))?,
            Path::new("old-a"),
            "{label}"
        );
        assert_eq!(
            fs::read_link(dst.join("link_b"))?,
            Path::new("old-b"),
            "{label}"
        );
    }
    Ok(())
}

#[test]
fn gio_merge_copy_without_trash_rolls_back_files_symlinks_and_guards_racers()
-> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    // 1. Files, symlinks (renamed & recreated), and renewed-inode mounts roll back cleanly.
    for (label, base, symlinks, skip) in [
        ("ext4-files", qd(), false, 1),
        ("exfat-files", Quirks::exfat(), false, 1),
        ("ext4-links", qd(), true, 1),
        ("sshfs-links", Quirks::sshfs(), true, 0),
    ] {
        check_gio_file_and_symlink_rollback(label, base, symlinks, skip)?;
    }

    // 2. External modification after placement is preserved instead of unlinked during rollback.
    let (root, src, dst) = dirs()?;
    write_files(&src, &[("a.txt", "new a"), ("b.txt", "new b")])?;
    write_files(&dst, &[("a.txt", "old a"), ("b.txt", "old b")])?;
    let cancel = gio::Cancellable::new();
    let touched = Arc::new(std::sync::Mutex::new(None::<&'static str>));
    let mut q = without_trash(qd());
    for name in ["a.txt", "b.txt"] {
        let (c2, t2, path) = (cancel.clone(), touched.clone(), dst.join(name));
        q = q_after(q, Op::Rename, name, 1, move || {
            let mut slot = t2.lock().expect("ok");
            if slot.is_none() && path.exists() {
                fs::write(&path, b"theirs, longer").expect("write racer");
                *slot = Some(name);
                c2.cancel();
            }
        });
    }
    let _s = fq_at(root.path(), q);
    let gio_copy = super::super::super::gio_merge_copy(NamePolicy::default());
    let (res, _) = merge_gio_with(gf(&src), &dst, gio_copy, cancel);
    let err = res.expect_err("raced rollback must preserve original in aside");
    let aside = aside_folder(&dst)?.ok_or("aside preserved")?;
    let modified = touched.lock().expect("ok").ok_or("modified name")?;
    let other = if modified == "a.txt" {
        "b.txt"
    } else {
        "a.txt"
    };
    let orig_modified = if modified == "a.txt" {
        "old a"
    } else {
        "old b"
    };
    let orig_other = if other == "a.txt" { "old a" } else { "old b" };
    assert!(err.message().contains(&aside) && !has_copy_stage(&dst)?);
    assert_files(
        &dst,
        &[
            (modified, "theirs, longer"),
            (other, orig_other),
            (&format!("{aside}/{modified}"), orig_modified),
        ],
        "raced after place",
    )?;

    // 3. External file arriving before placement is never overwritten and keeps original in aside.
    let (root, src, dst) = dirs()?;
    write_files(&src, &[("a.txt", "new a"), ("b.txt", "new b")])?;
    write_files(&dst, &[("a.txt", "old a"), ("b.txt", "old b")])?;
    let d2 = dst.clone();
    let _s = fq_at(
        root.path(),
        q_before(without_trash(qd()), Op::Rename, "a.txt", 1, move || {
            fs::write(d2.join("a.txt"), b"racer").expect("write racer");
        }),
    );
    let gio_copy = super::super::super::gio_merge_copy(NamePolicy::default());
    let (res, _) = merge_gio_with(gf(&src), &dst, gio_copy, gio::Cancellable::new());
    let err = res.expect_err("existing racer must fail placement");
    let aside = aside_folder(&dst)?.ok_or("aside preserved")?;
    assert!(err.message().contains(&aside) && !has_copy_stage(&dst)?);
    assert_files(
        &dst,
        &[
            ("a.txt", "racer"),
            ("b.txt", "old b"),
            (&format!("{aside}/a.txt"), "old a"),
        ],
        "raced before place",
    )?;
    Ok(())
}
