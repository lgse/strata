// SPDX-License-Identifier: MIT

use super::*;

fn run_staged(
    dir: &Path,
    arch: &Path,
    conflict: TransferConflict,
    flag: Arc<AtomicBool>,
    write: impl FnOnce(fs::File) -> Result<(), ArchiveError> + Send + 'static,
) -> Staged {
    glib::MainContext::default()
        .block_on(write_staged_archive(dir, arch, conflict, flag, None, write))
}

#[test]
fn keep_both_and_staging_privacy_cancel_and_close_boundaries() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let root = tempfile::tempdir()?;

    // Collisions during publish retry without re-encoding, including compound extensions and sshfs EPERM.
    let dest = root.path().join("tgz");
    fs::create_dir(&dest)?;
    let arch = dest.join("archive.part.tar.gz");
    let first = dest.join("archive.part (1).tar.gz");
    fs::create_dir(dest.join("archive.part (2).tar.gz"))?;
    std::os::unix::fs::symlink("missing", dest.join("archive.part (3).tar.gz"))?;
    let encoded = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let (we, la, lf) = (encoded.clone(), arch.clone(), first.clone());
    let (published, orig, _) = run_staged(
        &dest,
        &arch,
        TransferConflict::KeepBoth,
        never_cancelled(),
        move |mut f| {
            we.fetch_add(1, Ordering::Relaxed);
            f.write_all(b"new").map_err(|e| e.to_string())?;
            fs::write(la, b"late").map_err(|e| e.to_string())?;
            fs::write(lf, b"late1").map_err(|e| e.to_string())?;
            Ok(())
        },
    )?;
    assert!(
        published == "archive.part (4).tar.gz"
            && orig.is_none()
            && encoded.load(Ordering::Relaxed) == 1
    );
    assert!(
        fs::read(dest.join(&published))? == b"new" && stages(&dest, COMPRESSION_STAGE)?.is_empty()
    );

    let ed = tempfile::tempdir()?;
    fs::write(ed.path().join("existing.zip"), b"orig")?;
    fs::write(ed.path().join("existing (1).zip"), b"num")?;
    let _eq = FsQuirks::install(
        ed.path(),
        Quirks {
            collisions_as_eperm: true,
            ..Quirks::without_rename_flags()
        },
    );
    assert_eq!(
        publish_replacement(ed.path(), TransferConflict::KeepBoth).0,
        Ok(("existing (2).zip".into(), None))
    );

    // Private 0o600 stage during write, original mode on replace, umask mode on new, and cancel waits for worker exit.
    let hroot = tempdir_on_home_device()?;
    let harch = hroot.path().join("archive.zip");
    let _trash = HomeTrashGuard::new(&harch);
    fs::write(&harch, b"original")?;
    fs::set_permissions(&harch, fs::Permissions::from_mode(0o640))?;
    let w = HeldWriter::default();
    let hold = w.hold();
    let (hd, ha) = (hroot.path().to_path_buf(), harch.clone());
    let mut t = w.spawn(async move {
        write_staged_archive(
            &hd,
            &ha,
            TransferConflict::ReplaceExisting,
            never_cancelled(),
            None,
            move |mut f| {
                f.write_all(b"replacement").map_err(|e| e.to_string())?;
                Ok(hold()?)
            },
        )
        .await
    });
    w.wait_until_held(&mut t)?;
    assert_eq!(compression_stage_mode(hroot.path())?, 0o600);
    w.release();
    let (name, replaced, placed) = glib::MainContext::default().block_on(t)??;
    assert!(
        name == "archive.zip"
            && matches!(replaced, Some(ReplacedOriginal::Trashed(Some(_))))
            && placed.is_some()
    );
    assert_eq!(fs::metadata(&harch)?.permissions().mode() & 0o777, 0o640);

    let narch = root.path().join("new.zip");
    assert_eq!(
        stage_archive(root.path(), &narch, TransferConflict::FailIfExists, b"new")?.0,
        "new.zip"
    );
    assert_eq!(
        fs::metadata(&narch)?.permissions().mode() & 0o777,
        0o666 & !process_umask()
    );

    let croot = tempfile::tempdir()?;
    let carch = croot.path().join("existing.zip");
    fs::write(&carch, b"original")?;
    let wc = HeldWriter::default();
    let hold = wc.hold();
    let (finished, cancelled) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    let (tc, wc2, wf, cd, ca) = (
        cancelled.clone(),
        cancelled.clone(),
        finished.clone(),
        croot.path().to_path_buf(),
        carch.clone(),
    );
    let mut task = wc.spawn(async move {
        write_staged_archive(
            &cd,
            &ca,
            TransferConflict::ReplaceExisting,
            tc,
            None,
            move |mut f| {
                f.write_all(b"partial").map_err(|e| e.to_string())?;
                hold()?;
                wf.store(true, Ordering::Release);
                super::super::check_archive_cancelled(&wc2)
            },
        )
        .await
    });
    wc.wait_until_held(&mut task)?;
    cancelled.store(true, Ordering::Release);
    assert!(
        !finished.load(Ordering::Acquire) && stages(croot.path(), COMPRESSION_STAGE)?.len() == 1
    );
    wc.release();
    assert_eq!(
        glib::MainContext::default().block_on(task)?,
        Err(ArchiveError::Cancelled)
    );
    assert!(
        finished.load(Ordering::Acquire)
            && stages(croot.path(), COMPRESSION_STAGE)?.is_empty()
            && fs::read(&carch)? == b"original"
    );

    // Cancel at encoding boundary & EIO on close never publish.
    for close_err in [false, true] {
        let r = tempfile::tempdir()?;
        let arch = r.path().join("archive.zip");
        fs::write(&arch, b"original")?;
        let flag = Arc::new(AtomicBool::new(false));
        let mut quirks = Quirks {
            trash: Trash::Unsupported,
            ..Quirks::default()
        };
        if close_err {
            quirks
                .fail
                .push((Op::Close, ".strata-copy-*", 0, Errno::IO));
        }
        let _sc = FsQuirks::install(r.path(), quirks);
        let on_w = flag.clone();
        let res = run_staged(
            r.path(),
            &arch,
            TransferConflict::ReplaceExisting,
            flag,
            move |mut f| {
                f.write_all(b"replacement").map_err(|e| e.to_string())?;
                if !close_err {
                    on_w.store(true, Ordering::Release);
                }
                Ok(())
            },
        );
        assert_eq!(matches!(res, Err(ArchiveError::Failed(_))), close_err);
        assert!(stages(r.path(), COMPRESSION_STAGE)?.is_empty() && fs::read(&arch)? == b"original");
    }
    Ok(())
}

#[test]
fn replacement_safety_barriers_unplug_inodes_races_and_fallbacks() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;

    // Post-publish overwrite drops undo ownership; directory destination preserved; unsafe replace fails pre-encode.
    let r = tempdir_on_home_device()?;
    let arch = r.path().join("existing.zip");
    let _trash = HomeTrashGuard::new(&arch);
    fs::write(&arch, b"original")?;
    let over = arch.clone();
    let _q = FsQuirks::install(
        r.path(),
        Quirks {
            after: vec![(
                Op::Rename,
                "existing.zip",
                0,
                Box::new(move || fs::write(&over, b"other").expect("w")),
            )],
            ..Quirks::default()
        },
    );
    let (_, replaced, placed) = stage_archive(
        r.path(),
        &arch,
        TransferConflict::ReplaceExisting,
        b"archive",
    )?;
    assert!(
        matches!(replaced, Some(ReplacedOriginal::Trashed(_)))
            && placed.is_none()
            && fs::read(&arch)? == b"other"
    );

    let dr = tempfile::tempdir()?;
    let darch = dr.path().join("existing.zip");
    fs::create_dir(&darch)?;
    assert!(matches!(
        stage_archive(dr.path(), &darch, TransferConflict::ReplaceExisting, b"rep"),
        Err(ArchiveError::Failed(_))
    ));
    assert!(darch.is_dir() && stages(dr.path(), COMPRESSION_STAGE)?.is_empty());

    let ur = tempfile::tempdir()?;
    fs::write(ur.path().join("existing.zip"), b"orig")?;
    let _uq = FsQuirks::install(
        ur.path(),
        Quirks {
            trash: Trash::Unsupported,
            fs_type: Some(NFS_SUPER_MAGIC),
            ..Quirks::without_placement()
        },
    );
    let (res, encoded) = publish_replacement(ur.path(), TransferConflict::ReplaceExisting);
    assert!(
        matches!(res, Err(ArchiveError::Failed(m)) if m.contains("replaced safely")) && !encoded
    );

    // Set-aside vs exchange without trash, preserving mode; unplug after exchange keeps original aside.
    for (fs_type, aside) in [(NFS_SUPER_MAGIC, true), (TMPFS_MAGIC, false)] {
        let r = tempfile::tempdir()?;
        let arch = r.path().join("existing.zip");
        fs::write(&arch, b"orig")?;
        fs::set_permissions(&arch, fs::Permissions::from_mode(0o640))?;
        let q = FsQuirks::install(
            r.path(),
            Quirks {
                trash: Trash::Unsupported,
                fs_type: Some(fs_type),
                ..Quirks::default()
            },
        );
        assert_eq!(
            publish_replacement(r.path(), TransferConflict::ReplaceExisting).0,
            Ok(("existing.zip".into(), Some(ReplacedOriginal::Deleted)))
        );
        assert!(
            fs::read(&arch)? == b"replacement"
                && fs::metadata(&arch)?.permissions().mode() & 0o777 == 0o640
        );
        assert!(q.used_name(".strata-originals-*") && q.count(Op::Exchange) == usize::from(!aside));
    }

    let r = tempfile::tempdir()?;
    fs::write(r.path().join("existing.zip"), b"orig")?;
    let q = FsQuirks::install(
        r.path(),
        Quirks {
            trash: Trash::Unsupported,
            fs_type: Some(TMPFS_MAGIC),
            unplugged_after: Some((Op::Exchange, "existing.zip", 0)),
            ..Quirks::default()
        },
    );
    assert!(
        publish_replacement(r.path(), TransferConflict::ReplaceExisting)
            .0
            .is_err()
    );
    q.replug();
    let listed = names(r.path())?;
    let [origs, pub_name] = listed.as_slice() else {
        panic!("{listed:?}")
    };
    assert!(
        origs.starts_with(".strata-originals-")
            && pub_name == "existing.zip"
            && fs::read(r.path().join(origs).join("existing.zip"))? == b"orig"
    );

    // Durability barrier: ext4 syncfs EIO keeps original; cifs uses per-file sync_data.
    for (fs_type, fails) in [("ext4", true), ("cifs", false)] {
        let r = tempfile::tempdir()?;
        let arch = r.path().join("existing.zip");
        fs::write(&arch, b"orig")?;
        let q = FsQuirks::install(
            r.path(),
            Quirks {
                trash: Trash::Unsupported,
                fs_type: Some(TMPFS_MAGIC),
                mount_type: Some((fs_type, "rw")),
                fail: if fails {
                    vec![(Op::SyncFs, "*", 0, Errno::IO)]
                } else {
                    vec![]
                },
                ..Quirks::default()
            },
        );
        let (res, _) = publish_replacement(r.path(), TransferConflict::ReplaceExisting);
        assert!(fs::read(&arch)? == b"replacement" && (q.count(Op::SyncData) == 1) == !fails);
        if fails {
            let kept = names(r.path())?
                .into_iter()
                .find(|n| n != "existing.zip")
                .expect("kept");
            assert!(
                matches!(res, Err(ArchiveError::Failed(m)) if m.contains(&kept) && m.contains("writes may still be pending"))
            );
            assert_eq!(
                fs::read(r.path().join(&kept).join("existing.zip"))?,
                b"orig"
            );
        } else {
            assert_eq!(
                res,
                Ok(("existing.zip".into(), Some(ReplacedOriginal::Deleted)))
            );
        }
    }

    // Reused-inode detection refuses swapped target; mid-replace racer keeps racer's file aside.
    let r = tempfile::tempdir()?;
    let arch = r.path().join("existing.zip");
    fs::write(&arch, b"orig")?;
    let _q = FsQuirks::install(
        r.path(),
        Quirks {
            trash: Trash::Unsupported,
            fs_type: Some(NFS_SUPER_MAGIC),
            reused_inodes: Some("existing.zip"),
            ..Quirks::default()
        },
    );
    let ch = arch.clone();
    let res = run_staged(
        r.path(),
        &arch,
        TransferConflict::ReplaceExisting,
        never_cancelled(),
        move |mut f| {
            fs::remove_file(&ch).map_err(|e| e.to_string())?;
            fs::write(&ch, b"theirs").map_err(|e| e.to_string())?;
            recreated(&ch);
            f.write_all(b"replacement").map_err(|e| e.to_string())?;
            Ok(())
        },
    );
    assert!(res.is_err() && fs::read(&arch)? == b"theirs");

    let r = tempfile::tempdir()?;
    let arch = r.path().join("existing.zip");
    fs::write(&arch, b"orig")?;
    let (ra, saved) = (arch.clone(), r.path().join("saved"));
    let _q = FsQuirks::install(
        r.path(),
        Quirks {
            trash: Trash::Unsupported,
            fs_type: Some(NFS_SUPER_MAGIC),
            before: vec![(
                Op::Rename,
                "existing.zip",
                0,
                Box::new(move || {
                    let _ = fs::write(&saved, b"racer");
                    let _ = fs::rename(&saved, &ra);
                }),
            )],
            ..Quirks::default()
        },
    );
    let (res, _) = publish_replacement(r.path(), TransferConflict::ReplaceExisting);
    let kept = names(r.path())?
        .into_iter()
        .find(|n| n.starts_with(".strata-originals-"))
        .expect("kept");
    assert!(
        matches!(res, Err(ArchiveError::Failed(m)) if m.contains(&format!("{kept}/existing.zip")))
    );
    assert!(
        fs::read(r.path().join(&kept).join("existing.zip"))? == b"racer"
            && stages(r.path(), COMPRESSION_STAGE)?.is_empty()
    );
    Ok(())
}
