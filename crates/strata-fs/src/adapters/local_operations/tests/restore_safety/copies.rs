// SPDX-License-Identifier: MIT

use super::*;

fn cancels(c: &gio::Cancellable) -> Racer {
    let c = c.clone();
    Box::new(move || c.cancel())
}

#[test]
fn restore_copies_special_files_metadata_substitution_and_partial_cleanup()
-> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    // Copies dir, symlink, FIFO, permissions, mtime/atime, and user xattrs (ignoring refused security xattrs) without staging.
    let fx = RestoreFixture::new(true)?;
    symlink("missing", fx.source.join("link"))?;
    rustix::fs::mknodat(
        rustix::fs::CWD,
        fx.source.join("fifo"),
        rustix::fs::FileType::Fifo,
        rustix::fs::Mode::from_raw_mode(0o600),
        0,
    )?;
    fs::set_permissions(fx.source.join("fifo"), fs::Permissions::from_mode(0o640))?;
    let (mtime, atime) = (
        SystemTime::UNIX_EPOCH + Duration::from_secs(1_600_000_000),
        SystemTime::UNIX_EPOCH + Duration::from_secs(1_500_000_000),
    );
    let opened = fs::File::open(&fx.source)?;
    rustix::fs::fsetxattr(
        &opened,
        "user.strata-test",
        b"meta",
        rustix::fs::XattrFlags::empty(),
    )?;
    opened.set_times(fs::FileTimes::new().set_accessed(atime).set_modified(mtime))?;
    fs::set_permissions(&fx.source, fs::Permissions::from_mode(0o750))?;
    let s = FsQuirks::install(
        fx.root.path(),
        Quirks {
            extra_xattrs: vec![("security.strata-test", b"label")],
            xattrs_refused: vec![("security.", Errno::PERM)],
            ..Quirks::without_placement()
        },
    );
    assert_eq!(fx.restore()?, TransferReport::default());
    let got = fs::symlink_metadata(&fx.destination)?;
    let mut xbuf = [0u8; 16];
    let xlen = rustix::fs::getxattr(&fx.destination, "user.strata-test", &mut xbuf)?;
    assert!(
        !s.used_name(".strata-copy-*")
            && !fx.source.exists()
            && fs::read(fx.destination.join("contents"))? == b"original"
    );
    assert_eq!(
        (
            got.mode() & 0o777,
            got.modified()?,
            got.accessed()?,
            &xbuf[..xlen]
        ),
        (0o750, mtime, atime, &b"meta"[..])
    );
    let fm = fs::symlink_metadata(fx.destination.join("fifo"))?;
    assert!(
        fs::read_link(fx.destination.join("link"))? == Path::new("missing")
            && fm.file_type().is_fifo()
            && fm.mode() & 0o777 == 0o640
    );

    // Refuses a trash item replaced after check.
    let fx = RestoreFixture::new(false)?;
    let orig = fx.root.path().join("original");
    let _s = FsQuirks::install(
        fx.root.path(),
        with_before(
            Quirks::without_placement().on_ext4(),
            Op::OpenSource,
            "source",
            replaces_source(&fx.source, &orig),
        ),
    );
    assert!(
        fx.restore().is_err()
            && !fx.destination.exists()
            && fs::read(&fx.source)? == b"replacement"
            && fs::read(&orig)? == b"original"
    );

    // Failed folder copy removes only what it made, preserving foreign or replaced entries (and evictions on exFAT).
    let exfat_tick = || Quirks {
        coarse_clock: Some(SystemTime::now() - Duration::from_secs(1)),
        links: Support::Rejected(Errno::MLINK),
        rename_flags: Support::Rejected(Errno::INVAL),
        rename_over_empty_dir: OverEmptyDirectory::NotEmpty,
        ..Quirks::exfat()
    };
    for (preset, evicted) in [
        (Quirks::without_placement as Preset, false),
        (exfat_tick, true),
    ] {
        let fx = RestoreFixture::new(true)?;
        fs::create_dir(fx.source.join("sub"))?;
        fs::write(fx.source.join("sub/nested"), b"nested")?;
        let (copy, aside) = (fx.destination.clone(), fx.root.path().join("old-copy"));
        let racer: Racer = Box::new(move || {
            fs::write(copy.join("foreign"), b"unrelated").expect("ok");
            if evicted {
                assert!(fs_quirks::evict(&copy.join("contents")));
            } else {
                fs::rename(copy.join("contents"), &aside).expect("ok");
                fs::write(copy.join("contents"), b"replacement").expect("ok");
            }
        });
        let _s = FsQuirks::install(
            fx.root.path(),
            with_fail(
                with_before(preset(), Op::SetTimes, "destination", racer),
                Op::SetTimes,
                "destination",
                Errno::IO,
            ),
        );
        assert!(fx.restore().is_err() && fs::read(fx.destination.join("foreign"))? == b"unrelated");
        assert_eq!(
            fs::read(fx.destination.join("contents")).ok(),
            (!evicted).then(|| b"replacement".to_vec())
        );
        assert!(!fx.destination.join("sub").exists() && fx.source.join("sub/nested").exists());
    }
    Ok(())
}

#[test]
fn restore_copy_cancellation_and_flush_barrier() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let sshfs = || Quirks {
        mount_type: Some(("fuse.sshfs", "rw")),
        ..Quirks::without_placement()
    };
    for (preset, fail, renumber, removed) in [
        (
            Quirks::without_placement as Preset,
            Some((Op::OpenDir, 2)),
            false,
            false,
        ),
        (sshfs, None, true, true),
    ] {
        let fx = RestoreFixture::new(true)?;
        let data = vec![0x5a; 64 * 1024];
        fs::write(fx.source.join("contents"), &data)?;
        let cancel = gio::Cancellable::new();
        let path = fx.destination.clone();
        let _s = FsQuirks::install(
            fx.root.path(),
            Quirks {
                before: vec![
                    (Op::CopyRange, "*", 0, cancels(&cancel)),
                    (Op::Write, "*", 0, cancels(&cancel)),
                ],
                after: renumber
                    .then(|| {
                        (
                            Op::OpenDir,
                            "destination",
                            2,
                            Box::new(move || fs_quirks::renumbered(&path)) as Racer,
                        )
                    })
                    .into_iter()
                    .collect(),
                fail: fail
                    .map(|(op, sk)| (op, "destination", sk, Errno::IO))
                    .into_iter()
                    .collect(),
                reflink: Support::Rejected(Errno::OPNOTSUPP),
                ..preset()
            },
        );
        let err = fx.restore_cancel(cancel).expect_err("cut off");
        assert_eq!(
            (
                err.matches(gio::IOErrorEnum::Cancelled),
                fs::symlink_metadata(&fx.destination).is_err()
            ),
            (removed, removed)
        );
        assert_eq!(fs::read(fx.source.join("contents"))?, data);
    }

    // Cancelled after copy finishes still completes cleanly.
    let fx = RestoreFixture::new(true)?;
    let cancel = gio::Cancellable::new();
    let _s = FsQuirks::install(
        fx.root.path(),
        with_before(
            Quirks {
                mount_type: Some(("ext4", "rw")),
                ..Quirks::without_placement()
            },
            Op::SyncFs,
            "*",
            cancels(&cancel),
        ),
    );
    fx.restore_cancel(cancel)?;
    assert!(
        fs::read(fx.destination.join("contents"))? == b"original"
            && fs::symlink_metadata(&fx.source).is_err()
    );

    // Trash copy is deleted only after destination is flushed (ext4 failed flush keeps source; fuseblk SyncData + SyncDir).
    for (fs_type, flush, each_file, failing) in [
        ("ext4", Op::SyncFs, false, true),
        ("fuseblk", Op::SyncDir, true, false),
    ] {
        let fx = RestoreFixture::new(true)?;
        let mut q = Quirks {
            mount_type: Some((fs_type, "rw")),
            ..Quirks::without_placement()
        };
        if failing {
            q = with_fail(q, flush, "*", Errno::IO);
        }
        let s = FsQuirks::install(fx.root.path(), q);
        let res = fx.restore();
        let calls = s.calls();
        let first = |op: Op| {
            calls
                .iter()
                .position(|c| c.op == op && c.names.iter().any(|n| n == "contents"))
        };
        let flushed = calls.iter().position(|c| c.op == flush);
        assert!(
            flushed.is_some()
                && first(Op::SyncData).is_some() == each_file
                && first(Op::SyncData) < first(Op::Close)
        );
        if failing {
            assert!(
                res.expect_err("flush")
                    .to_string()
                    .contains("could not finish writing")
                    && first(Op::Unlink).is_none()
            );
        } else {
            res?;
            assert!(first(Op::Unlink) > flushed && !fx.source.exists());
        }
    }
    Ok(())
}
