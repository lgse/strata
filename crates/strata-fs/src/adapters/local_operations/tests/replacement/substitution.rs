// SPDX-License-Identifier: MIT

use std::sync::atomic::Ordering;

use super::fs_quirks::{autodisable_serverino, evict};
use super::*;

#[test]
fn substituted_source_target_and_taken_name_safety() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    // Cross-volume replacing move keeps a substituted source and reports KeptCause::Changed.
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

    // Replacement stops before exchanging a substituted target.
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

    // Taken target name during aside replacement keeps original aside and names it.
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
