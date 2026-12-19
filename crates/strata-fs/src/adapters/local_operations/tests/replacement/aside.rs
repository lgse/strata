// SPDX-License-Identifier: MIT

use super::super::super::{
    fs_ops::{Entry, fs},
    placement::{PlaceError, RenameFailure, put_back, set_aside},
};
use super::fs_quirks::{autodisable_serverino, evict, renumbered};
use super::*;

fn set_mode(path: &Path, mode: u32) -> io::Result<()> {
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
}

#[test]
fn aside_fallback_exchange_learning_and_unsafe_mount_refusal() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    for (q, dir, mv, trashes) in [
        (
            without_trash(FUSE_SUPER_MAGIC, Quirks::vboxsf()),
            true,
            false,
            0,
        ),
        (
            Quirks {
                trash: Trash::SucceedsWithoutMoving,
                fs_type: Some(NFS_SUPER_MAGIC),
                ..Quirks::default()
            },
            false,
            true,
            1,
        ),
        (
            without_trash(
                FUSE_SUPER_MAGIC,
                Quirks {
                    exchange: Exchange::IgnoredOverwrites,
                    ..Quirks::default()
                },
            ),
            false,
            false,
            0,
        ),
    ] {
        let root = tempfile::tempdir()?;
        let (src, tgt) = setup_pair(root.path(), dir)?;
        let s = FsQuirks::install(root.path(), q);
        let (res, rep) = replace_reporting(&src, &tgt, mv);
        assert!(
            res.is_ok() && rep == [ReplacedOriginal::Deleted] && s.used_name(".strata-originals-*")
        );
        assert_eq!((s.count(Op::Exchange), s.count(Op::Trash)), (0, trashes));
    }

    let root = tempfile::tempdir()?;
    let (src, tgt) = (root.path().join("source"), root.path().join("target"));
    write_item(&src, true, b"new")?;
    fs::create_dir(&tgt)?;
    set_mode(&tgt, 0o555)?;
    let q = FsQuirks::install(root.path(), without_trash(TMPFS_MAGIC, Quirks::default()));
    let (res, rep) = replace_reporting(&src, &tgt, false);
    let _ = set_mode(&tgt, 0o755);
    assert!(
        res.is_ok()
            && rep == [ReplacedOriginal::Deleted]
            && q.count(Op::Exchange) == 1
            && mount_capabilities(q.key()).exchange != Some(false)
    );

    let root = tempfile::tempdir()?;
    let (src, tgt) = (root.path().join("source"), root.path().join("target"));
    fs::write(&src, b"new")?;
    let q = FsQuirks::install(
        root.path(),
        without_trash(
            TMPFS_MAGIC,
            Quirks {
                exchange: Exchange::Rejected,
                ..Quirks::default()
            },
        ),
    );
    for exchanges in [1, 0] {
        fs::write(&tgt, b"old")?;
        q.clear_calls();
        assert!(
            replace_reporting(&src, &tgt, false).0.is_ok() && q.count(Op::Exchange) == exchanges
        );
    }
    assert_eq!(mount_capabilities(q.key()).exchange, Some(false));

    let root = tempfile::tempdir()?;
    let (src, tgt) = setup_pair(root.path(), false)?;
    let q = FsQuirks::install(
        root.path(),
        without_trash(FUSE_SUPER_MAGIC, Quirks::without_placement()),
    );
    assert!(
        replace(&src, &tgt, false)
            .expect_err("unsafe")
            .message()
            .contains("replaced safely")
            && q.count(Op::OpenSource) == 0
    );
    expect_left(&tgt, false, b"old", &["source", "target"]);
    Ok(())
}

#[test]
fn aside_rollback_and_flush_durability_barrier() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let vfat = || Quirks {
        exchange: Exchange::Rejected,
        ..Quirks::vfat()
    };
    for (kind, preset, skip, evicted) in [
        ("ro-dir", Quirks::default as Preset, 2usize, false),
        ("vfat", vfat, 3, true),
        ("link", Quirks::sshfs, 1, false),
    ] {
        let root = tempfile::tempdir()?;
        let (src, tgt) = (root.path().join("source"), root.path().join("target"));
        let dir = kind == "ro-dir";
        write_item(&src, dir, b"new")?;
        match kind {
            "link" => std::os::unix::fs::symlink("old", &tgt)?,
            "ro-dir" => {
                write_item(&tgt, true, b"old")?;
                set_mode(&tgt, 0o555)?;
            }
            _ => write_item(&tgt, false, b"old")?,
        }
        let orig = (inode(&tgt)?, forced_mode(&tgt)?);
        let base = preset();
        let mut q = without_trash(
            base.fs_type.unwrap_or(NFS_SUPER_MAGIC),
            with_fail(base, Op::Rename, "target", skip, Errno::IO),
        );
        if evicted {
            let d = root.path().to_path_buf();
            q = with_before(
                q,
                Op::Rename,
                "target",
                skip,
                Box::new(move || {
                    let aside = originals_folder(&d).expect("ok").expect("ok");
                    assert!(evict(&d.join(aside).join("target")));
                }),
            );
        }
        let scope = FsQuirks::install(root.path(), q);
        let (res, rep) = replace_reporting(&src, &tgt, false);
        let left = (inode(&tgt)?, fs::symlink_metadata(&tgt)?.mode());
        if dir {
            set_mode(&tgt, 0o755)?;
        }
        assert!(
            res.is_err()
                && rep.is_empty()
                && scope.used_name(".strata-originals-*")
                && names(root.path())? == ["source", "target"]
        );
        if kind == "link" {
            assert_eq!(fs::read_link(&tgt)?, Path::new("old"));
        } else {
            assert_eq!((left, read_item(&tgt, dir)?), (orig, b"old".to_vec()));
        }
    }

    for flushed in [true, false] {
        let root = tempfile::tempdir()?;
        let (src, tgt) = setup_pair(root.path(), false)?;
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (rec, watched) = (seen.clone(), root.path().to_path_buf());
        let mut q = without_trash(
            NFS_SUPER_MAGIC,
            with_before(
                Quirks::default(),
                Op::SyncFs,
                "*",
                0,
                Box::new(move || {
                    rec.lock()
                        .expect("ok")
                        .push(originals_folder(&watched).is_ok_and(|f| f.is_some()));
                }),
            ),
        );
        if !flushed {
            q = with_fail(q, Op::SyncFs, "*", 0, Errno::IO);
        }
        let _s = FsQuirks::install(root.path(), q);
        let (res, _) = replace_reporting(&src, &tgt, false);
        assert!(*seen.lock().expect("ok") == [true] && fs::read(&tgt)? == b"new");
        if flushed {
            assert!(res.is_ok() && names(root.path())? == ["source", "target"]);
        } else {
            let aside = originals_folder(root.path())?.ok_or("aside")?;
            assert!(
                fs::read(root.path().join(&aside).join("target"))? == b"old"
                    && res.expect_err("kept").message().contains(&aside)
            );
        }
    }
    Ok(())
}

#[test]
fn set_aside_rejects_modified_file_with_cached_cifs_noserverino_identity()
-> Result<(), Box<dyn Error>> {
    let root = tempfile::tempdir()?;
    let target = root.path().join("target");
    fs::write(&target, b"old")?;
    let _scope = FsQuirks::install(root.path(), Quirks::cifs_noserverino());
    assert!(autodisable_serverino(root.path()));
    let parent = open_local_parent_directory(root.path())?;
    let recorded = fs().stat(Entry::new(&parent, OsStr::new("target")), false)?;
    fs::write(&target, b"modified-replacement")?;
    let res = set_aside(
        fs(),
        Entry::new(&parent, OsStr::new("target")),
        recorded.identity,
        recorded.kept_attributes(),
    )
    .map(drop);
    assert_eq!(res, Err(RenameFailure::Place(PlaceError::Changed)));
    assert_eq!(fs::read(&target)?, b"modified-replacement");
    assert_eq!(names(root.path())?, ["target"]);
    Ok(())
}

#[test]
fn set_aside_rejects_a_lookalike_where_no_birth_time_proves_a_renumbered_file()
-> Result<(), Box<dyn Error>> {
    let root = tempfile::tempdir()?;
    let (target, theirs) = (root.path().join("target"), root.path().join("theirs"));
    fs::write(&target, b"old")?;
    let modified = fs::metadata(&target)?.modified()?;
    let _scope = FsQuirks::install(root.path(), Quirks::exfat_fuse());
    let parent = open_local_parent_directory(root.path())?;
    let recorded = fs().stat(Entry::new(&parent, OsStr::new("target")), false)?;
    fs::write(&theirs, b"new")?;
    fs::File::options()
        .write(true)
        .open(&theirs)?
        .set_modified(modified)?;
    fs::rename(&theirs, &target)?;
    let res = set_aside(
        fs(),
        Entry::new(&parent, OsStr::new("target")),
        recorded.identity,
        recorded.kept_attributes(),
    )
    .map(drop);
    assert_eq!(res, Err(RenameFailure::Place(PlaceError::Changed)));
    assert_eq!(fs::read(&target)?, b"new");
    assert_eq!(names(root.path())?, ["target"]);
    Ok(())
}

#[test]
fn set_aside_and_put_back_succeed_when_rename_renews_inode_number() -> Result<(), Box<dyn Error>> {
    for (preset, dir, renumber_put_back) in [
        (Quirks::vfat as Preset, false, false),
        (Quirks::vfat, true, false),
        (Quirks::exfat, true, false),
        (Quirks::exfat, true, true),
        (Quirks::exfat_fuse, false, false),
        (Quirks::exfat_fuse, false, true),
        (Quirks::exfat_fuse, true, false),
        (Quirks::cifs_noserverino, false, false),
        (Quirks::cifs_noserverino, true, false),
        (Quirks::vfat, false, true),
        (Quirks::exfat_fuse, true, true),
    ] {
        let root = tempfile::tempdir()?;
        let target = root.path().join("target");
        write_item(&target, dir, b"old")?;
        let d = root.path().to_path_buf();
        let mut q = preset();
        let skip = usize::from(renumber_put_back);
        q.after.push((
            Op::Rename,
            "target",
            skip,
            Box::new(move || {
                if renumber_put_back {
                    renumbered(&d.join("target"));
                } else {
                    let aside = originals_folder(&d).expect("ok").expect("originals");
                    renumbered(&d.join(aside).join("target"));
                }
            }),
        ));
        let scope = FsQuirks::install(root.path(), q);
        let parent = open_local_parent_directory(root.path())?;
        let recorded = fs().stat(Entry::new(&parent, OsStr::new("target")), false)?;
        let aside = set_aside(
            fs(),
            Entry::new(&parent, OsStr::new("target")),
            recorded.identity,
            recorded.kept_attributes(),
        )
        .expect("set_aside must accept renewed inode on Renewed mount");
        put_back(fs(), parent.as_fd(), &aside, OsStr::new("target"))
            .expect("put_back must accept renewed inode on Renewed mount");
        assert_eq!(scope.count(Op::OpenDir), 0);
        assert_eq!(read_item(&target, dir)?, b"old");
        assert_eq!(names(root.path())?, ["target"]);
    }
    Ok(())
}

#[test]
fn set_aside_cleans_up_originals_folder_on_create_stat_or_lost_mkdir_error()
-> Result<(), Box<dyn Error>> {
    let cases = [
        with_fail(
            Quirks::default(),
            Op::Stat,
            ".strata-originals-*",
            0,
            Errno::IO,
        ),
        Quirks {
            lost_reply: vec![(Op::Mkdir, ".strata-originals-*", Errno::IO)],
            ..Quirks::default()
        },
    ];
    for q in cases {
        let root = tempfile::tempdir()?;
        let target = root.path().join("target");
        fs::write(&target, b"old")?;
        let _scope = FsQuirks::install(root.path(), q);
        let parent = open_local_parent_directory(root.path())?;
        let recorded = fs().stat(Entry::new(&parent, OsStr::new("target")), false)?;
        let res = set_aside(
            fs(),
            Entry::new(&parent, OsStr::new("target")),
            recorded.identity,
            recorded.kept_attributes(),
        )
        .map(drop);
        assert_eq!(res, Err(RenameFailure::Place(PlaceError::Io(Errno::IO))));
        assert_eq!(fs::read(&target)?, b"old");
        assert_eq!(names(root.path())?, ["target"]);
    }
    Ok(())
}
