// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn restore_placement_moves_collisions_pinning_and_symlink_escape() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    // Fallback rung moves directory preserving inode.
    let fx = RestoreFixture::new(true)?;
    let _s = FsQuirks::install(fx.root.path(), Quirks::without_rename_flags());
    let ino = fs::metadata(&fx.source)?.ino();
    fx.restore()?;
    assert!(!fx.source.exists() && fs::metadata(&fx.destination)?.ino() == ino);

    // Concurrent destination arrival fails without clobbering (rename & copy fallback).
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

    // Keeps both parents pinned if renamed and symlinked outside allowed root mid-restore.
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

    // Preserves a replaced source and refuses a parent symlink escape outside allowed root.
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
