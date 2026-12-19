// SPDX-License-Identifier: MIT

use std::sync::atomic::Ordering;

use super::fs_quirks::{autodisable_serverino, evict};
use super::*;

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
