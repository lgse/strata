// SPDX-License-Identifier: MIT

use std::{
    error::Error,
    fs,
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::Path,
    sync::atomic::Ordering,
    time::{Duration, UNIX_EPOCH},
};

use rustix::io::Errno;

use super::{
    super::{ArchiveError, MemberContent, MemberMetadata},
    ARCHIVE, Entry, Harness,
    Member::{File, Folder, Hard, Link},
    assert_same_inode, assert_tree, entries, extract_members,
};
use crate::adapters::local_operations::{
    archive::fixtures::expected_mode,
    tests::fs_quirks::{FsQuirks, Op, Quirks, Support},
};

#[test]
fn links_quota_refusals_and_mount_quirks() -> Result<(), Box<dyn Error>> {
    // Links consume no space & hard links follow renamed duplicate targets.
    let mut h = Harness::new()?;
    let mut s = h.open_with_bytes(Some(12))?;
    s.record_hard_link_targets();
    for contents in [b"first!", b"second"] {
        s.extract_file("data.txt", contents)?;
    }
    s.extract_member(
        "lnk",
        MemberContent::Symlink(b"data.txt"),
        MemberMetadata::NONE,
    )?;
    s.extract_member(
        "hard",
        MemberContent::HardLink(Path::new("data.txt")),
        MemberMetadata::NONE,
    )?;
    assert_eq!(
        s.finish_completed(Ok(()), Vec::new)?.as_deref(),
        Some("archive")
    );
    let out = s.destination.join("archive");
    assert_eq!(fs::read_link(out.join("lnk"))?, Path::new("data.txt"));
    assert_same_inode(&out.join("hard"), &out.join("data (2).txt"))?;

    // Refused links (missing hard link target, empty/nul/overlong symlink) leave no staging.
    let too_long = [b'a'; 4096];
    for (content, expected) in [
        (
            MemberContent::HardLink(Path::new("later.txt")),
            "is a hard link to “later.txt”, which was not extracted",
        ),
        (
            MemberContent::Symlink(b""),
            "has an invalid symbolic link target",
        ),
        (
            MemberContent::Symlink(b"a\0b"),
            "has an invalid symbolic link target",
        ),
        (
            MemberContent::Symlink(&too_long),
            "has an invalid symbolic link target",
        ),
    ] {
        let mut h = Harness::new()?;
        let mut s = h.open()?;
        s.record_hard_link_targets();
        let res = s.extract_member("link", content, MemberMetadata::NONE);
        assert!(s.destination.read_dir()?.next().is_none());
        assert_eq!(
            s.finish_failed(res),
            format!("Archive member “link” {expected}")
        );
    }

    // Unsupported symlinks skipped (with hard links to them); unsupported hard links copied.
    const VENV: &[Entry<'_>] = &[
        (b"bin", Folder),
        (b"bin/python", File),
        (b"bin/python3", Link(b"python")),
        (b"bin/py", Hard("bin/python3")),
    ];
    let check_links = |quirks: Quirks,
                       members: &[Entry<'_>],
                       listed: &[&str],
                       skipped: &[&str],
                       calls: usize|
     -> Result<(), Box<dyn Error>> {
        let root = tempfile::tempdir()?;
        let q = FsQuirks::install(root.path(), quirks);
        let ex = extract_members(root.path(), ARCHIVE, members, Ok(()));
        assert_eq!(ex.completed(), "bin");
        assert_eq!(entries(root.path())?, listed);
        assert_eq!(q.count(Op::Symlink), calls);
        ex.assert_skipped_links(&root.path().join("bin"), skipped);
        Ok(())
    };
    check_links(
        Quirks::ext4(),
        VENV,
        &["bin/", "bin/py", "bin/python", "bin/python3"],
        &[],
        1,
    )?;
    check_links(
        Quirks::vfat(),
        VENV,
        &["bin/", "bin/python"],
        &["python3", "py"],
        0,
    )?;
    check_links(
        Quirks::cifs(),
        &[
            (b"bin", Folder),
            (b"bin/python", File),
            (b"bin/p3", Link(b"python")),
            (b"bin/pip", Link(b"python")),
        ],
        &["bin/", "bin/python"],
        &["p3", "pip"],
        1,
    )?;
    check_links(
        Quirks {
            fail: vec![(Op::Symlink, "bad", 0, Errno::INVAL)],
            ..Quirks::ntfs3()
        },
        &[
            (b"bin", Folder),
            (b"bin/python", File),
            (b"bin/bad", Link(b"far")),
            (b"bin/python3", Link(b"python")),
        ],
        &["bin/", "bin/python", "bin/python3"],
        &["bad"],
        2,
    )?;
    check_links(
        Quirks::cifs_posix(),
        &[
            (b"bin", Folder),
            (b"bin/python", File),
            (b"bin/bad", Link(b"x\xffy")),
            (b"bin/python3", Link(b"python")),
        ],
        &["bin/", "bin/python", "bin/python3"],
        &["bad"],
        1,
    )?;

    const HL: &[Entry<'_>] = &[
        (b"d", Folder),
        (b"d/a.txt", File),
        (b"d/b.txt", Hard("d/a.txt")),
        (b"d/c.txt", Hard("d/b.txt")),
    ];
    for (quirks, shared) in [
        (Quirks::ext4(), true),
        (
            Quirks {
                links: Support::Rejected(Errno::OPNOTSUPP),
                ..Quirks::ext4()
            },
            false,
        ),
    ] {
        let root = tempfile::tempdir()?;
        let _q = FsQuirks::install(root.path(), quirks);
        let ex = extract_members(root.path(), ARCHIVE, HL, Ok(()));
        assert!(ex.completed() == "d" && ex.report.skipped.is_empty());
        let ino = |n| fs::metadata(root.path().join("d").join(n)).map(|m| m.ino());
        assert_eq!(ino("a.txt")? == ino("b.txt")?, shared);
        assert_eq!(ino("a.txt")? == ino("c.txt")?, shared);
    }
    Ok(())
}

#[test]
fn directory_metadata_restore_merge_failure_and_password_cleanup() -> Result<(), Box<dyn Error>> {
    let t1 = UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    let t2 = UNIX_EPOCH + Duration::from_secs(1_100_000_000);
    let ro = MemberMetadata {
        mode: Some(0o555),
        modified: Some(t1),
    };
    for complete in [false, true] {
        let mut h = Harness::new()?;
        let mut s = h.open()?;
        s.extract_member("ro", MemberContent::Directory, ro)?;
        s.extract_member("ro/sub", MemberContent::Directory, ro)?;
        s.extract_file("ro/sub/child.txt", b"child")?;
        let (out, mode) = if complete {
            assert_eq!(s.finish_completed(Ok(()), Vec::new)?.as_deref(), Some("ro"));
            (s.destination.join("ro"), 0o555)
        } else {
            s.cancelled.store(true, Ordering::Relaxed);
            let res = s.extract_member(
                "ro/later.txt",
                MemberContent::File(&mut &b""[..], Some(0)),
                MemberMetadata::NONE,
            );
            s.finish(res, Vec::new)?;
            (s.destination.join("archive/ro"), 0o777)
        };
        for dir in [out.join("sub"), out] {
            let meta = fs::metadata(&dir)?;
            assert_eq!(meta.permissions().mode() & 0o7777, expected_mode(mode));
            assert_eq!(meta.mtime() == 1_000_000_000, complete);
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o755))?;
        }
    }

    // Failed directory restore cleans up staging; repeated directory merges metadata.
    let mut h = Harness::new()?;
    let _q = FsQuirks::install(
        &h.destination,
        Quirks {
            fail: vec![(Op::SetTimes, "*", 0, Errno::IO)],
            ..Quirks::default()
        },
    );
    let mut s = h.open()?;
    s.extract_member("top/ro", MemberContent::Directory, ro)?;
    let Err(ArchiveError::Failed(msg)) = s.finish(Ok(()), Vec::new) else {
        panic!("fail")
    };
    assert!(msg.starts_with("Could not restore the modification time of “top/ro”: "));
    assert_tree(s.destination, [])?;

    let full = MemberMetadata {
        mode: Some(0o750),
        modified: Some(t1),
    };
    for (earlier, later, mtime) in [
        (
            MemberMetadata {
                mode: Some(0o000),
                modified: None,
            },
            full,
            t1,
        ),
        (
            full,
            MemberMetadata {
                mode: None,
                modified: Some(t2),
            },
            t2,
        ),
    ] {
        let mut h = Harness::new()?;
        let mut s = h.open()?;
        s.extract_member("dir", MemberContent::Directory, earlier)?;
        s.extract_file("dir/file.txt", b"file")?;
        s.extract_member("dir", MemberContent::Directory, later)?;
        s.finish_completed(Ok(()), Vec::new)?;
        let meta = fs::metadata(s.destination.join("dir"))?;
        assert_eq!(meta.permissions().mode() & 0o7777, expected_mode(0o750));
        assert_eq!(meta.modified()?, mtime);
    }

    // Password failure that cannot discard staging degrades to non-retryable failure.
    let mut h = Harness::new()?;
    let mut s = h.open()?;
    s.extract_file("locked/file.txt", b"file")?;
    let staging = fs::read_dir(s.destination)?.next().ok_or("stage")??.path();
    fs::set_permissions(staging.join("locked"), fs::Permissions::from_mode(0o500))?;
    let outcome = s.finish(
        Err(ArchiveError::PasswordRequired(
            crate::sandbox::archive_listing::PASSWORD_REQUIRED.into(),
        )),
        Vec::new,
    );
    let kept = s.destination.join("archive/locked");
    let _ = fs::set_permissions(&kept, fs::Permissions::from_mode(0o700));
    let _ = fs::set_permissions(staging.join("locked"), fs::Permissions::from_mode(0o700));
    assert!(
        matches!(&outcome, Err(ArchiveError::Failed(m)) if m.contains("Permission denied") && m.ends_with("Extracted entries remain in “archive”."))
    );
    assert_eq!(fs::read(kept.join("file.txt"))?, b"file");
    Ok(())
}

#[test]
fn nul_member_names_fail_without_leaking_into_skipped_report() -> Result<(), Box<dyn Error>> {
    for preset in [Quirks::ext4 as fn() -> Quirks, Quirks::vfat] {
        for (name, member) in [
            (&b"a\0b"[..], Link(b"target")),
            (&b"\0"[..], Link(b"target")),
            (&b"dir/\0link"[..], Link(b"target")),
            (&b"dir\0/link"[..], Link(b"target")),
            (&b"a\0b"[..], File),
            (&b"dir\0"[..], Folder),
        ] {
            let root = tempfile::tempdir()?;
            let _q = FsQuirks::install(root.path(), preset());
            let ex = extract_members(root.path(), ARCHIVE, &[(name, member)], Ok(()));
            assert!(
                matches!(&ex.outcome, Err(ArchiveError::Failed(msg)) if msg.contains("Refusing unsafe archive path")),
                "expected unsafe archive path rejection for {name:?}, got {:?}",
                ex.outcome
            );
            assert!(
                ex.report.skipped.is_empty(),
                "NUL path leaked into TransferReport.skipped: {:?}",
                ex.report.skipped
            );
            assert!(
                root.path().read_dir()?.next().is_none(),
                "rejected NUL member left destination artifacts"
            );
        }
    }

    // A NUL link member after a valid entry fails the extraction and does not leak into skipped.
    for member in [Link(b"ok.txt"), Hard("ok.txt")] {
        let root = tempfile::tempdir()?;
        let _q = FsQuirks::install(root.path(), Quirks::ext4());
        let ex = extract_members(
            root.path(),
            ARCHIVE,
            &[(b"ok.txt", File), (b"a\0b", member)],
            Ok(()),
        );
        assert!(
            matches!(&ex.outcome, Err(ArchiveError::Failed(msg)) if msg.contains("Refusing unsafe archive path")),
            "got {:?}",
            ex.outcome
        );
        assert!(ex.report.skipped.is_empty());
    }
    Ok(())
}
