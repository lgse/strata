// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn case_only_renames_and_rollbacks() -> Result<(), Box<dyn Error>> {
    let exfat = || Quirks {
        alias_inodes: true,
        ..Quirks::exfat_fuse()
    };
    let cifs_nc = || Quirks {
        alias_inodes: true,
        ..Quirks::cifs_nocase()
    };

    for (quirks, kind) in [
        (Quirks::default as Preset, 0u8),
        (Quirks::default, 2),
        (exfat, 0),
        (exfat, 1),
    ] {
        let root = tempfile::tempdir()?;
        let _s = FsQuirks::install(root.path(), ci(quirks()));
        let src = root.path().join("report");
        make(&src, kind > 0);
        if kind == 2 {
            fs::set_permissions(&src, fs::Permissions::from_mode(0o555))?;
        }
        let (orig, mode) = (identity(&src), forced_mode(&src)? & 0o7777);
        assert_eq!(
            rename_in(root.path(), "report", "report"),
            Ok(Renamed::Unchanged)
        );
        let res = rename_in(root.path(), "report", "Report");
        let left = names(root.path())?;
        let got = fs::metadata(root.path().join(&left[0]))?.mode() & 0o7777;
        fs::set_permissions(
            root.path().join(&left[0]),
            fs::Permissions::from_mode(0o755),
        )?;
        assert!(res == Ok(Renamed::CaseOnly) && left == ["Report"]);
        assert_eq!((identity(&root.path().join("Report")), got), (orig, mode));
    }

    for (quirks, other, no_ino) in [
        (Quirks::default as Preset, false, false),
        (Quirks::default, true, false),
        (cifs_nc, false, true),
        (cifs_nc, true, true),
    ] {
        let r = tempfile::tempdir()?;
        let _s = FsQuirks::install(r.path(), ci(quirks()));
        let (cur, want) = (r.path().join("report"), r.path().join("Report"));
        fs::write(&cur, b"data")?;
        if other {
            fs::write(&want, b"other")?;
        }
        if no_ino {
            assert!(fs_quirks::autodisable_serverino(r.path()));
        }
        assert_eq!(
            super::super::super::typed_names::rename_taken(&cur, &want),
            other
        );
    }

    // Failed second step rolls back to original spelling.
    let r = tempfile::tempdir()?;
    let _s = FsQuirks::install(
        r.path(),
        q_fail(ci(Quirks::default()), Op::Rename, "Report", 1, Errno::IO),
    );
    fs::write(r.path().join("report"), b"data")?;
    let orig = identity(&r.path().join("report"));
    assert_eq!(
        rename_in(r.path(), "report", "Report"),
        Err(RenameFailure::Place(PlaceError::Io(Errno::IO)))
    );
    assert_only(r.path(), "report", orig);
    Ok(())
}

#[test]
fn hard_links_twin_spellings_and_raced_link_replacement() -> Result<(), Box<dyn Error>> {
    // Hard-linked twin spelling (CI) and distinct twin spelling (CS) both return Exists.
    for link in [true, false] {
        let r = tempfile::tempdir()?;
        let s = FsQuirks::install(
            r.path(),
            if link {
                ci(Quirks::default())
            } else {
                Quirks::default()
            },
        );
        fs::write(r.path().join("report"), b"data")?;
        if link {
            fs::hard_link(r.path().join("report"), r.path().join("Report"))?;
            assert!(super::super::super::typed_names::rename_taken(
                &r.path().join("report"),
                &r.path().join("Report")
            ));
        } else {
            fs::write(r.path().join("Report"), b"data")?;
        }
        assert_eq!(
            rename_in(r.path(), "report", "Report"),
            Err(RenameFailure::Place(PlaceError::Exists))
        );
        assert_eq!(
            (s.count(Op::Rename), names(r.path())?),
            (1, vec!["Report".into(), "report".into()])
        );
    }

    // Swapped target during hard-link check returns Unconfirmed without poisoning hard_links=true.
    let r = tempfile::tempdir()?;
    let q = q_before(
        without_flags(Errno::NOSYS),
        Op::Stat,
        "target",
        0,
        swap_in_theirs(r.path(), "target"),
    );
    let s = FsQuirks::install(r.path(), q);
    fs::write(r.path().join("source"), b"data")?;
    let orig = identity(&r.path().join("source"));
    assert_eq!(
        place_in(r.path(), "source", "target", None),
        Err(PlaceError::Unconfirmed)
    );
    assert!(
        fs::read(r.path().join("target"))? == b"theirs"
            && identity(&r.path().join("source")) == orig
    );
    assert_eq!(mount_capabilities(s.key()).hard_links, Some(true));
    assert_eq!(
        place_in(r.path(), "source", "moved", None),
        Ok(Placed::Linked)
    );
    assert_eq!(names(r.path())?, ["moved", "target"]);
    Ok(())
}
