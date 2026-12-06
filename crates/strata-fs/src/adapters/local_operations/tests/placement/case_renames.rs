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

#[test]
fn a_rename_whose_reply_is_lost_is_confirmed_only_by_a_number_the_mount_does_not_make_up()
-> Result<(), Box<dyn Error>> {
    for (preset, want) in [
        (
            Quirks::default as Preset,
            Ok(Renamed::Direct(Placed::Renamed)),
        ),
        (
            Quirks::cifs_noserverino,
            Err(RenameFailure::Place(PlaceError::Unconfirmed)),
        ),
    ] {
        let root = tempfile::tempdir()?;
        let _s = FsQuirks::install(
            root.path(),
            q_lost(preset(), Op::Rename, "target", Errno::IO),
        );
        fs::write(root.path().join("source"), b"data")?;
        let orig = identity(&root.path().join("source"));
        assert_eq!(rename_in(root.path(), "source", "target"), want);
        assert_only(root.path(), "target", orig);
    }
    Ok(())
}

#[test]
fn a_case_only_rename_that_cannot_be_confirmed_reports_the_spelling_the_folder_lists()
-> Result<(), Box<dyn Error>> {
    type Fault = fn(Quirks, &Path) -> Quirks;
    let renumbered: Fault = |q, root| {
        let target = root.join("Report");
        let renumber = Box::new(move || fs_quirks::renumbered(&target));
        q_after(q, Op::Rename, "Report", 1, renumber)
    };
    let lost_and_renumbered: Fault = |q, root| {
        let target = root.join("Report");
        let renumber = Box::new(move || fs_quirks::renumbered(&target));
        let q = q_lost(q, Op::Rename, "Report", Errno::IO);
        q_after(q, Op::Rename, "Report", 1, renumber)
    };
    // The move to the new spelling is refused, yet the item has left the originals folder
    // under another number when it is put back, as when a server carries out a request it
    // answered with an error. A mount that ignores case reaches it by either spelling.
    fn reappears(q: Quirks, root: &Path, spelling: &'static str) -> Quirks {
        let root = root.to_path_buf();
        let arrive = Box::new(move || {
            let aside = names(&root)
                .expect("ok")
                .into_iter()
                .find(|name| name.starts_with(".strata-originals-"))
                .expect("the item is aside");
            let target = root.join(spelling);
            fs::rename(root.join(aside).join("report"), &target).expect("ok");
            fs_quirks::renumbered(&target);
        });
        let q = q_fail(q, Op::Rename, "Report", 1, Errno::IO);
        q_before(q, Op::Rename, "report", 3, arrive)
    }
    let carried_out_after_refusal: Fault = |q, root| reappears(q, root, "Report");
    let undone_after_refusal: Fault = |q, root| reappears(q, root, "report");
    let unconfirmed = Err(RenameFailure::Place(PlaceError::Unconfirmed));
    for (fault, want, listed) in [
        (renumbered, Ok(Renamed::CaseOnly), "Report"),
        (lost_and_renumbered, Ok(Renamed::CaseOnly), "Report"),
        (carried_out_after_refusal, Ok(Renamed::CaseOnly), "Report"),
        (undone_after_refusal, unconfirmed, "report"),
    ] {
        let root = tempfile::tempdir()?;
        let q = fault(ci(Quirks::cifs_noserverino()), root.path());
        let _s = FsQuirks::install(root.path(), q);
        fs::write(root.path().join("report"), b"data")?;
        assert_eq!(rename_in(root.path(), "report", "Report"), want);
        assert_eq!(names(root.path())?, [listed]);
        assert_eq!(fs::read(root.path().join(listed))?, b"data");
    }
    Ok(())
}

#[test]
fn direct_rename_does_not_confirm_unrelated_same_size_target_on_enoent()
-> Result<(), Box<dyn Error>> {
    let root = tempfile::tempdir()?;
    let src = root.path().join("source");
    let dst = root.path().join("target");
    fs::write(&src, b"same")?;
    let mtime = fs::metadata(&src)?.modified()?;
    let (gone, arrived) = (src.clone(), dst.clone());
    let q = q_before(
        q_fail(
            Quirks::cifs_noserverino(),
            Op::Rename,
            "target",
            0,
            Errno::NOENT,
        ),
        Op::Rename,
        "target",
        0,
        Box::new(move || {
            fs::remove_file(&gone).expect("remove source");
            fs::write(&arrived, b"same").expect("write lookalike target");
            fs::File::options()
                .write(true)
                .open(&arrived)
                .expect("open target")
                .set_modified(mtime)
                .expect("match mtime");
        }),
    );
    let _s = FsQuirks::install(root.path(), q);
    assert_eq!(
        rename_in(root.path(), "source", "target"),
        Err(RenameFailure::Place(PlaceError::Unconfirmed))
    );
    assert_eq!(names(root.path())?, ["target"]);
    assert_eq!(fs::read(&dst)?, b"same");
    Ok(())
}

#[test]
fn direct_rename_non_moving_io_on_case_alias_returns_io_error() -> Result<(), Box<dyn Error>> {
    for alias_inodes in [false, true] {
        let root = tempfile::tempdir()?;
        let base = Quirks {
            alias_inodes,
            ..ci(Quirks::default())
        };
        let _s = FsQuirks::install(
            root.path(),
            q_fail(base, Op::Rename, "Report", 0, Errno::IO),
        );
        fs::write(root.path().join("report"), b"data")?;
        let orig = identity(&root.path().join("report"));
        assert_eq!(
            rename_in(root.path(), "report", "Report"),
            Err(RenameFailure::Place(PlaceError::Io(Errno::IO)))
        );
        assert_only(root.path(), "report", orig);
    }
    Ok(())
}

#[test]
fn case_only_symlink_rename_succeeds_where_renames_renumber() -> Result<(), Box<dyn Error>> {
    let root = tempfile::tempdir()?;
    let target = root.path().join("Report");
    let q = q_after(
        Quirks {
            symlinks: Support::Supported,
            ..ci(Quirks::cifs_noserverino())
        },
        Op::Rename,
        "Report",
        1,
        Box::new(move || fs_quirks::renumbered(&target)),
    );
    let _s = FsQuirks::install(root.path(), q);
    std::os::unix::fs::symlink("target-a", root.path().join("report"))?;
    assert_eq!(
        rename_in(root.path(), "report", "Report"),
        Ok(Renamed::CaseOnly)
    );
    assert_eq!(names(root.path())?, ["Report"]);
    assert_eq!(
        fs::read_link(root.path().join("Report"))?,
        Path::new("target-a")
    );
    Ok(())
}

#[test]
fn a_spelling_matched_beyond_case_is_a_folders_own_but_not_a_hard_linked_files()
-> Result<(), Box<dyn Error>> {
    use super::super::super::placement::alias_of;

    let without_trailing_dot = || Quirks {
        stored_as: Some(|name| {
            name.to_str()
                .and_then(|s| s.strip_suffix('.'))
                .map(OsString::from)
        }),
        ..Quirks::default()
    };

    let root = tempfile::tempdir()?;
    let scope = FsQuirks::install(root.path(), without_trailing_dot());
    fs::write(root.path().join("alpha"), b"shared")?;
    fs::hard_link(root.path().join("alpha"), root.path().join("beta"))?;
    let dir = open_local_parent_directory(root.path())?;
    assert!(
        alias_of(
            fs(),
            Entry::new(&dir, OsStr::new("alpha")),
            Entry::new(&dir, OsStr::new("beta.")),
        )
        .is_none()
    );
    assert_eq!(
        rename_in(root.path(), "alpha", "beta."),
        Err(RenameFailure::Place(PlaceError::Exists))
    );
    assert_eq!(scope.count(Op::Rename), 1);
    assert_eq!(names(root.path())?, ["alpha", "beta"]);

    let root = tempfile::tempdir()?;
    let _scope = FsQuirks::install(root.path(), without_trailing_dot());
    make(&root.path().join("beta"), true);
    let orig = identity(&root.path().join("beta"));
    let dir = open_local_parent_directory(root.path())?;
    assert!(
        alias_of(
            fs(),
            Entry::new(&dir, OsStr::new("beta")),
            Entry::new(&dir, OsStr::new("beta.")),
        )
        .is_some()
    );
    assert_eq!(
        rename_in(root.path(), "beta", "beta."),
        Ok(Renamed::CaseOnly)
    );
    assert_only(root.path(), "beta", orig);
    assert_eq!(fs::read(root.path().join("beta/inside.txt"))?, b"inside");
    Ok(())
}

#[test]
fn alias_of_rejects_vacuous_match_after_concurrent_rename() -> Result<(), Box<dyn Error>> {
    use super::super::super::placement::alias_of;

    let root = tempfile::tempdir()?;
    let from_path = root.path().join("alpha");
    let moved_path = root.path().join("other");
    let q = q_before(
        ci(Quirks::default()),
        Op::Names,
        ".",
        0,
        Box::new(move || fs::rename(&from_path, &moved_path).expect("rename")),
    );
    let _scope = FsQuirks::install(root.path(), q);
    fs::create_dir(root.path().join("alpha"))?;
    let dir = open_local_parent_directory(root.path())?;
    assert!(
        alias_of(
            fs(),
            Entry::new(&dir, OsStr::new("alpha")),
            Entry::new(&dir, OsStr::new("Alpha")),
        )
        .is_none()
    );
    Ok(())
}

#[test]
fn alias_of_rejects_cross_directory_hardlinks() -> Result<(), Box<dyn Error>> {
    use super::super::super::{placement::alias_of, typed_names::rename_taken};

    let root = tempfile::tempdir()?;
    let dir_a = root.path().join("a");
    let dir_b = root.path().join("b");
    fs::create_dir(&dir_a)?;
    fs::create_dir(&dir_b)?;
    fs::write(dir_a.join("report"), b"shared")?;
    fs::hard_link(dir_a.join("report"), dir_b.join("report"))?;
    let scope = FsQuirks::install(root.path(), ci(Quirks::default()));
    let fd_a = open_local_parent_directory(&dir_a)?;
    let fd_b = open_local_parent_directory(&dir_b)?;
    assert!(
        alias_of(
            fs(),
            Entry::new(&fd_a, OsStr::new("report")),
            Entry::new(&fd_b, OsStr::new("Report")),
        )
        .is_none()
    );
    assert!(rename_taken(&dir_a.join("report"), &dir_b.join("Report")));
    assert_eq!(
        rename_in_place(
            fs(),
            Entry::new(&fd_a, OsStr::new("report")),
            Entry::new(&fd_b, OsStr::new("Report")),
        ),
        Err(RenameFailure::Place(PlaceError::Exists))
    );
    assert_eq!(scope.count(Op::Rename), 1);
    assert_eq!(names(&dir_a)?, ["report"]);
    assert_eq!(names(&dir_b)?, ["report"]);
    Ok(())
}
