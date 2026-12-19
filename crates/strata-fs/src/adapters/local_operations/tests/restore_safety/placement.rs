// SPDX-License-Identifier: MIT

use super::*;
use crate::adapters::local_operations::native_fs;

#[test]
fn restore_placement_moves_collisions_pinning_and_symlink_escape() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let fx = RestoreFixture::new(true)?;
    let _s = FsQuirks::install(fx.root.path(), Quirks::without_rename_flags());
    let ino = fs::metadata(&fx.source)?.ino();
    fx.restore()?;
    assert!(!fx.source.exists() && fs::metadata(&fx.destination)?.ino() == ino);

    for (preset, op, pat) in [
        (Quirks::default as Preset, Op::Rename, "destination"),
        (Quirks::without_placement, Op::OpenDir, "."),
    ] {
        let fx = RestoreFixture::new(false)?;
        let _s = FsQuirks::install(
            fx.root.path(),
            with_before(preset(), op, pat, writes(&fx.destination, b"concurrent")),
        );
        assert!(
            fx.restore()
                .expect_err("exists")
                .to_string()
                .contains("already exists")
        );
        assert!(
            fs::read(&fx.destination)? == b"concurrent" && fs::read(&fx.source)? == b"original"
        );
    }

    let (allowed, outside) = (tempfile::tempdir()?, tempfile::tempdir()?);
    let (src_p, dst_p) = (allowed.path().join("trash"), allowed.path().join("docs"));
    fs::create_dir(&src_p)?;
    fs::create_dir(&dst_p)?;
    let src = src_p.join("report");
    fs::create_dir(&src)?;
    fs::write(src.join("contents"), b"original")?;
    fs::create_dir(outside.path().join("report"))?;
    fs::write(outside.path().join("report/contents"), b"unrelated")?;
    let (old_s, old_d) = (
        allowed.path().join("old-trash"),
        allowed.path().join("old-docs"),
    );
    let (sp, dp, os, od, esc) = (
        src_p.clone(),
        dst_p.clone(),
        old_s.clone(),
        old_d.clone(),
        outside.path().to_path_buf(),
    );
    let hook: Racer = Box::new(move || {
        fs::rename(&sp, &os).expect("ok");
        fs::rename(&dp, &od).expect("ok");
        symlink(&esc, &sp).expect("ok");
        symlink(&esc, &dp).expect("ok");
    });
    let _s = FsQuirks::install(
        allowed.path(),
        with_before(Quirks::without_rename_flags(), Op::Rename, "report", hook),
    );
    restore_path(&src, &dst_p.join("report"), allowed.path())?;
    assert!(
        fs::read(old_d.join("report/contents"))? == b"original"
            && fs::read(outside.path().join("report/contents"))? == b"unrelated"
    );

    let fx = RestoreFixture::new(false)?;
    let orig = fx.root.path().join("original");
    let _s = FsQuirks::install(
        fx.root.path(),
        with_before(
            Quirks::without_rename_flags(),
            Op::Rename,
            "source",
            replaces_source(&fx.source, &orig),
        ),
    );
    assert!(fx.restore().is_err() && !fx.destination.exists() && fs::read(&orig)? == b"original");

    let (allowed, outside) = (tempfile::tempdir()?, tempfile::tempdir()?);
    let src = allowed.path().join("source");
    fs::write(&src, b"original")?;
    symlink(outside.path(), allowed.path().join("parent"))?;
    assert!(restore_path(&src, &allowed.path().join("parent/report"), allowed.path()).is_err());
    assert!(fs::read(&src)? == b"original" && !outside.path().join("report").exists());
    Ok(())
}

#[test]
fn restore_rejects_intra_volume_relative_parent_symlinks() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let allowed = tempfile::tempdir()?;
    let sensitive = allowed.path().join("sensitive");
    fs::create_dir_all(sensitive.join("sub"))?;
    let real_parent = allowed.path().join("docs/sub");
    fs::create_dir_all(&real_parent)?;
    symlink("sensitive", allowed.path().join("parent"))?;

    let src = allowed.path().join("source");
    fs::write(&src, b"original")?;

    for (dest, target_check) in [
        (
            allowed.path().join("parent/report"),
            sensitive.join("report"),
        ),
        (
            allowed.path().join("parent/sub/report"),
            sensitive.join("sub/report"),
        ),
    ] {
        let parent = dest.parent().expect("parent").to_path_buf();
        let root = allowed.path().to_path_buf();
        let opened = thread::spawn(move || native_fs::open_local_parent_beneath(&parent, &root))
            .join()
            .expect("join");
        assert!(
            opened.is_err(),
            "expected symlinked parent rejection for {dest:?}"
        );

        assert!(
            restore_path(&src, &dest, allowed.path()).is_err(),
            "expected move_restore_path rejection for {dest:?}"
        );
        assert!(
            fs::read(&src)? == b"original" && !target_check.exists(),
            "expected source intact and {target_check:?} unwritten"
        );
    }

    let legit_parent = real_parent.clone();
    let root = allowed.path().to_path_buf();
    let opened = thread::spawn(move || native_fs::open_local_parent_beneath(&legit_parent, &root))
        .join()
        .expect("join");
    assert!(
        opened.is_ok(),
        "expected real parent beneath allowed_root to open"
    );

    let legit_dest = real_parent.join("report");
    restore_path(&src, &legit_dest, allowed.path())?;
    assert!(!src.exists() && fs::read(&legit_dest)? == b"original");
    Ok(())
}
