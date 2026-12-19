// SPDX-License-Identifier: MIT

use std::sync::atomic::Ordering;

use super::super::super::{
    probes,
    replacement::{Replacing, replace_as_administrator},
};
use super::fs_quirks::{autodisable_serverino, evict};
use super::*;

fn guarded_move(
    src: &Path,
    tgt: &Path,
    progress: Rc<TransferProgressTracker>,
) -> Result<(), glib::Error> {
    guarded_move_file(gio::File::for_path(src), tgt, progress)
}

fn guarded_move_file(
    src: gio::File,
    tgt: &Path,
    progress: Rc<TransferProgressTracker>,
) -> Result<(), glib::Error> {
    glib::MainContext::default().block_on(replace_local_with(
        src,
        gio::File::for_path(tgt),
        true,
        gio::Cancellable::new(),
        None,
        Copying {
            progress: Some(progress),
            ..Copying::default()
        },
        &|_, _| panic!("original was displaced"),
    ))
}

#[test]
fn guarded_admin_move_does_not_delegate_cross_device_deletion() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let Some((src, dst)) = crate::test_support::distinct_device_dirs("guarded_admin_move") else {
        return Ok(());
    };
    let source = src.path().join("item");
    let target = dst.path().join("item");
    fs::write(&source, "selected")?;
    fs::write(&target, "keep")?;
    let replaced = Cell::new(false);
    let replacing = Replacing {
        move_source: true,
        cancellable: &gio::Cancellable::new(),
        affected_locations: None,
        copying: Copying {
            progress: Some(guarded_progress(&source)),
            ..Copying::default()
        },
        on_replaced: &|_, _| replaced.set(true),
    };
    let result = glib::MainContext::default().block_on(replace_as_administrator(
        gio::File::for_path(&source),
        gio::File::for_path(&target),
        replacing,
    ));
    assert!(result.is_err() && !replaced.get());
    assert_eq!(fs::read(source)?, b"selected");
    assert_eq!(fs::read(target)?, b"keep");
    Ok(())
}

#[test]
fn administrator_replace_rechecks_source_after_target_query() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    for move_source in [false, true] {
        for changed in [false, true] {
            let root = tempfile::tempdir()?;
            let (src, tgt) = setup_pair(root.path(), false)?;
            let saved = root.path().join("saved");
            let replaced = Cell::new(false);
            let replacing = Replacing {
                move_source,
                cancellable: &gio::Cancellable::new(),
                affected_locations: None,
                copying: Copying {
                    progress: Some(guarded_progress(&src)),
                    ..Copying::default()
                },
                on_replaced: &|_, _| replaced.set(true),
            };
            // Exercise the GIO overwrite path with local files and no privileged backend.
            let result = glib::MainContext::default().block_on(async {
                let mut operation = std::pin::pin!(replace_as_administrator(
                    gio::File::for_path(&src),
                    gio::File::for_path(&tgt),
                    replacing,
                ));
                assert!(
                    futures_lite::future::poll_once(operation.as_mut())
                        .await
                        .is_none()
                );
                if changed {
                    substitute(&src, &saved)();
                }
                operation.await.map(drop)
            });
            assert_eq!(replaced.get(), !changed);
            if changed {
                assert_eq!(
                    result.expect_err("source changed").message(),
                    probes::source_error().message()
                );
                assert_eq!(fs::read(&src)?, b"new arrival");
                assert_eq!(fs::read(&saved)?, b"new");
                assert_eq!(fs::read(&tgt)?, b"old");
            } else {
                result?;
                assert_eq!(src.exists(), !move_source);
                assert_eq!(fs::read(&tgt)?, b"new");
            }
        }
    }
    Ok(())
}

#[test]
fn guarded_replace_refuses_a_remote_path_alias_or_missing_native_proof()
-> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let root = tempfile::tempdir()?;
    let (src, tgt) = setup_pair(root.path(), false)?;
    let progress = guarded_progress(&src);
    // Refuse before GIO can supply a FUSE path for the URI.
    let remote = gio::File::for_uri("sftp://example.invalid/source");
    let error = guarded_move_file(remote, &tgt, progress.clone()).expect_err("non-native source");
    assert_eq!(error.message(), probes::source_error().message());

    let alias = root.path().join("alias");
    fs::hard_link(&src, &alias)?;
    let error = guarded_move(&alias, &tgt, progress).expect_err("no proof at this path");
    assert_eq!(error.message(), probes::source_error().message());
    assert_eq!(fs::read(&alias)?, b"new");
    assert_eq!(fs::read(&tgt)?, b"old");
    Ok(())
}

#[test]
fn guarded_move_replace_never_trashes_a_folder_holding_the_source() {
    crate::test_support::isolated_test(
        "adapters::local_operations::tests::replacement::substitution::guarded_move_replace_never_trashes_a_folder_holding_the_source",
        || {
            for aliased in [false, true] {
                let root = tempfile::tempdir_in(glib::home_dir()).expect("tempdir");
                let target = root.path().join("X");
                let parent = if aliased {
                    fs::create_dir_all(target.join("nested")).expect("nested");
                    let alias = root.path().join("alias");
                    std::os::unix::fs::symlink(target.join("nested"), &alias).expect("alias");
                    alias
                } else {
                    fs::create_dir(&target).expect("target");
                    target.clone()
                };
                let source = parent.join("X");
                write_item(&source, true, b"selected").expect("source");
                fs::write(target.join("keep"), b"old").expect("sibling");
                let scope = FsQuirks::install(root.path(), Quirks::default());
                let targets = glib::MainContext::default()
                    .block_on(super::super::super::transfer_targets(
                        &Location::local(root.path()),
                        &[Location::local(&source)],
                        true,
                        &gio::Cancellable::new(),
                    ))
                    .expect("transfer targets");
                let collision = targets[0].collision.expect("folder collision");
                assert!(!collision.allows(TransferConflict::ReplaceExisting));
                assert!(!collision.allows(TransferConflict::Merge));
                assert!(collision.allows(TransferConflict::KeepBoth));
                guarded_move(&source, &target, guarded_progress(&source))
                    .expect_err("must refuse before displacement");
                assert_eq!(scope.count(Op::Trash), 0);
                assert_eq!(scope.count(Op::Rename), 0);
                assert_eq!(read_item(&source, true).expect("source"), b"selected");
                assert_eq!(fs::read(target.join("keep")).expect("sibling"), b"old");
            }
        },
    );
}

#[test]
fn guarded_move_replace_rejects_a_different_native_path_after_gio_normalization()
-> Result<(), Box<dyn Error>> {
    use super::super::copy::{paste_item, paste_req};
    let _serial = serial()?;
    let root = tempfile::tempdir()?;
    let dir = root.path();
    let _scope = FsQuirks::install(dir, without_trash(TMPFS_MAGIC, Quirks::default()));
    let dst = dir.join("out");
    fs::create_dir(&dst)?;
    fs::create_dir_all(dir.join("real/nested"))?;
    std::os::unix::fs::symlink("real/nested", dir.join("alias"))?;
    let src = dir.join("alias/../source");
    fs::write(&src, b"selected")?;
    fs::write(dir.join("source"), b"other")?;
    fs::write(dst.join("source"), b"old")?;
    let item = paste_item(&src, TransferConflict::ReplaceExisting);
    let sibling = dir.join("sibling");
    fs::write(&sibling, b"first")?;
    let first = paste_item(&sibling, TransferConflict::FailIfExists);
    let mut request = paste_req(84, &dst, vec![first, item], true);
    let expected = [&sibling, &src].into_iter().map(|path| {
        let location = Location::local(path);
        let evidence = guarded_progress(path);
        let proof = evidence.expected.as_ref().expect("guard")[&location].clone();
        (location, proof)
    });
    request.expected = Some(Arc::new(expected.collect()));
    let events = paste_events(request);
    assert!(matches!(
        events.last(),
        Some(OperationEvent::TransferFailed { .. })
    ));
    assert_eq!(fs::read(&sibling)?, b"first");
    assert!(!dst.join("sibling").exists());
    assert_eq!(fs::read(&src)?, b"selected");
    assert_eq!(fs::read(dir.join("source"))?, b"other");
    assert_eq!(fs::read(dst.join("source"))?, b"old");
    Ok(())
}

#[test]
fn guarded_move_replace_rechecks_before_displacing_the_original() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    for during_inspection in [false, true] {
        let root = tempfile::tempdir()?;
        let (src, tgt) = setup_pair(root.path(), false)?;
        let saved = root.path().join("saved");
        let mut q = without_trash(TMPFS_MAGIC, Quirks::default());
        if during_inspection {
            q = with_before(q, Op::Stat, "target", 0, substitute(&src, &saved));
        }
        let scope = FsQuirks::install(root.path(), q);
        let progress = guarded_progress(&src);
        if !during_inspection {
            substitute(&src, &saved)();
        }
        guarded_move(&src, &tgt, progress).expect_err("source changed");
        assert_eq!(scope.count(Op::Trash), 0);
        assert_eq!(scope.count(Op::Rename), 0);
        assert_eq!(fs::read(&src)?, b"new arrival");
        assert_eq!(fs::read(&saved)?, b"new");
        assert_eq!(fs::read(&tgt)?, b"old");
    }
    Ok(())
}

#[test]
fn guarded_move_replace_restores_aside_if_the_pinned_source_parent_moves()
-> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let root = tempfile::tempdir()?;
    let parent = root.path().join("from");
    let moved = root.path().join("moved");
    fs::create_dir(&parent)?;
    let src = parent.join("source");
    let tgt = root.path().join("target");
    fs::write(&src, b"new")?;
    fs::write(&tgt, b"old")?;
    let new_parent = moved.clone();
    let racer = Box::new(move || fs::rename(&parent, &new_parent).expect("move source parent"));
    let _scope = FsQuirks::install(
        root.path(),
        without_trash(
            NFS_SUPER_MAGIC,
            with_before(Quirks::default(), Op::Rename, "target", 0, racer),
        ),
    );
    guarded_move(&src, &tgt, guarded_progress(&src)).expect_err("source parent moved");
    assert_eq!(fs::read(moved.join("source"))?, b"new");
    assert_eq!(fs::read(&tgt)?, b"old");
    assert!(originals_folder(root.path())?.is_none());
    Ok(())
}

#[test]
fn guarded_move_replace_discards_cross_device_stage_when_source_changes()
-> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let root = tempfile::tempdir()?;
    let (from, to) = (root.path().join("from"), root.path().join("to"));
    fs::create_dir(&from)?;
    fs::create_dir(&to)?;
    let (src, tgt) = (from.join("source"), to.join("target"));
    let saved = from.join("saved");
    fs::write(&src, b"new")?;
    fs::write(&tgt, b"old")?;
    let _source = FsQuirks::install(&from, Quirks::default());
    let target = FsQuirks::install(
        &to,
        with_before(
            without_trash(TMPFS_MAGIC, Quirks::default()),
            Op::Write,
            "*",
            0,
            substitute(&src, &saved),
        ),
    );
    guarded_move(&src, &tgt, guarded_progress(&src)).expect_err("source changed during copy");
    assert_eq!(target.count(Op::Exchange), 0);
    assert_eq!(fs::read(&saved)?, b"new");
    assert_eq!(fs::read(&src)?, b"new arrival");
    expect_left(&tgt, false, b"old", &["target"]);
    Ok(())
}

#[test]
fn guarded_copy_replace_checks_the_opened_file_even_if_the_name_is_restored()
-> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    for op in [Op::OpenSource, Op::OpenAt] {
        let root = tempfile::tempdir()?;
        let (src, tgt) = setup_pair(root.path(), false)?;
        if op == Op::OpenAt {
            fs::remove_file(&src)?;
            std::os::unix::fs::symlink("missing", &src)?;
        }
        let saved = root.path().join("saved");
        let mut q = with_before(
            without_trash(TMPFS_MAGIC, Quirks::default()),
            op,
            "source",
            0,
            substitute(&src, &saved),
        );
        let (s, other) = (src.clone(), root.path().join("other"));
        q.after.push((
            op,
            "source",
            0,
            Box::new(move || {
                fs::rename(&s, &other).expect("remove substitute");
                fs::rename(&saved, &s).expect("restore original");
            }),
        ));
        let _scope = FsQuirks::install(root.path(), q);
        let progress = guarded_progress(&src);
        let replace = || {
            glib::MainContext::default().block_on(replace_local_with(
                gio::File::for_path(&src),
                gio::File::for_path(&tgt),
                false,
                gio::Cancellable::new(),
                None,
                Copying {
                    progress: Some(progress.clone()),
                    ..Copying::default()
                },
                &|_, _| {},
            ))
        };
        replace().expect_err("opened substitute");
        assert_eq!(fs::read(&tgt)?, b"old");
        assert_eq!(fs::read(root.path().join("other"))?, b"new arrival");
        replace()?;
        if op == Op::OpenAt {
            assert_eq!(fs::read_link(&tgt)?, Path::new("missing"));
        } else {
            assert_eq!(fs::read(&tgt)?, b"new");
        }
    }
    Ok(())
}

#[test]
fn substituted_source_target_and_taken_name_safety() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let root = tempfile::tempdir()?;
    let (s_dir, d_dir) = (root.path().join("s"), root.path().join("d"));
    fs::create_dir(&s_dir)?;
    fs::create_dir(&d_dir)?;
    let (src, orig_s, tgt) = (
        s_dir.join("source"),
        s_dir.join("orig"),
        d_dir.join("target"),
    );
    fs::write(&src, b"new")?;
    fs::write(&tgt, b"old")?;
    let _s = FsQuirks::install(&s_dir, Quirks::default());
    let _d = FsQuirks::install(
        &d_dir,
        with_before(
            Quirks::default(),
            Op::Write,
            "*",
            0,
            substitute(&src, &orig_s),
        ),
    );
    let (res, kept) = replace_collecting(&src, &tgt, true, |r| r.kept);
    res?;
    assert!(
        fs::read(&tgt)? == b"new"
            && fs::read(&src)? == b"new arrival"
            && fs::read(&orig_s)? == b"new"
    );
    assert_eq!(
        kept,
        [crate::services::KeptItem {
            location: Location::local(&src),
            cause: crate::services::KeptCause::Changed
        }]
    );

    let root = tempfile::tempdir()?;
    let (src, tgt) = setup_pair(root.path(), false)?;
    let orig_t = root.path().join("orig");
    let _s = FsQuirks::install(
        root.path(),
        with_before(
            Quirks::default(),
            Op::Clone,
            "*",
            0,
            substitute(&tgt, &orig_t),
        ),
    );
    assert!(
        replace(&src, &tgt, false)
            .expect_err("subst")
            .to_string()
            .contains("changed")
    );
    assert!(fs::read(&tgt)? == b"new arrival" && fs::read(&orig_t)? == b"old");

    for (skip, saves_over) in [(1usize, false), (0, true)] {
        let root = tempfile::tempdir()?;
        let (src, tgt) = setup_pair(root.path(), false)?;
        let (t, saved) = (tgt.clone(), root.path().join("saved"));
        let racer: Racer = Box::new(move || {
            if saves_over {
                let _ = fs::write(&saved, b"racer");
                let _ = fs::rename(&saved, &t);
            } else {
                let _ = fs::write(&t, b"racer");
            }
        });
        let _q = FsQuirks::install(
            root.path(),
            without_trash(
                NFS_SUPER_MAGIC,
                with_before(Quirks::default(), Op::Rename, "target", skip, racer),
            ),
        );
        let err = replace_reporting(&src, &tgt, false).0.expect_err("racer");
        let kept = originals_folder(root.path())?.ok_or("kept")?;
        assert!(err.message().contains(&format!("{kept}/target")) && fs::read(&src)? == b"new");
        assert_eq!(
            fs::read(root.path().join(&kept).join("target"))?,
            if saves_over {
                &b"racer"[..]
            } else {
                &b"old"[..]
            }
        );
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum Meanwhile {
    Evicted,
    ReplacedAlike,
    EvictedNoIno,
    ReplacedNoIno,
}

#[test]
fn a_target_is_replaced_only_while_its_mount_still_knows_it() -> Result<(), Box<dyn Error>> {
    use Meanwhile::*;
    let _serial = serial()?;
    if !base_offers(&FILE_HANDLES)? {
        return Ok(());
    }
    let samba = || Quirks {
        births: Births::MadeUp,
        ..Quirks::cifs()
    };
    let nfs3_reuse = || Quirks {
        reused_inodes: Some("target"),
        ..Quirks::nfs3()
    };
    let hour_ago = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)?
        .as_secs()
        - 3600;

    for (preset, mw, replaced) in [
        (Quirks::vfat as Preset, Evicted, true),
        (Quirks::sshfs, ReplacedAlike, false),
        (nfs3_reuse, ReplacedAlike, false),
        (samba, EvictedNoIno, true),
        (samba, ReplacedNoIno, false),
    ] {
        let root = tempfile::tempdir()?;
        let share = root.path().join("share");
        fs::create_dir(&share)?;
        let (src, tgt) = setup_pair(&share, false)?;
        let arr = root.path().join("arrival");
        fs::write(&arr, b"OLD")?;
        set_times(&tgt, hour_ago, 0)?;
        set_times(&arr, hour_ago, 0)?;
        if matches!(mw, ReplacedNoIno) && !a_later_change_time(&arr, &tgt, hour_ago)? {
            continue;
        }

        let happened = Arc::new(AtomicBool::new(false));
        let (sh, a2, done) = (share.clone(), arr.clone(), happened.clone());
        let racer: Racer = Box::new(move || {
            let t = sh.join("target");
            let ok = match mw {
                Evicted => evict(&t),
                ReplacedAlike => fs::rename(&a2, &t).is_ok(),
                EvictedNoIno => autodisable_serverino(&sh) && evict(&t),
                ReplacedNoIno => autodisable_serverino(&sh) && fs::rename(&a2, &t).is_ok(),
            };
            done.store(ok, Ordering::Release);
        });
        let _s = FsQuirks::install(
            &share,
            Quirks {
                trash: Trash::Unsupported,
                before: vec![(Op::OpenSource, "source", 0, racer)],
                ..preset()
            },
        );
        let (res, _) = replace_reporting(&src, &tgt, false);
        assert!(happened.load(Ordering::Acquire) && names(&share)? == ["source", "target"]);
        if replaced {
            assert!(res.is_ok() && fs::read(&tgt)? == b"new");
        } else {
            assert!(
                res.expect_err("changed").to_string().contains("changed")
                    && fs::read(&tgt)? == b"OLD"
            );
        }
    }
    Ok(())
}

#[test]
fn an_exchange_that_took_effect_despite_its_error_keeps_the_original() -> Result<(), Box<dyn Error>>
{
    let _serial = serial()?;
    for (errno, dir) in [
        (Errno::IO, false),
        (Errno::IO, true),
        (Errno::ACCESS, false),
        (Errno::ACCESS, true),
    ] {
        let row = format!("{errno:?}, folder {dir}");
        let root = tempfile::tempdir()?;
        let (src, tgt) = setup_pair(root.path(), dir)?;
        let _q = FsQuirks::install(
            root.path(),
            without_trash(
                TMPFS_MAGIC,
                Quirks {
                    lost_reply: vec![(Op::Exchange, "target", errno)],
                    ..Quirks::default()
                },
            ),
        );
        let (res, rep) = replace_reporting(&src, &tgt, false);
        assert_eq!(read_item(&tgt, dir)?, b"new", "{row}");
        if errno == Errno::IO {
            assert!(res.is_ok(), "{row}: {res:?}");
            assert_eq!(rep, [ReplacedOriginal::Deleted], "{row}");
            assert_eq!(names(root.path())?, ["source", "target"], "{row}");
        } else {
            // A refusal names no lost reply, so the swap goes unnoticed and what lies aside
            // is not the copy: it stays for recovery.
            assert!(res.is_err() && rep.is_empty(), "{row}: {res:?}");
            let aside = originals_folder(root.path())?.ok_or("the original stays aside")?;
            let original = root.path().join(aside).join("target");
            assert_eq!(read_item(&original, dir)?, b"old", "{row}");
        }
    }
    Ok(())
}

#[test]
fn exchange_rollback_io_failure_evacuates_staged_copy_without_originals_leftover()
-> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    for dir in [false, true] {
        let root = tempfile::tempdir()?;
        let (src, tgt) = setup_pair(root.path(), dir)?;
        let _q = FsQuirks::install(
            root.path(),
            without_trash(
                TMPFS_MAGIC,
                with_fail(
                    Quirks {
                        exchange: Exchange::Rejected,
                        ..Quirks::default()
                    },
                    Op::Rename,
                    "target",
                    1,
                    Errno::IO,
                ),
            ),
        );
        let (res, rep) = replace_reporting(&src, &tgt, false);
        assert!(res.is_err() && rep.is_empty());
        assert_eq!(read_item(&tgt, dir)?, b"old");
        assert!(
            originals_folder(root.path())?.is_none(),
            "aborted staged copy must be cleaned/evacuated and .strata-originals-* removed"
        );
        if dir {
            for extra in names(root.path())?
                .into_iter()
                .filter(|name| name != "source" && name != "target")
            {
                assert!(
                    extra.starts_with(crate::model::hidden_names::HiddenName::Copy.prefix()),
                    "unexpected leftover entry after dir rollback evacuation: {extra}"
                );
            }
        } else {
            assert_eq!(names(root.path())?, ["source", "target"]);
        }
    }
    Ok(())
}

#[test]
fn exchange_rollback_racer_exists_preserves_racer_without_originals_leftover()
-> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let root = tempfile::tempdir()?;
    let (src, tgt) = setup_pair(root.path(), false)?;
    let stage_name = Arc::new(std::sync::Mutex::new(None::<String>));
    let (dir_a, recorded_a) = (root.path().to_path_buf(), stage_name.clone());
    let (dir_b, recorded_b) = (root.path().to_path_buf(), stage_name.clone());
    let mut quirks = without_trash(
        TMPFS_MAGIC,
        Quirks {
            exchange: Exchange::Rejected,
            ..Quirks::default()
        },
    );
    quirks.before.push((
        Op::Rename,
        "target",
        0,
        Box::new(move || {
            let found = names(&dir_a)
                .expect("ok")
                .into_iter()
                .find(|n| n.starts_with(".strata-copy-"));
            *recorded_a.lock().expect("ok") = found;
        }),
    ));
    quirks.before.push((
        Op::Exchange,
        "target",
        0,
        Box::new(move || {
            let name = recorded_b.lock().expect("ok").clone().expect("stage");
            fs::write(dir_b.join(name), b"racer").expect("ok");
        }),
    ));
    let _q = FsQuirks::install(root.path(), quirks);
    let (res, rep) = replace_reporting(&src, &tgt, false);
    assert!(res.is_err() && rep.is_empty());
    assert_eq!(fs::read(&tgt)?, b"old");
    let raced = stage_name.lock().expect("ok").clone().expect("stage");
    assert_eq!(fs::read(root.path().join(&raced))?, b"racer");
    assert!(
        originals_folder(root.path())?.is_none(),
        "rollback Exists must not strand staged copy inside .strata-originals-*"
    );
    assert_eq!(names(root.path())?, [raced.as_str(), "source", "target"]);
    Ok(())
}

#[test]
fn exchange_unconfirmed_move_aside_does_not_strand_staged_copy_in_originals()
-> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    for rollback_fails in [false, true] {
        let root = tempfile::tempdir()?;
        let (src, tgt) = setup_pair(root.path(), false)?;
        let dir_path = root.path().to_path_buf();
        let mut quirks = without_trash(0x4d44, Quirks::vfat());
        quirks.lost_reply.push((Op::Rename, "target", Errno::IO));
        quirks.after.push((
            Op::Rename,
            "target",
            0,
            Box::new(move || {
                let aside = originals_folder(&dir_path).expect("ok").expect("aside");
                assert!(evict(&dir_path.join(aside).join("target")));
            }),
        ));
        if rollback_fails {
            quirks.fail.push((Op::Rename, "target", 1, Errno::IO));
        }
        let _q = FsQuirks::install(root.path(), quirks);
        let (res, rep) = replace_reporting(&src, &tgt, false);
        assert!(res.is_err() && rep.is_empty());
        assert_eq!(fs::read(&tgt)?, b"old");
        assert!(
            originals_folder(root.path())?.is_none(),
            "Unconfirmed move_aside must not strand staged copy inside .strata-originals-*"
        );
        let left = names(root.path())?;
        if rollback_fails {
            let [stage, rest @ ..] = left.as_slice() else {
                panic!("nothing left");
            };
            assert!(stage.starts_with(".strata-copy-"), "{left:?}");
            assert_eq!(fs::read(root.path().join(stage))?, b"new");
            assert_eq!(rest, ["source", "target"]);
        } else {
            assert_eq!(left, ["source", "target"]);
        }
    }
    Ok(())
}
