// SPDX-License-Identifier: MIT

use std::{
    collections::HashSet, error::Error, ffi::OsStr, fs, os::unix::ffi::OsStrExt, path::Path,
    sync::atomic::Ordering,
};

use rustix::io::Errno;

use super::{
    super::{ArchiveError, ArchiveOutcome},
    ARCHIVE, Entry, Harness,
    Member::{File, Folder, Hard, Link},
    Outcome, assert_same_inode, assert_tree, entries, extract_members, file, renamed,
};
use crate::{
    adapters::local_operations::{
        archive::fixtures::{EXTRACTION_STAGE, stages},
        tests::fs_quirks::{FsQuirks, Op, Preset, Quirks, skips_malformed_name_on_fuse},
    },
    model::Location,
    services::RenameCause::{self, Alias, Invalid, Taken, TooLong},
};

#[test]
fn stored_names_rule_learning_and_uncreatable_member_errors() -> Result<(), Box<dyn Error>> {
    // ext4 vs vfat name handling & non-UTF-8 sanitization.
    const STORED: &[Entry<'_>] = &[
        (b"10:00", Folder),
        (b"10:00/c?d.txt", File),
        (b"10_00/x.txt", File),
        (b"CON", File),
        (b"Readme.txt", File),
        (b"README.TXT", File),
        (b"dot.", File),
        (b"x\xffy", File),
        (b"x?y", File),
    ];
    const WIN_RENAMES: &[(&[u8], &str, RenameCause)] = &[
        (b"10:00", "10_00", Invalid),
        (b"10_00/c?d.txt", "10_00/c_d.txt", Invalid),
        (b"10_00", "10_00 (2)", Taken),
        (b"CON", "CON_", Invalid),
        (b"README.TXT", "README (2).TXT", Alias),
        (b"dot.", "dot", Invalid),
        (b"x\xffy", "x_y", Invalid),
        (b"x?y", "x_y (2)", Invalid),
    ];
    for (preset, utf8_only) in [(Quirks::ext4 as Preset, false), (Quirks::vfat, true)] {
        let root = tempfile::tempdir()?;
        if !utf8_only
            && STORED
                .iter()
                .any(|(n, _)| skips_malformed_name_on_fuse(root.path(), OsStr::from_bytes(n)))
        {
            continue;
        }
        let q = FsQuirks::install(root.path(), preset());
        let ex = extract_members(root.path(), ARCHIVE, STORED, Ok(()));
        assert_eq!(ex.completed(), "archive");
        assert_eq!(
            ex.report.renamed,
            if utf8_only {
                renamed(&root.path().join("archive"), WIN_RENAMES)
            } else {
                vec![]
            }
        );
        assert_eq!(
            q.calls()
                .iter()
                .all(|c| c.names.iter().all(|n| n.to_str().is_some())),
            utf8_only
        );
    }

    // Rule escalation & learning only on mounts that learn (unknown fuse vs ext4).
    fn no_colon_badmsg(n: &OsStr) -> Option<Errno> {
        n.as_bytes().contains(&b':').then_some(Errno::BADMSG)
    }
    fn no_colon_inval(n: &OsStr) -> Option<Errno> {
        n.as_bytes().contains(&b':').then_some(Errno::INVAL)
    }
    const FIRST: &[Entry<'_>] = &[
        (b"10:00", Folder),
        (b"10:00/note:1.txt", File),
        (b"10:00/py:3", Link(b"note:1.txt")),
        (b"10:00/hard:1", Hard("10:00/note:1.txt")),
    ];
    const LATER: &[Entry<'_>] = &[(b"dir:1", Folder), (b"file:1", File), (b"dot.", File)];
    let colon_calls = |q: &FsQuirks| {
        q.calls()
            .into_iter()
            .filter(|c| c.names.iter().any(|n| n.as_bytes().contains(&b':')))
            .count()
    };

    for (quirks, learns) in [
        (
            Quirks {
                mount_type: Some(("fuse.strictfs", "rw,user_id=0,group_id=0")),
                invalid_name: Some(no_colon_badmsg),
                ..Quirks::default()
            },
            true,
        ),
        (
            Quirks {
                invalid_name: Some(no_colon_inval),
                fail: vec![(Op::Link, "hard:1", 0, Errno::INVAL)],
                ..Quirks::ext4()
            },
            false,
        ),
    ] {
        let root = tempfile::tempdir()?;
        let q = FsQuirks::install(root.path(), quirks);
        assert_eq!(
            extract_members(root.path(), ARCHIVE, FIRST, Ok(())).completed(),
            "10_00"
        );
        assert_same_inode(
            &root.path().join("10_00/hard_1"),
            &root.path().join("10_00/note_1.txt"),
        )?;
        assert_eq!(colon_calls(&q) == 1, learns);
        q.clear_calls();
        assert_eq!(
            extract_members(root.path(), "later.zip", LATER, Ok(())).completed(),
            "later"
        );
        assert_eq!(
            entries(&root.path().join("later"))?,
            ["dir_1/", "dot.", "file_1"]
        );
        assert_eq!(colon_calls(&q) == 0, learns);
    }

    // Uncreatable members fail naming member and reason.
    let inv = "The name isn’t valid at this location";
    let io_msg = crate::services::io_error_message(&Errno::IO.into());
    let check_fail = |member: Entry<'_>,
                      fails: &[(Op, &'static str, Errno)],
                      expected: String|
     -> Result<(), Box<dyn Error>> {
        let r = tempfile::tempdir()?;
        let _q = FsQuirks::install(
            r.path(),
            Quirks {
                fail: fails.iter().map(|(o, n, e)| (*o, *n, 0, *e)).collect(),
                ..Quirks::ext4()
            },
        );
        let ex = extract_members(r.path(), ARCHIVE, &[(b"bin/python", File), member], Ok(()));
        let Err(ArchiveError::Failed(msg)) = &ex.outcome else {
            panic!("{fails:?}")
        };
        assert_eq!(
            *msg,
            format!("{expected}. Extracted entries remain in “archive”.")
        );
        Ok(())
    };
    check_fail(
        (b"bin/p3", Link(b"python")),
        &[(Op::Symlink, "p3", Errno::NOSPC)],
        "Could not create symbolic link “bin/p3”: There is not enough space on the device".into(),
    )?;
    check_fail(
        (b"bin/lib", Folder),
        &[(Op::Mkdir, "lib", Errno::INVAL)],
        format!("Could not create “bin/lib”: {inv}"),
    )?;
    check_fail(
        (b"bin/plain", File),
        &[(Op::Create, "plain", Errno::NAMETOOLONG)],
        "Could not create “bin/plain”: The name is too long".into(),
    )?;
    check_fail(
        (b"bin/hard", Hard("bin/python")),
        &[
            (Op::Link, "hard", Errno::PERM),
            (Op::OpenSource, "python", Errno::IO),
        ],
        format!("Could not link “bin/hard” to “bin/python”: {io_msg}"),
    )?;
    Ok(())
}

#[test]
fn report_paths_and_session_publishing_outcomes() -> Result<(), Box<dyn Error>> {
    // Report names entries where extraction left them (renamed root, 255-byte TooLong, cancelled, skipped link).
    const NESTED: &[Entry<'_>] = &[(b"10:00", Folder), (b"10:00/c?d", File)];
    let check_rep = |preset: Preset,
                     archive: &str,
                     existing: Option<&str>,
                     members: &[Entry<'_>],
                     ending: Result<(), ArchiveError>,
                     check: fn(&Outcome) -> bool,
                     renames: &[(&[u8], &str, RenameCause)],
                     skipped: &[&str]|
     -> Result<(), Box<dyn Error>> {
        let root = tempfile::tempdir()?;
        let _q = FsQuirks::install(root.path(), preset());
        if let Some(ex) = existing {
            fs::create_dir(root.path().join(ex))?;
        }
        let ex = extract_members(root.path(), archive, members, ending);
        assert!(check(&ex.outcome), "{archive}: {:?}", ex.outcome);
        assert_eq!(ex.report.renamed, renamed(root.path(), renames));
        ex.assert_skipped_links(root.path(), skipped);
        if let Ok(ArchiveOutcome::Cancelled { not_attempted, .. }) = &ex.outcome {
            assert_eq!(
                *not_attempted,
                [Location::local(root.path().join(format!(
                    "archive/10_00/later_x{}/next.txt",
                    "a".repeat(248)
                )))]
            );
        }
        Ok(())
    };
    let long = format!("{}.zip", "a".repeat(256));
    let long255 = "a".repeat(255);
    check_rep(
        Quirks::vfat,
        ARCHIVE,
        Some("10_00"),
        NESTED,
        Ok(()),
        |o| matches!(o, Ok(ArchiveOutcome::Completed(Some(n))) if n == "10_00 (2)"),
        &[
            (b"10:00", "10_00 (2)", Invalid),
            (b"10_00 (2)/c?d", "10_00 (2)/c_d", Invalid),
        ],
        &[],
    )?;
    check_rep(
        Quirks::ext4,
        &long,
        None,
        &[(b"a.txt", File), (b"b.txt", File)],
        Ok(()),
        |o| matches!(o, Ok(ArchiveOutcome::Completed(Some(n))) if n.len() == 255),
        &[(&long.as_bytes()[..256], &long255, TooLong)],
        &[],
    )?;
    check_rep(
        Quirks::vfat,
        ARCHIVE,
        None,
        NESTED,
        Err(ArchiveError::Cancelled),
        |o| matches!(o, Ok(ArchiveOutcome::Cancelled { .. })),
        &[
            (b"archive/10:00", "archive/10_00", Invalid),
            (b"archive/10_00/c?d", "archive/10_00/c_d", Invalid),
        ],
        &[],
    )?;
    check_rep(
        Quirks::vfat,
        ARCHIVE,
        None,
        &[(b"bin/lnk", Link(b"target"))],
        Ok(()),
        |o| matches!(o, Ok(ArchiveOutcome::Completed(Some(n))) if n == "bin"),
        &[],
        &["bin/lnk"],
    )?;

    // Unsafe path sanitization, single-root collision + late cancel, and drop-publishes.
    let mut h = Harness::new()?;
    h.destination = h.root.path().join("dest");
    fs::create_dir(&h.destination)?;
    let mut s = h.open_named("bundle.zip")?;
    s.extract_file("../escaped.txt", b"escaped")?;
    s.extract_file("escaped.txt", b"dup")?;
    assert_eq!(
        s.finish_completed(Ok(()), Vec::new)?.as_deref(),
        Some("bundle")
    );
    assert_tree(
        s.root,
        [
            ("dest/bundle/escaped.txt", file(b"escaped")),
            ("dest/bundle/escaped (2).txt", file(b"dup")),
        ],
    )?;

    let mut h = Harness::new()?;
    fs::write(h.destination.join("readme.txt"), b"existing")?;
    let mut s = h.open()?;
    s.extract_file("readme.txt", b"archived")?;
    s.cancelled.store(true, Ordering::Relaxed);
    assert_eq!(
        s.finish_completed(Ok(()), Vec::new)?.as_deref(),
        Some("readme (2).txt")
    );
    assert_tree(
        s.destination,
        [
            ("readme.txt", file(b"existing")),
            ("readme (2).txt", file(b"archived")),
        ],
    )?;

    let mut h = Harness::new()?;
    let mut s = h.open()?;
    s.extract_file("done.txt", b"done")?;
    drop(s);
    assert!(stages(&h.destination, EXTRACTION_STAGE)?.is_empty());
    assert_tree(&h.destination, [("archive/done.txt", file(b"done"))])?;

    // Every outcome shape publishes cleanly.
    enum Exp {
        Done(Option<&'static str>),
        Fail(&'static str),
        Cancel(&'static [&'static str]),
    }
    for (members, result, expected, files) in [
        (&[][..], Ok(()), Exp::Done(None), &[][..]),
        (
            &["only.txt"],
            Ok(()),
            Exp::Done(Some("only.txt")),
            &["only.txt"],
        ),
        (
            &["a.txt", "b/c.txt"],
            Ok(()),
            Exp::Done(Some("archive")),
            &["archive/a.txt", "archive/b/c.txt"],
        ),
        (
            &["a.txt"],
            Err(ArchiveError::Failed("boom".into())),
            Exp::Fail("boom. Extracted entries remain in “archive”."),
            &["archive/a.txt"],
        ),
        (
            &["a.txt"],
            Err(ArchiveError::Cancelled),
            Exp::Cancel(&["archive/a.txt"]),
            &["archive/a.txt"],
        ),
    ] {
        let mut h = Harness::new()?;
        let mut s = h.open()?;
        for m in members {
            s.extract_file(m, m.as_bytes())?;
        }
        let out = s.finish(result, Vec::new);
        match expected {
            Exp::Done(n) => {
                assert!(matches!(&out, Ok(ArchiveOutcome::Completed(a)) if a.as_deref() == n))
            }
            Exp::Fail(m) => assert!(matches!(&out, Err(ArchiveError::Failed(a)) if a == m)),
            Exp::Cancel(ps) => assert!(
                matches!(&out, Ok(ArchiveOutcome::Cancelled { completed, failed, not_attempted }) if *completed == s.locations(ps) && failed.is_empty() && not_attempted.is_empty())
            ),
        }
        let top: HashSet<_> = files
            .iter()
            .filter_map(|f| Path::new(f).iter().next())
            .collect();
        assert_eq!(s.destination.read_dir()?.count(), top.len());
    }
    Ok(())
}
