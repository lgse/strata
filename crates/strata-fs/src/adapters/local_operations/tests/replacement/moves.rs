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
fn case_alias_with_distinct_inodes_is_same_item_and_not_trashed_or_replaced()
-> Result<(), Box<dyn Error>> {
    use super::super::super::replacement::plan_replace;

    let _serial = serial()?;
    for (trash, dir) in [
        (Trash::Supported, false),
        (Trash::Supported, true),
        (Trash::Unsupported, false),
        (Trash::Unsupported, true),
    ] {
        let root = tempfile::tempdir_in(glib::home_dir())?;
        let (listed, alias) = (root.path().join("Photo.txt"), root.path().join("photo.txt"));
        write_item(&listed, dir, b"photo")?;
        let orig = inode(&listed)?;
        let scope = FsQuirks::install(root.path(), alias_inode_quirks(trash));

        for (src, tgt, mv) in [
            (&listed, &alias, true),
            (&listed, &alias, false),
            (&alias, &listed, true),
            (&alias, &listed, false),
            (&listed, &listed, true),
            (&listed, &listed, false),
        ] {
            assert!(
                plan_replace(src, tgt, mv)?.is_none(),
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
        assert_eq!(inode(&listed)?, orig);
        expect_left(&listed, dir, b"photo", &["Photo.txt"]);
    }
    Ok(())
}

#[test]
fn distinct_files_and_hardlinks_remain_replaceable_alongside_alias_inodes()
-> Result<(), Box<dyn Error>> {
    use super::super::super::replacement::plan_replace;

    let _serial = serial()?;
    // Same-directory hardlink on a case-insensitive mount with alias_inodes:
    // case-alias of Photo.txt is same_item, while link.txt (and its case-alias) is replaced.
    let root = tempfile::tempdir()?;
    let photo = root.path().join("Photo.txt");
    let photo_alias = root.path().join("photo.txt");
    let link = root.path().join("link.txt");
    let link_alias = root.path().join("LINK.TXT");
    fs::write(&photo, b"photo")?;
    fs::hard_link(&photo, &link)?;
    let orig = inode(&photo)?;
    let _scope = FsQuirks::install(root.path(), alias_inode_quirks(Trash::Unsupported));
    assert!(plan_replace(&photo, &photo_alias, true)?.is_none());
    assert!(plan_replace(&photo_alias, &photo, true)?.is_none());
    assert!(plan_replace(&photo, &link, true)?.is_some());
    assert!(plan_replace(&photo, &link_alias, true)?.is_some());
    let (res, rep) = replace_reporting(&photo, &link, false);
    assert!(res.is_ok() && rep == [ReplacedOriginal::Deleted]);
    assert_eq!(inode(&photo)?, orig);
    assert_eq!(fs::symlink_metadata(&photo)?.nlink(), 1);
    assert_ne!(inode(&link)?, orig);

    // Cross-directory hardlink is a separate entry even under case_insensitive + alias_inodes.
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
    assert!(plan_replace(&a_photo, &b_photo, true)?.is_some());
    assert!(plan_replace(&a_photo, &b_alias, true)?.is_some());

    // Case-sensitive twin names (both distinct same-size/same-mtime files and hardlinks)
    // remain distinct items and are replaced.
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
        let _scope = FsQuirks::install(
            root.path(),
            without_trash(NFS_SUPER_MAGIC, Quirks::default()),
        );
        assert!(plan_replace(&upper, &lower, true)?.is_some());
        let (res, rep) = replace_reporting(&upper, &lower, true);
        assert!(res.is_ok() && rep == [ReplacedOriginal::Deleted]);
        assert_eq!(inode(&lower)?, orig_upper);
        assert_eq!(names(root.path())?, ["photo.txt"]);
    }
    Ok(())
}
