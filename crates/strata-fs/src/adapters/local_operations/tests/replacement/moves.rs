// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn same_fs_replacing_move_ntfs_aliases_substitution_and_rollback() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    // Same-FS replacing move places source directly without staging (default file & vboxsf dir).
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

    // ntfs-3g cut-length names rename in place or restore original on placement failure.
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

    // Case alias is a no-op; separate hard link is replaced.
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

    // Substituted source refused; placement failure restores aside original.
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
