// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn placeholder_races_errors_remote_daemons_and_cross_device() -> Result<(), Box<dyn Error>> {
    for swap in [false, true] {
        let r = tempfile::tempdir()?;
        let tgt = r.path().join("target");
        make(&r.path().join("source"), true);
        let raced = tgt.clone();
        let hook: Racer = Box::new(move || {
            if swap {
                fs::remove_dir(&raced).expect("ok");
                fs::write(&raced, b"theirs").expect("ok");
            } else {
                fs::write(raced.join("theirs"), b"theirs").expect("ok");
            }
        });
        let _s = FsQuirks::install(
            r.path(),
            q_before(without_flags(Errno::NOSYS), Op::Rename, "target", 1, hook),
        );
        assert_eq!(
            place_in(r.path(), "source", "target", None),
            Err(PlaceError::Exists)
        );
        assert_eq!(
            fs::read(if swap { tgt } else { tgt.join("theirs") })?,
            b"theirs"
        );
    }

    for (over, learned) in [
        (OverEmptyDirectory::NotEmpty, Some(false)),
        (OverEmptyDirectory::Eperm, None),
    ] {
        let (_, s, _, res) = run_place(
            Quirks {
                rename_over_empty_dir: over,
                ..without_flags(Errno::NOSYS)
            },
            true,
            "target",
            false,
        );
        assert_eq!(
            (res, mount_capabilities(s.key()).rename_over_empty_directory),
            (Err(PlaceError::Unsupported), learned)
        );
    }

    for (lost, expected, left) in [
        (false, PlaceError::Io(Errno::IO), &["source"][..]),
        (true, PlaceError::Exists, &["source", "target"]),
    ] {
        let q = if lost {
            q_lost(without_flags(Errno::NOSYS), Op::Mkdir, "target", Errno::IO)
        } else {
            q_fail(
                without_flags(Errno::NOSYS),
                Op::Mkdir,
                "target",
                0,
                Errno::IO,
            )
        };
        let (r, _, _, res) = run_place(q, true, "target", false);
        assert!(res == Err(expected) && names(r.path())? == left);
    }

    for (preset, arrives, expected) in [
        (Quirks::rclone as Preset, false, Ok(Placed::AfterCheck)),
        (Quirks::rclone, true, Err(PlaceError::Exists)),
        (Quirks::sshfs, false, Ok(Placed::ReservedDirectory)),
    ] {
        let r = tempfile::tempdir()?;
        let mut q = preset();
        if arrives {
            let arr = r.path().join("target");
            q = q_after(
                q,
                Op::Rename,
                "target",
                0,
                Box::new(move || fs::create_dir(&arr).expect("ok")),
            );
        }
        let _s = FsQuirks::install(r.path(), q);
        make(&r.path().join("source"), true);
        let orig = identity(&r.path().join("source"));
        assert_eq!(place_in(r.path(), "source", "target", Some(orig)), expected);
        if arrives {
            assert_eq!(names(r.path())?, ["source", "target"]);
        } else {
            assert_only(r.path(), "target", orig);
        }
    }

    let r = tempfile::tempdir()?;
    let (l, rg) = (r.path().join("l"), r.path().join("r"));
    fs::create_dir(&l)?;
    fs::create_dir(&rg)?;
    fs::write(l.join("source"), b"data")?;
    let _v = separate_volumes(&l, &rg);
    let (from, to) = (
        open_local_parent_directory(&l)?,
        open_local_parent_directory(&rg)?,
    );
    assert_eq!(
        place(
            fs(),
            Entry::new(&from, OsStr::new("source")),
            Entry::new(&to, OsStr::new("target")),
            None
        ),
        Err(PlaceError::CrossDevice)
    );
    assert!(names(&rg)?.is_empty());
    Ok(())
}

#[test]
fn lost_rename_replies_and_substituted_items() -> Result<(), Box<dyn Error>> {
    for (q, placed) in [
        (Quirks::default(), Placed::Renamed),
        (without_flags(Errno::NOSYS), Placed::ReservedDirectory),
    ] {
        let (r, _, orig, res) = run_place(
            q_lost(q, Op::Rename, "target", Errno::NOENT),
            true,
            "target",
            true,
        );
        assert_eq!(res, Ok(placed));
        assert_only(r.path(), "target", orig);
    }

    let unknown = || Quirks {
        mount_type: Some(("jfs", "rw")),
        ..links_refused()
    };
    for (preset, performed, want, left) in [
        (
            (|| links_refused().on_ext4()) as Preset,
            true,
            Ok(Placed::OverReservedFile),
            &["target"][..],
        ),
        (
            || links_refused().on_ext4(),
            false,
            Err(PlaceError::Io(Errno::IO)),
            &["source"],
        ),
        (
            Quirks::sshfs,
            true,
            Err(PlaceError::Unconfirmed),
            &["target"],
        ),
        (
            unknown,
            false,
            Err(PlaceError::Unconfirmed),
            &["source", "target"],
        ),
    ] {
        let q = if performed {
            q_lost(preset(), Op::Rename, "target", Errno::IO)
        } else {
            q_fail(preset(), Op::Rename, "target", 1, Errno::IO)
        };
        let (r, _, orig, res) = run_place(q, false, "target", true);
        assert!(res == want && names(r.path())? == left);
        if performed {
            assert_eq!(identity(&r.path().join("target")), orig);
        }
    }

    for (preset, folder, skip, phase) in [
        (Quirks::default as Preset, false, 0usize, 0u8),
        (Quirks::default, false, 0, 1),
        (|| without_flags(Errno::NOSYS), true, 1, 1),
        (Quirks::vboxsf, false, 1, 2),
    ] {
        let r = tempfile::tempdir()?;
        let src = r.path().join("source");
        make(&src, folder);
        let orig = identity(&src);
        let src_mtime = (!folder).then(|| {
            fs::metadata(&src)
                .expect("src metadata")
                .modified()
                .expect("src mtime")
        });
        let raced = if phase == 2 {
            r.path().join("target")
        } else {
            src.clone()
        };
        let moved = r.path().join("moved");
        let mut racer: Racer = Box::new(move || {
            fs::rename(&raced, &moved).expect("ok");
            make(&raced, folder);
            // Match source mtime so coarse-jiffy kernels (same-tick writes) are
            // covered deterministically on every host.
            if let Some(mtime) = src_mtime {
                fs::File::options()
                    .write(true)
                    .open(&raced)
                    .expect("open replacement")
                    .set_modified(mtime)
                    .expect("match mtime");
            }
        });
        let q = match phase {
            0 => {
                racer();
                preset()
            }
            1 => q_before(preset(), Op::Rename, "target", skip, racer),
            _ => q_after(preset(), Op::Rename, "target", skip, racer),
        };
        let s = FsQuirks::install(r.path(), q);
        let res = place_in(r.path(), "source", "target", Some(orig));
        assert_eq!(identity(&r.path().join("moved")), orig);
        if phase == 0 {
            assert_eq!((res, s.count(Op::Rename)), (Err(PlaceError::Changed), 0));
        } else {
            assert!(res == Err(PlaceError::Unconfirmed) && names(r.path())? == ["moved", "target"]);
        }
    }
    Ok(())
}
