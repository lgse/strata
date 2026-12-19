// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn same_fs_replacing_move_ntfs_aliases_substitution_and_rollback() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    for (fs_type, preset, dir) in [
        (NFS_SUPER_MAGIC, Quirks::default as Preset, false),
        (FUSE_SUPER_MAGIC, Quirks::vboxsf, true),
    ] {
        let root = tempfile::tempdir()?;
        let (s_dir, d_dir) = (root.path().join("s"), root.path().join("d"));
        fs::create_dir(&s_dir)?;
        fs::create_dir(&d_dir)?;
        let (src, tgt) = (s_dir.join("item"), d_dir.join("item"));
        write_item(&src, dir, b"new")?;
        write_item(&tgt, dir, b"old")?;
        let moved = inode(&src)?;
        let q = FsQuirks::install(root.path(), without_trash(fs_type, preset()));
        let (res, rep) = replace_reporting(&src, &tgt, true);
        assert!(
            res.is_ok()
                && rep == [ReplacedOriginal::Deleted]
                && inode(&tgt)? == moved
                && !src.exists()
                && !q.used_name(".strata-copy-*")
        );
    }

    let (incoming, name) = ("y".repeat(237), "x".repeat(237));
    for fail_place in [false, true] {
        let root = tempfile::tempdir()?;
        let (s_dir, d_dir) = (root.path().join("s"), root.path().join("d"));
        fs::create_dir(&s_dir)?;
        fs::create_dir(&d_dir)?;
        let (src, tgt) = (s_dir.join(&incoming), d_dir.join(&name));
        write_item(&src, true, b"new")?;
        write_item(&tgt, true, b"old")?;
        let (moved, orig) = (inode(&src)?, inode(&tgt)?);
        let mut q = without_trash(
            FUSE_SUPER_MAGIC,
            Quirks {
                rename_flags: Support::Rejected(Errno::INVAL),
                ..Quirks::ntfs_3g()
            },
        );
        if fail_place {
            q = with_fail(q, Op::Rename, "y*", 1, Errno::ACCESS);
        }
        let scope = FsQuirks::install(root.path(), q);
        let (res, rep) = replace_reporting(&src, &tgt, true);
        let (kept, want_rep) = if fail_place {
            (orig, vec![])
        } else {
            (moved, vec![ReplacedOriginal::Deleted])
        };
        assert!(
            res.is_err() == fail_place
                && rep == want_rep
                && inode(&tgt)? == kept
                && src.exists() == fail_place
                && !scope.used_name(".strata-copy-*")
        );
    }

    let root = tempfile::tempdir()?;
    let (photo, link) = (root.path().join("Photo.txt"), root.path().join("link.txt"));
    fs::write(&photo, b"photo")?;
    fs::hard_link(&photo, &link)?;
    let orig = inode(&photo)?;
    let _q = FsQuirks::install(
        root.path(),
        without_trash(
            NFS_SUPER_MAGIC,
            Quirks {
                case_insensitive: true,
                ..Quirks::default()
            },
        ),
    );
    let (aliased, a_rep) = replace_reporting(&photo, &root.path().join("photo.txt"), false);
    let (linked, l_rep) = replace_reporting(&photo, &link, false);
    assert!(
        aliased.is_ok()
            && a_rep.is_empty()
            && linked.is_ok()
            && l_rep == [ReplacedOriginal::Deleted]
    );
    assert!(
        inode(&photo)? == orig
            && fs::symlink_metadata(&photo)?.nlink() == 1
            && inode(&link)? != orig
    );

    for subst in [true, false] {
        let root = tempfile::tempdir()?;
        let (src, tgt) = setup_pair(root.path(), false)?;
        let kept = root.path().join("preserved");
        let orig = inode(&tgt)?;
        let q = if subst {
            with_before(
                Quirks::default(),
                Op::Rename,
                "target",
                0,
                substitute(&src, &kept),
            )
        } else {
            with_fail(Quirks::default(), Op::Rename, "source", 0, Errno::IO)
        };
        let scope = FsQuirks::install(root.path(), without_trash(NFS_SUPER_MAGIC, q));
        let (res, rep) = replace_reporting(&src, &tgt, true);
        assert!(res.is_err() && rep.is_empty() && inode(&tgt)? == orig);
        if subst {
            assert!(
                res.expect_err("err").message().contains("changed") && fs::read(&kept)? == b"new"
            );
        } else {
            assert!(scope.used_name(".strata-originals-*") && fs::read(&src)? == b"new");
        }
    }
    Ok(())
}

#[test]
fn same_fs_replacing_move_without_trash_refuses_before_setting_aside_when_unsafe()
-> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    for (preset, dir, trash) in [
        (
            Quirks::without_folder_placement as Preset,
            true,
            Trash::Unsupported,
        ),
        (Quirks::without_placement, false, Trash::Unsupported),
        (
            Quirks::without_folder_placement,
            true,
            Trash::SucceedsWithoutMoving,
        ),
        (
            Quirks::without_placement,
            false,
            Trash::SucceedsWithoutMoving,
        ),
    ] {
        let root = tempfile::tempdir()?;
        let (src, tgt) = setup_pair(root.path(), dir)?;
        let orig = inode(&tgt)?;
        let scope = FsQuirks::install(
            root.path(),
            Quirks {
                trash,
                fs_type: Some(FUSE_SUPER_MAGIC),
                ..preset()
            },
        );
        let (res, rep) = replace_reporting(&src, &tgt, true);
        let err = res.expect_err("unsafe same-mount replacing move must refuse upfront");
        assert!(
            err.message().contains("replaced safely"),
            "unexpected error for dir={dir}, trash={trash:?}: {}",
            err.message()
        );
        assert!(rep.is_empty());
        assert!(
            !scope.used_name(".strata-originals-*"),
            "target must not be moved into .strata-originals-* when set-aside is unsafe"
        );
        assert!(originals_folder(root.path())?.is_none());
        assert_eq!(inode(&tgt)?, orig);
        expect_left(&tgt, dir, b"old", &["source", "target"]);
        assert_eq!(read_item(&src, dir)?, b"new");
    }

    // Files remain replaceable on a mount that only lacks folder placement.
    let root = tempfile::tempdir()?;
    let (src, tgt) = setup_pair(root.path(), false)?;
    let moved = inode(&src)?;
    let _scope = FsQuirks::install(
        root.path(),
        without_trash(FUSE_SUPER_MAGIC, Quirks::without_folder_placement()),
    );
    let (res, rep) = replace_reporting(&src, &tgt, true);
    assert!(
        res.is_ok()
            && rep == [ReplacedOriginal::Deleted]
            && inode(&tgt)? == moved
            && !src.exists()
            && originals_folder(root.path())?.is_none()
    );
    Ok(())
}

fn alias_inode_quirks(trash: Trash) -> Quirks {
    Quirks {
        case_insensitive: true,
        alias_inodes: true,
        trash,
        fs_type: Some(FUSE_SUPER_MAGIC),
        ..Quirks::default()
    }
}

#[test]
fn a_same_named_item_is_replaced_between_folders_that_report_one_identity()
-> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    for dir in [false, true] {
        let root = tempfile::tempdir()?;
        let (snapshot, live) = (
            root.path().join("snapshot/docs"),
            root.path().join("live/docs"),
        );
        fs::create_dir_all(&snapshot)?;
        fs::create_dir_all(&live)?;
        let (src, tgt) = (snapshot.join("item"), live.join("item"));
        write_item(&src, dir, b"snapshot")?;
        write_item(&tgt, dir, b"live")?;
        let _scope = FsQuirks::install(
            root.path(),
            without_trash(
                NFS_SUPER_MAGIC,
                Quirks {
                    twin_folders: Some("docs"),
                    ..Quirks::default()
                },
            ),
        );
        let (res, rep) = replace_reporting(&src, &tgt, false);
        assert!(
            res.is_ok() && rep == [ReplacedOriginal::Deleted],
            "dir={dir}: {res:?}, {rep:?}"
        );
        assert_eq!(read_item(&tgt, dir)?, b"snapshot");
        assert_eq!(read_item(&src, dir)?, b"snapshot");
    }
    Ok(())
}

fn plan_replace_is_some(src: &Path, tgt: &Path, mv: bool) -> Result<bool, glib::Error> {
    use super::super::super::replacement::plan_replace;

    let (src, tgt) = (src.to_path_buf(), tgt.to_path_buf());
    std::thread::spawn(move || plan_replace(&src, &tgt, mv, None).map(|plan| plan.is_some()))
        .join()
        .expect("plan_replace thread")
}

#[test]
fn case_alias_with_distinct_inodes_is_same_item_and_not_trashed_or_replaced() {
    crate::test_support::isolated_test(
        "adapters::local_operations::tests::replacement::moves::case_alias_with_distinct_inodes_is_same_item_and_not_trashed_or_replaced",
        || {
            for (trash, dir) in [
                (Trash::Supported, false),
                (Trash::Supported, true),
                (Trash::Unsupported, false),
                (Trash::Unsupported, true),
            ] {
                let root = tempfile::tempdir_in(glib::home_dir()).expect("tempdir");
                let listed = root.path().join("Photo.txt");
                let lower = root.path().join("photo.txt");
                let upper = root.path().join("PHOTO.txt");
                write_item(&listed, dir, b"photo").expect("write");
                let orig = inode(&listed).expect("inode");
                let scope = FsQuirks::install(root.path(), alias_inode_quirks(trash));

                for (src, tgt, mv) in [
                    (&listed, &lower, true),
                    (&listed, &lower, false),
                    (&lower, &listed, true),
                    (&lower, &listed, false),
                    (&upper, &lower, true),
                    (&lower, &upper, false),
                    (&listed, &listed, true),
                ] {
                    assert!(
                        !plan_replace_is_some(src, tgt, mv).expect("plan"),
                        "expected Ok(None) for {:?} -> {:?} (mv={mv}, dir={dir}, trash={trash:?})",
                        src.file_name(),
                        tgt.file_name()
                    );
                    let (res, rep) = replace_reporting(src, tgt, mv);
                    assert!(
                        res.is_ok() && rep.is_empty(),
                        "unexpected replace result for {:?} -> {:?} (mv={mv}, dir={dir}, trash={trash:?}): {res:?}, {rep:?}",
                        src.file_name(),
                        tgt.file_name()
                    );
                }
                assert_eq!(scope.count(Op::Trash), 0);
                assert!(!scope.used_name(".strata-originals-*"));
                assert_eq!(inode(&listed).expect("inode"), orig);
                expect_left(&listed, dir, b"photo", &["Photo.txt"]);
            }
        },
    );
}

#[test]
fn distinct_files_and_hardlinks_remain_replaceable_alongside_alias_inodes()
-> Result<(), Box<dyn Error>> {
    use super::super::super::replacement::plan_replace;

    let _serial = serial()?;
    let root = tempfile::tempdir()?;
    let photo = root.path().join("Photo.txt");
    let photo_lower = root.path().join("photo.txt");
    let photo_upper = root.path().join("PHOTO.txt");
    let link = root.path().join("link.txt");
    let link_alias = root.path().join("LINK.TXT");
    fs::write(&photo, b"photo")?;
    fs::hard_link(&photo, &link)?;
    let orig = inode(&photo)?;
    let _scope = FsQuirks::install(root.path(), alias_inode_quirks(Trash::Unsupported));
    assert!(plan_replace(&photo, &photo_lower, true, None)?.is_none());
    assert!(plan_replace(&photo_lower, &photo, true, None)?.is_none());
    assert!(plan_replace(&photo_upper, &photo_lower, true, None)?.is_none());
    assert!(plan_replace(&photo, &link, true, None)?.is_some());
    assert!(plan_replace(&photo, &link_alias, true, None)?.is_some());
    let (res, rep) = replace_reporting(&photo, &link, false);
    assert!(res.is_ok() && rep == [ReplacedOriginal::Deleted]);
    assert_eq!(inode(&photo)?, orig);
    assert_eq!(fs::symlink_metadata(&photo)?.nlink(), 1);
    assert_ne!(inode(&link)?, orig);

    let root = tempfile::tempdir()?;
    let (dir_a, dir_b) = (root.path().join("a"), root.path().join("b"));
    fs::create_dir(&dir_a)?;
    fs::create_dir(&dir_b)?;
    let (a_photo, b_photo, b_alias) = (
        dir_a.join("Photo.txt"),
        dir_b.join("Photo.txt"),
        dir_b.join("photo.txt"),
    );
    fs::write(&a_photo, b"shared")?;
    fs::hard_link(&a_photo, &b_photo)?;
    let _scope = FsQuirks::install(root.path(), alias_inode_quirks(Trash::Unsupported));
    assert!(plan_replace(&a_photo, &b_photo, true, None)?.is_some());
    assert!(plan_replace(&a_photo, &b_alias, true, None)?.is_some());

    // Case-sensitive twins with equal size and mtime stay distinct.
    for hardlinked in [false, true] {
        let root = tempfile::tempdir()?;
        let (upper, lower) = (root.path().join("Photo.txt"), root.path().join("photo.txt"));
        fs::write(&upper, b"same")?;
        if hardlinked {
            fs::hard_link(&upper, &lower)?;
        } else {
            fs::write(&lower, b"same")?;
            let modified = fs::metadata(&upper)?.modified()?;
            fs::File::options()
                .write(true)
                .open(&lower)?
                .set_modified(modified)?;
        }
        let orig_upper = inode(&upper)?;
        let scope = FsQuirks::install(
            root.path(),
            without_trash(NFS_SUPER_MAGIC, Quirks::default()),
        );
        assert!(plan_replace(&upper, &lower, true, None)?.is_some());
        assert_eq!(scope.count(Op::Names), 1);
        let (res, rep) = replace_reporting(&upper, &lower, true);
        assert!(res.is_ok() && rep == [ReplacedOriginal::Deleted]);
        assert_eq!(inode(&lower)?, orig_upper);
        assert_eq!(names(root.path())?, ["photo.txt"]);
    }
    Ok(())
}

#[test]
fn same_dir_plan_replace_skips_alias_probes_for_unrelated_names_and_handles_folder_aliases()
-> Result<(), Box<dyn Error>> {
    use super::super::super::replacement::plan_replace;

    let _serial = serial()?;
    // Unrelated files in the same directory must not pay for forced stats or directory scans.
    let root = tempfile::tempdir()?;
    let (src, tgt) = setup_pair(root.path(), false)?;
    let scope = FsQuirks::install(
        root.path(),
        without_trash(NFS_SUPER_MAGIC, Quirks::default()),
    );
    assert!(plan_replace(&src, &tgt, true, None)?.is_some());
    assert_eq!(
        scope
            .calls()
            .iter()
            .filter(|call| call.op == Op::Stat && call.forced)
            .count(),
        0
    );
    assert_eq!(scope.count(Op::Names), 0);

    let root = tempfile::tempdir()?;
    let folder = root.path().join("beta");
    let alias = root.path().join("beta.");
    write_item(&folder, true, b"inside")?;
    let _scope = FsQuirks::install(
        root.path(),
        without_trash(
            FUSE_SUPER_MAGIC,
            Quirks {
                stored_as: Some(|name| {
                    name.to_str()
                        .and_then(|s| s.strip_suffix('.'))
                        .map(OsString::from)
                }),
                ..Quirks::default()
            },
        ),
    );
    assert!(plan_replace(&folder, &alias, true, None)?.is_none());
    assert!(plan_replace(&alias, &folder, true, None)?.is_none());
    Ok(())
}
