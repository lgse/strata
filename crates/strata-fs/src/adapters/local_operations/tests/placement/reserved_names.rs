// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn reserved_name_placement_races_cleanup_and_ntfs_3g_limit() -> Result<(), Box<dyn Error>> {
    // vboxsf file & dir rungs + unsupported/ISDIR errors.
    for (folder, placed) in [
        (false, Placed::OverReservedFile),
        (true, Placed::AfterCheck),
    ] {
        let (r, s, orig, res) = run_place(Quirks::vboxsf(), folder, "target", true);
        assert_eq!(res, Ok(placed));
        assert_only(r.path(), "target", orig);
        let c = mount_capabilities(s.key());
        assert_eq!((c.no_replace, c.hard_links), (Some(false), Some(false)));
    }
    let (r, s, _, res) = run_place(Quirks::without_placement(), false, "target", false);
    assert_eq!(
        (res, names(r.path())?, s.count(Op::Create)),
        (Err(PlaceError::Unsupported), vec!["source".into()], 1)
    );
    assert_eq!(
        run_place(
            q_fail(Quirks::vboxsf(), Op::Create, "target", 0, Errno::ISDIR),
            false,
            "target",
            false
        )
        .3,
        Err(PlaceError::Exists)
    );

    // Plain creator racing with reserved-name rung is never clobbered.
    for (folder, op, skip, may_win) in [
        (false, Op::Create, 0usize, false),
        (false, Op::Rename, 1, true),
        (true, Op::Rename, 2, false),
    ] {
        let r = tempfile::tempdir()?;
        let tgt = r.path().join("target");
        let raced = tgt.clone();
        let blocked = Arc::new(std::sync::Mutex::new(false));
        let out = blocked.clone();
        let hook: Racer = Box::new(move || {
            let res = if folder {
                fs::create_dir(&raced).and_then(|()| fs::write(raced.join("theirs"), b"theirs"))
            } else {
                fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&raced)
                    .and_then(|mut f| io::Write::write_all(&mut f, b"theirs"))
            };
            *out.lock().expect("ok") = res.is_err();
        });
        let _s = FsQuirks::install(
            r.path(),
            q_before(Quirks::vboxsf(), op, "target", skip, hook),
        );
        make(&r.path().join("source"), folder);
        let orig = identity(&r.path().join("source"));
        let res = place_in(r.path(), "source", "target", None);
        if *blocked.lock().expect("ok") {
            assert!(may_win && res.is_ok() && identity(&tgt) == orig);
        } else {
            assert!(
                res == Err(PlaceError::Exists)
                    && fs::read(if folder { tgt.join("theirs") } else { tgt })? == b"theirs"
            );
        }
    }

    // Swapped reservation keeps intruder; failed rename removes only untouched placeholder.
    let r = tempfile::tempdir()?;
    let _s = FsQuirks::install(
        r.path(),
        q_before(
            Quirks::vboxsf(),
            Op::Stat,
            "target",
            0,
            swap_in_theirs(r.path(), "target"),
        ),
    );
    fs::write(r.path().join("source"), b"data")?;
    assert!(
        place_in(r.path(), "source", "target", None) == Err(PlaceError::Exists)
            && fs::read(r.path().join("target"))? == b"theirs"
    );

    for (err, written, want) in [
        (Errno::ACCESS, false, PlaceError::Io(Errno::ACCESS)),
        (Errno::ACCESS, true, PlaceError::Io(Errno::ACCESS)),
        (Errno::PERM, false, PlaceError::Unsupported),
    ] {
        let r = tempfile::tempdir()?;
        let tgt = r.path().join("target");
        let mut q = q_fail(Quirks::vboxsf(), Op::Rename, "target", 1, err);
        if written {
            let t = tgt.clone();
            q = q_before(
                q,
                Op::Rename,
                "target",
                1,
                Box::new(move || fs::write(&t, b"theirs").expect("ok")),
            );
        }
        let _s = FsQuirks::install(r.path(), q);
        fs::write(r.path().join("source"), b"data")?;
        assert_eq!(place_in(r.path(), "source", "target", None), Err(want));
        if written {
            assert_eq!(fs::read(&tgt)?, b"theirs");
        } else {
            assert_eq!(names(r.path())?, ["source"]);
        }
    }

    // ntfs-3g 237-byte rename-over limit vs exfat and no-link refusal.
    use {
        PlaceError::{Exists, Unsupported},
        Placed::{AfterCheck, ReservedDirectory},
    };
    fn ntfs() -> Quirks {
        Quirks {
            rename_flags: Support::Rejected(Errno::INVAL),
            ..Quirks::ntfs_3g()
        }
    }
    let exfat = || Quirks {
        device_format: Some("exfat"),
        cut_rename_over_names: false,
        ..ntfs()
    };
    let no_link = || q_fail(ntfs(), Op::Link, "x*", 0, Errno::PERM);
    let (fits, cut) = ("x".repeat(236), "x".repeat(237));
    for (preset, folder, name, arrives, expected) in [
        (
            ntfs as Preset,
            true,
            fits.as_str(),
            false,
            Ok(ReservedDirectory),
        ),
        (ntfs, true, &cut, false, Ok(AfterCheck)),
        (ntfs, true, &cut, true, Err(Exists)),
        (exfat, true, &cut, false, Ok(ReservedDirectory)),
        (no_link, false, &cut, false, Err(Unsupported)),
    ] {
        let r = tempfile::tempdir()?;
        let mut q = preset();
        if arrives {
            let arr = r.path().join(name);
            q = q_after(
                q,
                Op::Rename,
                "x*",
                0,
                Box::new(move || fs::create_dir(&arr).expect("ok")),
            );
        }
        let _s = FsQuirks::install(r.path(), q);
        make(&r.path().join("source"), folder);
        assert_eq!(place_in(r.path(), "source", name, None), expected);
    }
    Ok(())
}
