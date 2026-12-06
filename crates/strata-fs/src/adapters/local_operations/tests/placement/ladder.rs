// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn placement_ladder_rungs_and_existing_destination_protection() -> Result<(), Box<dyn Error>> {
    let (_, s, _, res) = run_place(Quirks::default(), false, "target", false);
    assert_eq!((res, s.calls().len()), (Ok(Placed::Renamed), 1));

    for (err, is_link) in [(Errno::INVAL, false), (Errno::NOSYS, true)] {
        let r = tempfile::tempdir()?;
        let s = FsQuirks::install(r.path(), without_flags(err));
        let src = r.path().join("source");
        if is_link {
            std::os::unix::fs::symlink("elsewhere", &src)?;
        } else {
            fs::write(&src, b"data")?;
        }
        let orig = identity(&src);
        assert_eq!(
            place_in(r.path(), "source", "target", None),
            Ok(Placed::Linked)
        );
        assert_only(r.path(), "target", orig);
        assert!(
            mount_capabilities(s.key()).no_replace == Some(false)
                && (s.count(Op::Create) > 0) == (err == Errno::INVAL)
        );
    }
    let (r, _, orig, res) = run_place(without_flags(Errno::NOSYS), true, "target", false);
    assert!(
        res == Ok(Placed::ReservedDirectory)
            && fs::read(r.path().join("target/inside.txt"))? == b"inside"
    );
    assert_only(r.path(), "target", orig);

    let eperm = || Quirks {
        collisions_as_eperm: true,
        ..without_flags(Errno::NOSYS)
    };
    let mk_dest = |p: &Path, k: u8| match k {
        0 => fs::write(p, b"theirs").expect("ok"),
        1 => {
            fs::create_dir(p).expect("ok");
            fs::write(p.join("c"), b"x").expect("ok");
        }
        _ => std::os::unix::fs::symlink("missing", p).expect("ok"),
    };
    let rows: [(Preset, bool, bool, u8); 6] = [
        (Quirks::default, false, false, 0),
        (Quirks::default, true, false, 1),
        (|| without_flags(Errno::NOSYS), false, true, 2),
        (|| without_flags(Errno::NOSYS), true, true, 1),
        (eperm, false, true, 0),
        (eperm, true, true, 1),
    ];
    for (preset, folder, raced, kind) in rows {
        let r = tempfile::tempdir()?;
        let (src, tgt) = (r.path().join("source"), r.path().join("target"));
        make(&src, folder);
        let mut q = preset();
        if !raced {
            mk_dest(&tgt, kind);
        } else {
            let t = tgt.clone();
            q = q_before(
                q,
                if folder { Op::Mkdir } else { Op::Link },
                "target",
                0,
                Box::new(move || mk_dest(&t, kind)),
            );
        }
        let _s = FsQuirks::install(r.path(), q);
        let orig = identity(&src);
        assert_eq!(
            place_in(r.path(), "source", "target", None),
            Err(PlaceError::Exists)
        );
        assert_eq!(
            (identity(&src), names(r.path())?),
            (orig, vec!["source".into(), "target".into()])
        );
    }
    Ok(())
}

#[test]
fn placement_errors_capability_learning_and_link_races() -> Result<(), Box<dyn Error>> {
    let q = Quirks {
        invalid_name: Some(has_colon),
        links: Support::Rejected(Errno::PERM),
        ..Quirks::default()
    };
    let (r, s, _, res) = run_place(q, false, "a:b", false);
    assert_eq!(res, Err(PlaceError::InvalidName));
    assert_eq!(
        mount_capabilities(s.key()),
        MountCapabilities {
            no_replace: Some(true),
            hard_links: Some(false),
            ..Default::default()
        }
    );
    s.clear_calls();
    assert!(
        place_in(r.path(), "source", "valid", None) == Ok(Placed::Renamed) && s.calls().len() == 1
    );

    let r = tempfile::tempdir()?;
    let src = r.path().join("source");
    fs::create_dir_all(src.join("child"))?;
    let s = FsQuirks::install(r.path(), without_flags(Errno::NOSYS));
    let (p, c) = (
        open_local_parent_directory(r.path())?,
        open_local_parent_directory(&src.join("child"))?,
    );
    let res = place(
        fs(),
        Entry::new(&p, OsStr::new("source")),
        Entry::new(&c, OsStr::new("moved")),
        None,
    );
    assert_eq!(
        (res, mount_capabilities(s.key()).hard_links),
        (Err(PlaceError::IntoItself), None)
    );

    for (q, want, learned) in [
        (
            Quirks {
                links: Support::Rejected(Errno::ACCESS),
                ..Quirks::sshfs()
            },
            Ok(Placed::OverReservedFile),
            Some(false),
        ),
        (
            q_fail(
                Quirks {
                    links: Support::Rejected(Errno::ACCESS),
                    ..without_flags(Errno::NOSYS)
                },
                Op::Create,
                ".strata-probe-*",
                0,
                Errno::ACCESS,
            ),
            Err(PlaceError::Io(Errno::ACCESS)),
            None,
        ),
        (links_refused(), Ok(Placed::OverReservedFile), Some(true)),
    ] {
        let (r, s, orig, res) = run_place(q, false, "target", false);
        assert_eq!(
            (res, mount_capabilities(s.key()).hard_links),
            (want, learned)
        );
        if want.is_ok() {
            assert_only(r.path(), "target", orig);
        }
    }

    for (q, want, left) in [
        (
            q_lost(
                without_flags(Errno::NOSYS),
                Op::Link,
                "target",
                Errno::EXIST,
            ),
            Ok(Placed::Linked),
            "target",
        ),
        (
            q_fail(
                without_flags(Errno::NOSYS),
                Op::Unlink,
                "source",
                0,
                Errno::ACCESS,
            ),
            Err(PlaceError::Io(Errno::ACCESS)),
            "source",
        ),
    ] {
        let (r, _, orig, res) = run_place(q, false, "target", false);
        assert_eq!(res, want);
        assert_only(r.path(), left, orig);
        if want.is_err() {
            assert_eq!(fs::metadata(r.path().join("source"))?.nlink(), 1);
        }
    }
    let r = tempfile::tempdir()?;
    fs::write(r.path().join("source"), b"data")?;
    let _s = FsQuirks::install(
        r.path(),
        q_fail(ci(Quirks::default()), Op::Rename, "*", 0, Errno::NOSYS),
    );
    assert!(
        place_in(r.path(), "source", "SOURCE", None) == Err(PlaceError::Exists)
            && fs::read(r.path().join("source"))? == b"data"
    );

    let r = tempfile::tempdir()?;
    let src = r.path().join("source");
    fs::write(&src, b"original")?;
    let orig = identity(&src);
    let _s = FsQuirks::install(
        r.path(),
        q_before(
            without_flags(Errno::NOSYS),
            Op::Stat,
            "source",
            1,
            swap_in_theirs(r.path(), "source"),
        ),
    );
    assert_eq!(
        place_in(r.path(), "source", "target", None),
        Err(PlaceError::Changed)
    );
    assert_eq!(
        (identity(&r.path().join("target")), fs::read(&src)?),
        (orig, b"theirs".to_vec())
    );
    Ok(())
}

#[derive(Clone, Copy)]
enum SourceFault {
    UnlinkReplyLost,
    UnlinkRefused,
    /// The source cannot be read once the new name exists.
    Unreadable,
}

#[test]
fn a_source_that_cannot_be_confirmed_gone_never_drops_the_placed_item() -> Result<(), Box<dyn Error>>
{
    use SourceFault::{UnlinkRefused, UnlinkReplyLost, Unreadable};
    let rows: [(bool, SourceFault, bool, _, &[&str]); 6] = [
        (
            true,
            UnlinkReplyLost,
            false,
            Ok(Placed::RecreatedSymlink),
            &["target"],
        ),
        (
            true,
            UnlinkRefused,
            false,
            Err(PlaceError::Io(Errno::IO)),
            &["source"],
        ),
        (
            true,
            UnlinkReplyLost,
            true,
            Err(PlaceError::Unconfirmed),
            &["source", "target"],
        ),
        (
            true,
            Unreadable,
            false,
            Err(PlaceError::Unconfirmed),
            &["source", "target"],
        ),
        (
            false,
            UnlinkReplyLost,
            false,
            Ok(Placed::Linked),
            &["other", "target"],
        ),
        (
            false,
            UnlinkReplyLost,
            true,
            Err(PlaceError::Unconfirmed),
            &["other", "source", "target"],
        ),
    ];
    for (symlink, fault, replaced, want, left) in rows {
        let r = tempfile::tempdir()?;
        let src = r.path().join("source");
        let mut q = without_flags(Errno::NOSYS);
        if symlink {
            std::os::unix::fs::symlink("elsewhere", &src)?;
            q.links = Support::Rejected(Errno::OPNOTSUPP);
        } else {
            fs::write(&src, b"data")?;
            fs::hard_link(&src, r.path().join("other"))?;
        }
        q = match fault {
            UnlinkReplyLost => q_lost(q, Op::Unlink, "source", Errno::IO),
            UnlinkRefused => q_fail(q, Op::Unlink, "source", 0, Errno::IO),
            Unreadable => q_fail(q, Op::Stat, "source", 2, Errno::IO),
        };
        if replaced {
            let theirs = src.clone();
            q = q_after(
                q,
                Op::Unlink,
                "source",
                0,
                Box::new(move || fs::write(&theirs, b"theirs").expect("ok")),
            );
        }
        let orig = identity(&src);
        let _s = FsQuirks::install(r.path(), q);
        assert_eq!(place_in(r.path(), "source", "target", Some(orig)), want);
        assert_eq!(names(r.path())?, left);
        let kept = r.path().join(left.last().expect("a name is left"));
        if symlink {
            assert_eq!(fs::read_link(kept)?, Path::new("elsewhere"));
        } else {
            assert_eq!(identity(&kept), orig);
        }
    }
    Ok(())
}
