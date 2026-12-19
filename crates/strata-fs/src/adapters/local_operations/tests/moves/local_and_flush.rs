// SPDX-License-Identifier: MIT

use super::*;

fn move_native(src: &Path, dst: &Path) -> Result<(), glib::Error> {
    block_on(move_local(
        gf(src),
        gf(dst),
        Taken::Fail,
        gio::Cancellable::new(),
        None,
        NamePolicy::default(),
    ))
    .map(drop)
}

fn assert_into_itself(res: Result<(), glib::Error>) {
    assert_eq!(
        res.map_err(|e| e.message().to_owned()),
        Err(crate::i18n::tr("Can\u{2019}t put a folder inside itself"))
    );
}

#[test]
fn local_move_fallbacks_self_containment_flags_symlinks_and_errors() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    // 1. move_local_with: copy fallback, error propagation without fallback, direct rename success.
    let root = tempfile::tempdir()?;
    let (src, dst) = (root.path().join("src"), root.path().join("dst"));
    fs::create_dir_all(src.join("nested"))?;
    fs::write(src.join("top.txt"), b"top")?;
    fs::write(src.join("nested/child.txt"), b"child")?;
    block_on(move_local_with(
        gf(&src),
        gf(&dst),
        gio::Cancellable::new(),
        always_copy(),
    ))?;
    assert!(!src.exists());
    assert_files(
        &dst,
        &[("top.txt", "top"), ("nested/child.txt", "child")],
        "copy",
    )?;

    let (s2, d2) = (root.path().join("s2"), root.path().join("d2"));
    fs::create_dir(&s2)?;
    fs::write(s2.join("top.txt"), b"top")?;
    let err = block_on(move_local_with(
        gf(&s2),
        gf(&d2),
        gio::Cancellable::new(),
        Rc::new(|_, _, _, _| {
            Box::pin(async {
                Err(glib::Error::new(
                    gio::IOErrorEnum::PermissionDenied,
                    "denied",
                ))
            })
        }),
    ));
    assert!(err.is_err_and(|e| e.matches(gio::IOErrorEnum::PermissionDenied)) && !d2.exists());

    // 2. Parent symlinks on source/destination; moving folder into own child (including nested mount & symlink) refused.
    let root = tempfile::tempdir()?;
    let (actual, linked) = (root.path().join("actual"), root.path().join("linked"));
    fs::create_dir(&actual)?;
    symlink(&actual, &linked)?;
    fs::write(actual.join("a.txt"), b"payload")?;
    let mid = root.path().join("mid.txt");
    move_native(&linked.join("a.txt"), &mid)?;
    assert!(!actual.join("a.txt").exists() && fs::read(&mid)? == b"payload");
    move_native(&mid, &linked.join("b.txt"))?;
    assert!(!mid.exists() && fs::read(actual.join("b.txt"))? == b"payload");

    let root = tempfile::tempdir()?;
    let docs = root.path().join("docs");
    fs::create_dir_all(docs.join("Backup"))?;
    fs::write(docs.join("top.txt"), b"top")?;
    let link = root.path().join("link");
    symlink(&docs, &link)?;
    let _m = fq_pair(root.path(), Quirks::vboxsf(), &docs.join("Backup"), qd());
    for target in [docs.join("Backup/docs"), link.join("Backup/docs")] {
        assert_into_itself(move_native(&docs, &target));
        assert_eq!(fs::read_dir(docs.join("Backup"))?.count(), 0);
    }

    // 3. Flag-rejecting filesystems & no-noreplace/no-link mounts rename in place; unplaceable copy.
    for rej in [Errno::INVAL, Errno::NOSYS, Errno::OPNOTSUPP] {
        let root = tempfile::tempdir()?;
        let scope = fq_at(
            root.path(),
            Quirks {
                rename_flags: Support::Rejected(rej),
                ..qd()
            },
        );
        let (f, d, dst) = (
            root.path().join("n.txt"),
            root.path().join("dir"),
            root.path().join("dst"),
        );
        fs::write(&f, b"notes")?;
        fs::create_dir(&d)?;
        fs::write(d.join("in.txt"), b"in")?;
        fs::create_dir(&dst)?;
        let (fi, di) = (fs::metadata(&f)?.ino(), fs::metadata(&d)?.ino());
        move_native(&f, &dst.join("n.txt"))?;
        move_native(&d, &dst.join("dir"))?;
        assert!(
            (
                fs::metadata(dst.join("n.txt"))?.ino(),
                fs::metadata(dst.join("dir"))?.ino()
            ) == (fi, di)
                && scope.count(Op::Create) == usize::from(rej == Errno::INVAL)
        );
    }
    let cut = "m".repeat(237);
    for (q, folder, name, copies) in [
        (
            q_fail(
                Quirks::without_rename_flags(),
                Op::Link,
                "moved",
                0,
                Errno::PERM,
            ),
            false,
            "moved",
            false,
        ),
        (Quirks::sshfs(), true, "moved", false),
        (
            Quirks {
                rename_flags: Support::Rejected(Errno::INVAL),
                ..Quirks::ntfs_3g()
            },
            true,
            cut.as_str(),
            false,
        ),
        (Quirks::without_placement(), false, "moved", true),
        (Quirks::without_folder_placement(), true, "moved", true),
    ] {
        let root = tempfile::tempdir()?;
        let _s = fq_at(root.path(), q);
        let (src, moved) = (root.path().join("item"), root.path().join(name));
        if folder {
            fs::create_dir(&src)?;
            fs::write(src.join("inside.txt"), b"inside")?;
        } else {
            fs::write(&src, b"inside")?;
        }
        let ino = fs::metadata(&src)?.ino();
        move_native(&src, &moved)?;
        assert!((fs::metadata(&moved)?.ino() != ino) == copies && names(root.path())? == [name]);
    }

    // 4. EINVAL invalid name across rungs reports localized error and keeps source.
    for (no_flags, kind) in [(false, "file"), (true, "folder"), (true, "symlink")] {
        let root = tempfile::tempdir()?;
        let q = if no_flags {
            Quirks {
                invalid_name: Some(has_colon),
                rename_flags: Support::Rejected(Errno::INVAL),
                links: Support::Rejected(Errno::PERM),
                ..qd()
            }
        } else {
            Quirks {
                invalid_name: Some(has_colon),
                ..qd()
            }
        };
        let _s = fq_at(root.path(), q);
        let src = root.path().join("source");
        match kind {
            "file" => fs::write(&src, b"kept")?,
            "folder" => fs::create_dir(&src)?,
            _ => symlink("elsewhere", &src)?,
        }
        let err = move_native(&src, &root.path().join("a:b")).expect_err("err");
        assert_eq!(
            err.message(),
            rust_i18n::t!(
                "Could not move %{name}: %{error}",
                name = "source",
                error = crate::services::error_detail(crate::i18n::tr(
                    crate::services::INVALID_NAME_REASON
                ))
            )
        );
        assert!(fs::symlink_metadata(&src).is_ok() && fs::read_dir(root.path())?.count() == 1);
    }
    Ok(())
}

#[test]
fn guarded_gio_move_rechecks_the_source_after_target_lookup_and_collisions()
-> Result<(), Box<dyn Error>> {
    use super::super::super::{Moved, attempt_gio_move, probes};
    use super::super::replacement::guarded_progress;

    let _serial = serial()?;
    for (retry, substitute) in [(false, true), (true, true), (true, false)] {
        let (_root, src, dst) = dirs()?;
        let source = src.join("report.txt");
        let saved = src.join("saved");
        fs::write(&source, b"selected")?;
        fs::write(dst.join("report (1).txt"), b"occupied")?;
        let raced = dst.join("report (2).txt");
        let (original, backup, claimed) = (source.clone(), saved.clone(), raced.clone());
        let race = move || {
            if retry {
                fs::write(&claimed, b"claimed").expect("take the first free name");
            }
            if substitute {
                fs::rename(&original, &backup).expect("save selected file");
                fs::write(&original, b"replacement").expect("replace source");
            }
        };
        let _scope = if retry {
            // After capture and the first attempt's stat, force Exists and a new lookup.
            fq_at(&src, q_after(qd(), Op::Stat, "report.txt", 1, race))
        } else {
            fq_at(&dst, q_before(qd(), Op::MountKey, "*", 0, race))
        };
        let progress = guarded_progress(&source);
        // Drive the GIO branch with local files so the substitutions are deterministic.
        let result = block_on(attempt_gio_move(
            (gf(&source), gf(dst.join("report.txt"))),
            Taken::Number,
            gio::Cancellable::new(),
            Some(progress.clone()),
        ));
        assert_eq!(fs::read(dst.join("report (1).txt"))?, b"occupied");
        if retry {
            assert_eq!(fs::read(&raced)?, b"claimed");
        }
        let next = dst.join("report (3).txt");
        if substitute {
            assert!(matches!(result, Err(e) if e.message() == probes::source_error().message()));
            assert_eq!(fs::read(&source)?, b"replacement");
            assert_eq!(fs::read(saved)?, b"selected");
            assert!(!next.exists() && raced.exists() == retry);
            assert_eq!(progress.completed_files.get(), 0);
        } else {
            assert!(matches!(result?, Moved::Done(file) if file.equal(&gf(&next))));
            assert_eq!(fs::read(next)?, b"selected");
            assert!(!source.exists());
            assert_eq!(progress.completed_files.get(), 1);
        }
    }
    Ok(())
}

#[test]
fn guarded_gio_move_leaves_cross_device_copy_and_deletion_to_strata() -> Result<(), Box<dyn Error>>
{
    use super::super::super::{Moved, attempt_gio_move};
    use super::super::replacement::guarded_progress;

    let _serial = serial()?;
    let Some((src, dst)) = crate::test_support::distinct_device_dirs("guarded_gio_move") else {
        return Ok(());
    };
    let source = src.path().join("item");
    let target = dst.path().join("item");
    fs::write(&source, b"selected")?;
    let result = block_on(attempt_gio_move(
        (gf(&source), gf(&target)),
        Taken::Fail,
        gio::Cancellable::new(),
        Some(guarded_progress(&source)),
    ))?;
    assert!(matches!(result, Moved::Copy));
    assert_eq!(fs::read(source)?, b"selected");
    assert!(!target.exists());
    Ok(())
}

#[test]
fn flushing_removable_mounts_and_keep_both_races() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    // 1. Cross-volume moves flush destination before deleting source (Fail/Replace/Merge × ok/fail).
    for conflict in MOVES {
        for flushed in [true, false] {
            let (_r, src_dir, dst) = dirs()?;
            let (item, inc) = if conflict == TC::Merge {
                ("folder", "folder/incoming.txt")
            } else {
                ("notes.txt", "notes.txt")
            };
            fs::create_dir_all(src_dir.join(inc).parent().expect("ok"))?;
            fs::write(src_dir.join(inc), b"incoming")?;
            match conflict {
                TC::ReplaceExisting => fs::write(dst.join(item), b"old")?,
                TC::Merge => {
                    fs::create_dir(dst.join(item))?;
                    fs::write(dst.join("folder/stays.txt"), b"keep")?;
                }
                _ => {}
            }
            let src = src_dir.join(item);
            let during = Arc::new(std::sync::Mutex::new(Vec::new()));
            let (d2, s2) = (during.clone(), src.clone());
            let mut dq = q_before(Quirks::ext4(), Op::SyncFs, "*", 0, move || {
                d2.lock().expect("ok").push(s2.exists())
            });
            if !flushed {
                dq = q_fail(dq, Op::SyncFs, "*", 0, Errno::IO);
            }
            let _m = fq_pair(&src_dir, qd(), &dst, dq);
            let ev = run_move(&dst, &src, conflict);
            assert!(
                *during.lock().expect("ok") == [true] && fs::read(dst.join(inc))? == b"incoming"
            );
            let moved = ev
                .borrow()
                .iter()
                .any(|e| matches!(e, OperationEvent::ItemMoved { .. }));
            if flushed {
                assert_pasted(&ev, "flushed");
                assert!(!src.exists() && moved);
            } else {
                assert!(matches!(
                    terminal_transfer(&ev.borrow()),
                    Some(OperationEvent::TransferFailed { message, completed_locations, .. })
                    if message.contains("writes may still be pending") && completed_locations.is_empty()
                ));
                assert!(src.exists() && !moved);
            }
        }
    }

    // 2. Same-filesystem rename (plain & replacing) completes before removable flush starts.
    for conflict in [TC::FailIfExists, TC::ReplaceExisting] {
        let (root, src_dir, dst) = dirs()?;
        let src = src_dir.join("notes.txt");
        fs::write(&src, b"incoming")?;
        if conflict == TC::ReplaceExisting {
            fs::write(dst.join("notes.txt"), b"old")?;
        }
        let during = watch_source_during_sync(&src);
        let _guard = RemovableFlushGuard::install(root.path(), Some(io::ErrorKind::Other));
        let _q = (conflict == TC::ReplaceExisting).then(|| {
            fq_at(
                root.path(),
                Quirks {
                    trash: super::fs_quirks::Trash::Unsupported,
                    ..qd()
                },
            )
        });
        let ev = run_move(&dst, &src, conflict);
        let seen = during.lock().expect("ok");
        assert!(!seen.is_empty() && seen.iter().all(|ex| !ex) && !src.exists());
        if conflict == TC::FailIfExists {
            assert!(matches!(
                terminal_transfer(&ev.borrow()),
                Some(OperationEvent::TransferFailed { .. })
            ));
        } else {
            assert_eq!(fs::read(dst.join("notes.txt"))?, b"incoming");
        }
    }

    // 3. KeepBoth move renumbers when target name is taken meanwhile (same & cross volume).
    for across in [false, true] {
        let (root, sources, dst) = dirs()?;
        let src = sources.join("report.txt");
        fs::write(&src, b"incoming")?;
        fs::write(dst.join("report.txt"), b"existing")?;
        let taken = dst.join("report (1).txt");
        let take = |t: PathBuf| -> Racer {
            Box::new(move || {
                if fs::symlink_metadata(&t).is_err() {
                    fs::write(&t, b"taken").expect("ok");
                }
            })
        };
        let q = Quirks {
            before: vec![
                (Op::Rename, "report (1).txt", 0, take(taken.clone())),
                (Op::LinkFd, "report (1).txt", 0, take(taken.clone())),
            ],
            ..qd()
        };
        let _scopes = if across {
            vec![fq_at(&sources, qd()), fq_at(&dst, q)]
        } else {
            vec![fq_at(root.path(), q)]
        };
        let ev = run_move(&dst, &src, TC::KeepBoth).take();
        let moved = dst.join("report (2).txt");
        assert!(
            item_moves(&ev) == [(Location::local(&src), Location::local(&moved))]
                && fs::read(&taken)? == b"taken"
                && fs::read(&moved)? == b"incoming"
                && !src.exists()
        );
    }
    Ok(())
}

#[test]
fn move_left_out_entries_remote_targets_mount_caching_and_undeletable() -> Result<(), Box<dyn Error>>
{
    let _serial = serial()?;
    // 1. Cross-volume move reads source mount once; undeletable source entry kept with errno.
    let (_r, sources, dst) = dirs()?;
    for n in ["a.txt", "b.txt", "c.txt"] {
        fs::write(sources.join(n), n)?;
    }
    let (s_scope, _d_scope) = separate_volumes(&sources, &dst);
    let paths: Vec<_> = ["a.txt", "b.txt", "c.txt"].map(|n| sources.join(n)).into();
    let refs: Vec<_> = paths.iter().map(PathBuf::as_path).collect();
    let (_op, ev) = paste_moves(96, &dst, &refs, TC::FailIfExists);
    pump_until_transfer(&ev);
    let smb = mount_capabilities(s_scope.key()).family == Some(Family::Smb);
    assert!(
        names(&dst)? == ["a.txt", "b.txt", "c.txt"]
            && s_scope.count(Op::MountType) == 1
            && s_scope.count(Op::CurrentMountType) <= usize::from(smb) * 3
    );

    let (_r, src_dir, dst) = dirs()?;
    let folder = src_dir.join("folder");
    fs::create_dir_all(folder.join("ro"))?;
    fs::write(folder.join("a.txt"), b"a")?;
    let child = folder.join("ro/child.txt");
    fs::write(&child, b"child")?;
    let _m = fq_pair(
        &src_dir,
        q_fail(qd(), Op::Unlink, "child.txt", 0, Errno::ACCESS),
        &dst,
        qd(),
    );
    let ev = run_move(&dst, &folder, TC::FailIfExists);
    assert_pasted(&ev, "undeletable");
    assert_eq!(
        reported(&ev).kept,
        [kept(child, KC::Undeletable(Errno::ACCESS.raw_os_error()))]
    );

    // 2. Sockets & unsupported symlinks stay at source across Fail/Merge/Replace; link moved within cifs share works.
    for conflict in MOVES {
        let (_r, src_dir, dst) = dirs()?;
        let folder = src_dir.join("folder");
        fs::create_dir_all(folder.join("sub"))?;
        fs::write(folder.join("notes.txt"), b"n")?;
        fs::write(folder.join("sub/b.txt"), b"b")?;
        let _sock = std::os::unix::net::UnixListener::bind(folder.join("socket"))?;
        symlink("notes.txt", folder.join("link"))?;
        symlink("../notes.txt", folder.join("sub/inner"))?;
        let _s = fq_at(&src_dir, qd());
        if conflict == TC::Merge {
            fs::create_dir(dst.join("folder"))?;
            fs::write(dst.join("folder/link"), b"earlier")?;
        } else if conflict == TC::ReplaceExisting {
            fs::create_dir(dst.join("folder"))?;
            fs::write(dst.join("folder/old.txt"), b"earlier")?;
        }
        let _d = fq_at(
            &dst,
            Quirks {
                trash: super::fs_quirks::Trash::Unsupported,
                ..Quirks::vfat()
            },
        );
        let ev = run_move(&dst, &folder, conflict);
        assert_pasted(&ev, "left_out");
        if conflict == TC::Merge {
            assert_eq!(fs::read(dst.join("folder/link"))?, b"earlier");
        }
        assert_eq!(names(&folder)?, ["link", "socket", "sub"]);
        assert_eq!(
            kept_in_order(reported(&ev).kept),
            kept_in_order(vec![
                kept(folder.join("link"), KC::Skipped(SpecialKind::Symlink)),
                kept(folder.join("socket"), KC::Skipped(SpecialKind::Socket)),
                kept(folder.join("sub/inner"), KC::Skipped(SpecialKind::Symlink)),
            ])
        );
    }
    let root = tempfile::tempdir()?;
    let (out, share) = (root.path().join("outside"), root.path().join("share"));
    for d in [&out, &share.join("from"), &share.join("to")] {
        fs::create_dir_all(d)?;
    }
    symlink("target", out.join("refused"))?;
    symlink("target", share.join("from/link"))?;
    let _s = fq_at(&share, Quirks::cifs());
    run_move(&share, &out.join("refused"), TC::FailIfExists);
    assert_eq!(names(&share)?, ["from", "to"]);
    let ev = run_move(
        &share.join("to"),
        &share.join("from/link"),
        TC::FailIfExists,
    );
    assert_pasted(&ev, "in share");
    assert!(
        fs::read_link(share.join("to/link"))? == Path::new("target")
            && names(&share.join("from"))?.is_empty()
    );

    // 3. Cancel while deleting reports kept socket; remote move keeps changed & skipped GIO links.
    let (_r, src_dir, dst) = dirs()?;
    let folder = src_dir.join("folder");
    fs::create_dir(&folder)?;
    fs::write(folder.join("a.txt"), b"a")?;
    let _sock = std::os::unix::net::UnixListener::bind(folder.join("socket"))?;
    let c = gio::Cancellable::new();
    let c2 = c.clone();
    let _m = fq_pair(
        &src_dir,
        q_before(qd(), Op::Unlink, "*", 0, move || c2.cancel()),
        &dst,
        qd(),
    );
    let (progress, events) = recording_progress();
    let copying = super::super::super::Copying {
        progress: Some(progress),
        names: NamePolicy::default(),
        ..Default::default()
    };
    let res = block_on(super::super::super::move_local_with_progress(
        gf(&folder),
        gf(dst.join("folder")),
        Taken::Fail,
        c,
        copying.clone(),
        super::super::super::attempt_move(None),
        super::super::super::remote_copy(copying),
    ));
    assert!(
        res.is_err_and(|e| e.matches(gio::IOErrorEnum::Cancelled))
            && reported(&events).kept
                == [kept(
                    folder.join("socket"),
                    KC::Skipped(SpecialKind::Socket)
                )]
    );

    let root = tempfile::tempdir()?;
    let (folder, stand_in) = (root.path().join("folder"), root.path().join("remote"));
    fs::create_dir_all(folder.join("sub"))?;
    fs::write(folder.join("a.txt"), b"a")?;
    fs::write(folder.join("b.txt"), b"b")?;
    symlink("a.txt", folder.join("link"))?;
    fs::create_dir(&stand_in)?;
    let _r = fq_at(&stand_in, Quirks::vfat());
    let (ch, to) = (folder.join("b.txt"), stand_in.join("folder"));
    let remote: super::super::super::RemoteCopy = Rc::new(move |src, tgt, _, c, left| {
        let (ch, to) = (ch.clone(), to.clone());
        Box::pin(async move {
            super::super::super::copy_recursively_with_progress(
                src,
                gf(to),
                super::super::super::CopyInto::New,
                c,
                super::super::super::CopyRecord::Nothing,
                None,
                super::super::super::GioNames::new(fixing(), left),
            )
            .await?;
            fs::write(&ch, b"changed").map_err(io_error)?;
            Ok(tgt)
        })
    });
    let (progress, events) = recording_progress();
    block_on(super::super::super::move_local_with_progress(
        gf(&folder),
        gio::File::for_uri("strata-test-remote:///folder"),
        Taken::Fail,
        gio::Cancellable::new(),
        super::super::super::Copying {
            progress: Some(progress),
            names: fixing(),
            ..Default::default()
        },
        super::super::super::attempt_move(None),
        remote,
    ))?;
    assert_eq!(names(&folder)?, ["b.txt", "link"]);
    assert_eq!(
        kept_in_order(reported(&events).kept),
        kept_in_order(vec![
            kept(folder.join("b.txt"), KC::Changed),
            kept(folder.join("link"), KC::Skipped(SpecialKind::Symlink))
        ])
    );
    Ok(())
}

#[test]
fn merge_move_keeps_the_source_when_its_staged_copy_vanishes() -> Result<(), Box<dyn Error>> {
    use std::sync::atomic::{AtomicBool, Ordering};
    let _serial = serial()?;
    for emptied in [false, true] {
        let (_r, src_dir, dst) = dirs()?;
        let src = src_dir.join("folder");
        fs::create_dir(&src)?;
        fs::write(src.join("new.txt"), b"only copy")?;
        let live = dst.join("folder");
        fs::create_dir(&live)?;
        fs::write(live.join("kept.txt"), b"kept")?;
        let fired = Arc::new(AtomicBool::new(false));
        let (stage_parent, flag) = (live.clone(), fired.clone());
        let vanish: Racer = Box::new(move || {
            let stage = fs::read_dir(&stage_parent)
                .expect("live folder")
                .flatten()
                .find(|entry| {
                    entry
                        .file_name()
                        .as_encoded_bytes()
                        .starts_with(b".strata-")
                })
                .expect("stage");
            if emptied {
                fs::remove_file(stage.path().join("new.txt")).expect("empty the stage in place");
            } else {
                fs::remove_dir_all(stage.path()).expect("remove the staged copy");
            }
            flag.store(true, Ordering::SeqCst);
        });
        let dq = Quirks {
            before: vec![(Op::List, ".strata-*", 0, vanish)],
            ..qd()
        };
        let _m = fq_pair(&src_dir, qd(), &dst, dq);
        let ev = run_move(&dst, &src, TC::Merge);
        assert!(fired.load(Ordering::SeqCst), "emptied: {emptied}");
        let survived = fs::read(src.join("new.txt")).or_else(|_| fs::read(live.join("new.txt")));
        assert_eq!(
            survived.ok().as_deref(),
            Some(&b"only copy"[..]),
            "emptied: {emptied}: new.txt is gone from both sides: {:?}",
            terminal_transfer(&ev.borrow())
        );
    }
    Ok(())
}

/// HFS+ and SMB list some names otherwise than they were written, which is not a lost copy.
#[test]
fn merge_move_places_copies_the_filesystem_lists_under_another_spelling()
-> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let (_r, src_dir, dst) = dirs()?;
    let src = src_dir.join("folder");
    fs::create_dir(&src)?;
    fs::write(src.join("caf\u{e9}.txt"), b"menu")?;
    let live = dst.join("folder");
    fs::create_dir(&live)?;
    let dq = Quirks {
        stored_as: Some(|name| {
            let name = name.to_str()?;
            name.contains('\u{e9}')
                .then(|| name.replace('\u{e9}', "e\u{301}").into())
        }),
        ..qd()
    };
    let _m = fq_pair(&src_dir, qd(), &dst, dq);
    let ev = run_move(&dst, &src, TC::Merge);
    assert_eq!(
        fs::read(live.join("cafe\u{301}.txt")).ok().as_deref(),
        Some(&b"menu"[..]),
        "{:?}",
        terminal_transfer(&ev.borrow())
    );
    assert!(!src.exists());
    Ok(())
}
