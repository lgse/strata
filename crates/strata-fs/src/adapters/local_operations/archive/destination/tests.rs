// SPDX-License-Identifier: MIT

use std::{
    error::Error,
    ffi::{OsStr, OsString},
    fs,
    io::Write,
    os::unix::{
        ffi::{OsStrExt, OsStringExt},
        fs::{MetadataExt, PermissionsExt, symlink},
    },
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use super::{
    super::fixtures::{EXTRACTION_STAGE, expected_mode, names},
    ExtractNameResolver, ExtractionDestination, FUSE_SUPER_MAGIC, MemberMetadata, archive_stem,
    sanitized_archive_path,
};
use crate::adapters::local_operations::tests::fs_quirks::{FsQuirks, Op, Quirks, Support};

fn put<T>(
    d: &ExtractionDestination,
    p: impl AsRef<Path>,
    f: impl FnMut(&super::Placed) -> Result<T, super::Unmade>,
) -> Result<(T, PathBuf), String> {
    let mut r = ExtractNameResolver::new(d);
    let (placed, val) = r.leaf(d, p.as_ref(), f)?;
    Ok((val, r.made(placed)))
}

fn stage(
    d: &ExtractionDestination,
    files: &[&str],
) -> Result<(OsString, ExtractionDestination), Box<dyn Error>> {
    let (name, st) = d.create_staging()?;
    let mut r = ExtractNameResolver::new(&st);
    for f in files {
        let (pl, mut c) = r
            .leaf(&st, Path::new(f), |p| st.create_file(p, None))
            .map_err(String::from)?;
        c.write_all(f.as_bytes())?;
        r.made(pl);
    }
    Ok((name, st))
}

#[test]
fn path_sanitization_and_archive_stem_parsing() -> Result<(), Box<dyn Error>> {
    for bad in [
        "",
        ".",
        "./",
        "..",
        "safe/..",
        "/tmp/a",
        "C:\\tmp\\a",
        "C:a",
        "./c:notes",
        "//srv/s/a",
        "\0",
        "a\0b",
        "dir/\0file",
        "dir\0/file",
        "dir\\a\0b",
        "a\0b/../clean",
    ] {
        assert!(sanitized_archive_path(bad).is_err(), "accepted {bad:?}");
    }
    assert!(
        sanitized_archive_path(OsStr::from_bytes(b"a\xff\0b")).is_err(),
        "accepted non-UTF-8 path with NUL"
    );
    assert_eq!(
        sanitized_archive_path(OsStr::from_bytes(b"report-\xff.txt"))?,
        Path::new(OsStr::from_bytes(b"report-\xff.txt"))
    );
    for (raw, exp) in [
        ("../marker", "marker"),
        ("safe\\..\\..\\marker", "marker"),
        ("folder/./nested//item.txt", "folder/nested/item.txt"),
        ("names\\c:notes", "names/c:notes"),
        ("safe/C:/marker", "safe/C:/marker"),
    ] {
        assert_eq!(sanitized_archive_path(raw)?, Path::new(exp), "{raw:?}");
    }
    for (name, stem) in [
        ("a.tar.gz", "a"),
        ("a.TGZ", "a"),
        ("a.zip", "a"),
        ("café.SKILL", "café"),
        (".hidden.skill", ".hidden"),
        ("a.7z", "a"),
        ("a.rar", "a"),
        ("..tar.gz", "..tar.gz"),
    ] {
        assert_eq!(archive_stem(name), stem, "{name}");
    }
    Ok(())
}

#[test]
fn pinned_destination_symlink_confinement_links_and_staging_cleanup() -> Result<(), Box<dyn Error>>
{
    // Pinned fd survives rename & symlink swap; rejects relative open.
    let root = tempfile::tempdir()?;
    let (target, moved, ext) = (
        root.path().join("t"),
        root.path().join("m"),
        root.path().join("e"),
    );
    fs::create_dir(&target)?;
    fs::create_dir(&ext)?;
    let dest = ExtractionDestination::open(&target)?;
    assert!(matches!(dest.available_bytes()?, Some(b) if b > 0));
    fs::rename(&target, &moved)?;
    symlink(&ext, &target)?;

    let (sname, staging) = dest.create_staging()?;
    let (mut f, created) = put(&staging, "nested/file.txt", |p| {
        staging.create_file(p, None)
    })?;
    f.write_all(b"contents")?;
    drop(f);
    assert_eq!(fs::read(moved.join(&sname).join(&created))?, b"contents");
    staging.remove_file(&created)?;
    put(&staging, "second.txt", |p| staging.create_file(p, None))?
        .0
        .write_all(b"second")?;
    assert!(
        dest.publish_staging_as_folder(&sname, "bad\0name.zip")
            .expect_err("NUL folder name rejected")
            .contains("Invalid extraction folder name")
    );
    assert_eq!(
        dest.publish_staging_as_folder(&sname, "bundle.zip")?,
        "bundle"
    );
    assert!(
        moved.join("bundle/nested").is_dir()
            && fs::read(moved.join("bundle/second.txt"))? == b"second"
    );
    assert!(
        ext.read_dir()?.next().is_none()
            && ExtractionDestination::open(Path::new("relative")).is_err()
    );

    // Never follows symlinks (dir, file, dangling); links stored verbatim; staging removal stays confined.
    fs::write(ext.join("keep.txt"), b"original")?;
    let sroot = tempfile::tempdir()?;
    let sdest = ExtractionDestination::open(sroot.path())?;
    symlink(&ext, sroot.path().join("redirect"))?;
    symlink(ext.join("keep.txt"), sroot.path().join("leaf"))?;
    symlink(ext.join("missing"), sroot.path().join("dangling"))?;
    put(&sdest, "file.txt", |p| sdest.create_file(p, None))?
        .0
        .write_all(b"data")?;

    assert_eq!(
        put(&sdest, "redirect/new.txt", |p| sdest.create_file(p, None))?.1,
        Path::new("redirect (2)/new.txt")
    );
    assert!(
        put(&sdest, "linked", |p| sdest
            .create_hard_link(p, Path::new("redirect/keep.txt")))
        .is_err()
    );
    assert!(
        sdest
            .apply_directory_metadata(
                Path::new("redirect"),
                MemberMetadata {
                    mode: Some(0o700),
                    modified: None
                },
                0o022
            )
            .is_err()
    );
    for name in ["leaf", "dangling"] {
        assert_eq!(
            put(&sdest, name, |p| sdest.create_file(p, None))?.1,
            PathBuf::from(format!("{name} (2)"))
        );
    }
    assert!(fs::read(ext.join("keep.txt"))? == b"original" && ext.read_dir()?.count() == 1);

    let mtime = UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    let lnk = |n, t: &str, m: Option<SystemTime>| {
        put(&sdest, n, |p| sdest.create_symlink(p, OsStr::new(t), m)).map(|(_, p)| p)
    };
    assert_eq!(lnk("lnk", "/etc/passwd", None)?, Path::new("lnk"));
    assert_eq!(lnk("lnk", "file.txt", Some(mtime))?, Path::new("lnk (2)"));
    assert_eq!(
        put(&sdest, "nested/hard", |p| sdest
            .create_hard_link(p, Path::new("file.txt")))?
        .1,
        Path::new("nested/hard")
    );
    assert_eq!(
        fs::read_link(sroot.path().join("lnk"))?,
        Path::new("/etc/passwd")
    );
    assert_eq!(
        fs::symlink_metadata(sroot.path().join("lnk (2)"))?.mtime(),
        1_000_000_000
    );
    assert_eq!(
        fs::metadata(sroot.path().join("nested/hard"))?.ino(),
        fs::metadata(sroot.path().join("file.txt"))?.ino()
    );
    assert!(
        put(&sdest, "bad", |p| sdest
            .create_hard_link(p, Path::new("missing")))
        .is_err()
    );

    let croot = tempfile::tempdir()?;
    let cdest = ExtractionDestination::open(croot.path())?;
    let (with_link, _) = stage(&cdest, &["a/b/deep.txt"])?;
    symlink(&ext, croot.path().join(&with_link).join("a/link"))?;
    cdest.remove_staging(&with_link)?;
    assert!(
        croot.path().read_dir()?.next().is_none() && fs::read(ext.join("keep.txt"))? == b"original"
    );

    let (empty, _) = stage(&cdest, &[])?;
    let (dirs_only, dd) = cdest.create_staging()?;
    ExtractNameResolver::new(&dd)
        .folder(&dd, Path::new("a/b/c"))
        .map_err(String::from)?;
    let (full, _) = stage(&cdest, &["a/kept.txt"])?;
    assert!(cdest.remove_empty_staging(&empty)? && !cdest.remove_empty_staging(&full)?);
    assert!(
        cdest.remove_directory_only_staging(&dirs_only)?
            && !cdest.remove_directory_only_staging(&full)?
    );
    assert!(!croot.path().join(&empty).exists() && !croot.path().join(&dirs_only).exists());
    Ok(())
}

#[test]
fn conflict_resolution_length_limits_placement_fallbacks_and_metadata_errors()
-> Result<(), Box<dyn Error>> {
    // Root pinning, native bytes, trailing dot, and publish retry after EACCES.
    let root = tempfile::tempdir()?;
    fs::create_dir(root.path().join("folder"))?;
    let dest = ExtractionDestination::open(root.path())?;
    let mut r = ExtractNameResolver::new(&dest);
    let (first, _) = r
        .leaf(&dest, Path::new("folder/one.txt"), |p| {
            dest.create_file(p, None)
        })
        .map_err(String::from)?;
    assert_eq!(r.made(first), Path::new("folder (2)/one.txt"));
    let (second, _) = r
        .leaf(&dest, Path::new("folder/nested/two.txt"), |p| {
            dest.create_file(p, None)
        })
        .map_err(String::from)?;
    assert_eq!(second.path, Path::new("folder (2)/nested/two.txt"));

    for (raw, renamed) in [
        (&b"report-\xff.txt"[..], &b"report-\xff (2).txt"[..]),
        (b"readme.", b"readme. (2)"),
    ] {
        let d = tempfile::tempdir()?;
        let (name, exp) = (
            PathBuf::from(OsString::from_vec(raw.to_vec())),
            PathBuf::from(OsString::from_vec(renamed.to_vec())),
        );
        fs::write(d.path().join(&name), b"orig")?;
        let ed = ExtractionDestination::open(d.path())?;
        assert_eq!(put(&ed, &name, |p| ed.create_file(p, None))?.1, exp);
    }

    let froot = tempfile::tempdir()?;
    let _q = FsQuirks::install(
        froot.path(),
        Quirks {
            fail: vec![(Op::Rename, "bundle", 0, rustix::io::Errno::ACCESS)],
            ..Quirks::default()
        },
    );
    let fdest = ExtractionDestination::open(froot.path())?;
    let (st, _) = stage(&fdest, &["first.txt"])?;
    assert!(
        fdest
            .publish_staging_as_folder(&st, "bundle.zip")
            .expect_err("refused")
            .contains("Could not publish")
    );
    assert_eq!(
        fdest.publish_staging_as_folder(&st, "bundle.zip")?,
        "bundle"
    );

    // 255-byte limit on ntfs-3g without RENAME_NOREPLACE, plus placement fallbacks.
    let r = tempfile::tempdir()?;
    let _q = FsQuirks::install(
        r.path(),
        Quirks {
            rename_flags: Support::Rejected(rustix::io::Errno::INVAL),
            ..Quirks::ntfs_3g()
        },
    );
    let (folder, file, num_file, pub_folder) = (
        "b".repeat(253),
        format!("{}.txt", "r".repeat(251)),
        format!("{} (2).txt", "r".repeat(247)),
        format!("{} (1)", "b".repeat(251)),
    );
    fs::write(r.path().join(&folder), b"t")?;
    fs::write(r.path().join(&file), b"t")?;
    let d = ExtractionDestination::open(r.path())?;
    let (st, _) = stage(&d, &["a.txt"])?;
    assert_eq!(
        d.publish_staging_as_folder(&st, &format!("{folder}.zip"))?,
        pub_folder
    );
    let (st2, st2d) = stage(&d, &[&file])?;
    assert_eq!(
        d.publish_single_root(&st2d, Path::new(&file))?,
        OsString::from(&num_file)
    );
    d.remove_directory_only_staging(&st2)?;
    assert_eq!(names(r.path())?, [&*pub_folder, &folder, &num_file, &file]);

    for (quirks, ok) in [
        (Quirks::without_rename_flags(), true),
        (Quirks::sshfs(), true),
        (Quirks::without_placement(), false),
    ] {
        let r = tempfile::tempdir()?;
        let _q = FsQuirks::install(r.path(), quirks);
        let d = ExtractionDestination::open(r.path())?;
        let (_, st) = stage(&d, &["readme.txt"])?;
        assert_eq!(
            d.publish_single_root(&st, Path::new("readme.txt")).is_ok(),
            ok
        );
    }

    // Unsupported chmod/settimes errnos skipped while EIO fails; FUSE skips link mtime.
    let mtime = UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    let meta = MemberMetadata {
        mode: Some(0o555),
        modified: Some(mtime),
    };
    for (errno, skipped) in [
        (rustix::io::Errno::PERM, true),
        (rustix::io::Errno::IO, false),
    ] {
        let r = tempfile::tempdir()?;
        let _q = FsQuirks::install(
            r.path(),
            Quirks {
                fail: vec![
                    (Op::ChmodFd, "*", 0, errno),
                    (Op::SetTimes, "*", 0, errno),
                    (Op::SetTimes, "*", 0, errno),
                ],
                ..Quirks::default()
            },
        );
        let d = ExtractionDestination::open(r.path())?;
        ExtractNameResolver::new(&d)
            .folder(&d, Path::new("folder"))
            .map_err(String::from)?;
        let (f, _) = put(&d, "file.txt", |p| d.create_file(p, None))?;
        assert_eq!(
            d.apply_directory_metadata(Path::new("folder"), meta, 0o022)
                .is_ok(),
            skipped
        );
        assert_eq!(d.set_file_times(&f, mtime).is_ok(), skipped);
    }
    let fuse = tempfile::tempdir()?;
    let _q = FsQuirks::install(
        fuse.path(),
        Quirks {
            fs_type: Some(FUSE_SUPER_MAGIC),
            ..Quirks::default()
        },
    );
    let fd = ExtractionDestination::open(fuse.path())?;
    put(&fd, "lnk", |p| {
        fd.create_symlink(p, OsStr::new("target"), Some(mtime))
    })?;
    assert_ne!(
        fs::symlink_metadata(fuse.path().join("lnk"))?.mtime(),
        1_000_000_000
    );
    Ok(())
}

const REMOVE_TREE_NOFILE_ENV: &str = "STRATA_TEST_REMOVE_TREE_NOFILE";

fn build_deep_dir(
    base: &Path,
    depth: usize,
    component: &str,
) -> Result<std::os::fd::OwnedFd, Box<dyn Error>> {
    use rustix::fs::{Mode, OFlags, mkdirat, open, openat};
    let mut current = open(
        base,
        OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    for index in 0..depth {
        let name = format!("{component}{index}");
        mkdirat(&current, &name, Mode::from_raw_mode(0o700))?;
        current = openat(
            &current,
            &name,
            OFlags::PATH | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )?;
    }
    Ok(current)
}

fn write_at_dir(
    dir: &std::os::fd::OwnedFd,
    name: &str,
    contents: &[u8],
) -> Result<(), Box<dyn Error>> {
    use rustix::fs::{Mode, OFlags, openat};
    let fd = openat(
        dir,
        name,
        OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC,
        Mode::from_raw_mode(0o600),
    )?;
    let mut file = fs::File::from(fd);
    file.write_all(contents)?;
    Ok(())
}

fn find_staging_entry(root: &Path) -> PathBuf {
    fs::read_dir(root)
        .expect("read root")
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|path| {
            path.file_name()
                .and_then(OsStr::to_str)
                .is_some_and(|name| name.starts_with(EXTRACTION_STAGE))
        })
        .expect("staging entry exists")
}

#[test]
fn remove_tree_handles_deep_trees_under_tight_fd_limit() -> Result<(), Box<dyn Error>> {
    let inner = "adapters::local_operations::archive::destination::tests::remove_tree_deep_under_descriptor_limit";
    let out = std::process::Command::new(std::env::current_exe()?)
        .args([inner, "--exact", "--ignored", "--test-threads=1"])
        .env(REMOVE_TREE_NOFILE_ENV, "1")
        .output()?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success() && stdout.contains("1 passed"),
        "{stdout}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(())
}

#[test]
#[ignore = "run by remove_tree_handles_deep_trees_under_tight_fd_limit"]
fn remove_tree_deep_under_descriptor_limit() -> Result<(), Box<dyn Error>> {
    if std::env::var_os(REMOVE_TREE_NOFILE_ENV).is_none() {
        return Ok(());
    }
    let root = tempfile::tempdir()?;
    let outside = tempfile::tempdir()?;
    fs::write(outside.path().join("keep.txt"), b"outside")?;
    let dest = ExtractionDestination::open(root.path())?;

    let open_fds = fs::read_dir("/proc/self/fd")?.count() as u64;
    let limit = open_fds.saturating_add(24).max(64);
    let depth = (limit as usize + 80).max(140);

    let (deep_files, _) = dest.create_staging()?;
    {
        let bottom = build_deep_dir(&root.path().join(&deep_files), depth, "d")?;
        write_at_dir(&bottom, "leaf.txt", b"leaf")?;
        rustix::fs::symlinkat(outside.path(), &bottom, "escape")?;
    }

    let (deep_dirs, _) = dest.create_staging()?;
    let _ = build_deep_dir(&root.path().join(&deep_dirs), depth, "e")?;
    fs::create_dir_all(root.path().join(&deep_dirs).join("e0/branch/sub"))?;

    let (deep_kept, _) = dest.create_staging()?;
    let kept_bottom = build_deep_dir(&root.path().join(&deep_kept), depth, "k")?;
    write_at_dir(&kept_bottom, "keep.txt", b"keep")?;
    drop(kept_bottom);

    // Exceed Linux's 4096-byte PATH_MAX so chunked re-opening is also exercised under the limit.
    let (long_path, _) = dest.create_staging()?;
    {
        let long_segment = "x".repeat(80);
        let long_bottom = build_deep_dir(&root.path().join(&long_path), 60, &long_segment)?;
        write_at_dir(&long_bottom, "deep.txt", b"deep")?;
    }

    rustix::process::setrlimit(
        rustix::process::Resource::Nofile,
        rustix::process::Rlimit {
            current: Some(limit),
            maximum: Some(limit),
        },
    )?;

    dest.remove_staging(&deep_files)?;
    assert!(!root.path().join(&deep_files).exists());
    assert_eq!(fs::read(outside.path().join("keep.txt"))?, b"outside");

    assert!(dest.remove_directory_only_staging(&deep_dirs)?);
    assert!(!root.path().join(&deep_dirs).exists());

    assert!(!dest.remove_directory_only_staging(&deep_kept)?);
    let mut kept_file = root.path().join(&deep_kept);
    for index in 0..depth {
        kept_file.push(format!("k{index}"));
    }
    assert_eq!(fs::read(kept_file.join("keep.txt"))?, b"keep");
    dest.remove_staging(&deep_kept)?;
    assert!(!root.path().join(&deep_kept).exists());

    dest.remove_staging(&long_path)?;
    assert!(!root.path().join(&long_path).exists());

    // SMB keeps folders open in this process listed after rmdir; ensure cleanup closes first.
    let smb_root = tempfile::tempdir()?;
    let _q = FsQuirks::install(smb_root.path(), Quirks::cifs());
    let smb_dest = ExtractionDestination::open(smb_root.path())?;
    let (smb_stage, _) = stage(&smb_dest, &["a/b/c/file.txt"])?;
    smb_dest.remove_staging(&smb_stage)?;
    assert!(smb_root.path().read_dir()?.next().is_none());
    Ok(())
}

#[test]
fn staging_creation_uses_private_mode_and_verifies_identity() -> Result<(), Box<dyn Error>> {
    // 1. Staging starts 0o700; publishing restores umask-adjusted folder permissions.
    let root = tempfile::tempdir()?;
    let dest = ExtractionDestination::open(root.path())?;
    let (sname, _staging) = dest.create_staging()?;
    let stage_mode = fs::symlink_metadata(root.path().join(&sname))?
        .permissions()
        .mode()
        & 0o7777;
    assert_eq!(stage_mode, expected_mode(0o700));
    assert_eq!(stage_mode & 0o077, 0);
    assert_eq!(
        dest.publish_staging_as_folder(&sname, "bundle.zip")?,
        "bundle"
    );
    let published_mode = fs::symlink_metadata(root.path().join("bundle"))?
        .permissions()
        .mode()
        & 0o7777;
    assert_eq!(published_mode, expected_mode(0o777));

    // Inside a setgid destination directory, staging stays private and publishing preserves S_ISGID.
    let sgid_root = tempfile::tempdir()?;
    let sgid_dir = sgid_root.path().join("shared");
    fs::create_dir(&sgid_dir)?;
    fs::set_permissions(&sgid_dir, fs::Permissions::from_mode(0o2755))?;
    assert_eq!(
        fs::symlink_metadata(&sgid_dir)?.permissions().mode() & 0o2000,
        0o2000
    );
    let sgid_dest = ExtractionDestination::open(&sgid_dir)?;
    let (sgid_stage, _staging) = sgid_dest.create_staging()?;
    let sgid_stage_mode = fs::symlink_metadata(sgid_dir.join(&sgid_stage))?
        .permissions()
        .mode()
        & 0o7777;
    assert_eq!(sgid_stage_mode & 0o077, 0);
    assert_eq!(sgid_stage_mode, expected_mode(0o700) | 0o2000);
    assert_eq!(
        sgid_dest.publish_staging_as_folder(&sgid_stage, "bundle.zip")?,
        "bundle"
    );
    let sgid_published_mode = fs::symlink_metadata(sgid_dir.join("bundle"))?
        .permissions()
        .mode()
        & 0o7777;
    assert_eq!(sgid_published_mode, expected_mode(0o777) | 0o2000);

    // If pre-publish stat fails, identity is unknown so chmod_fd fails closed (skipped).
    let unverified_root = tempfile::tempdir()?;
    let unverified_dest = ExtractionDestination::open(unverified_root.path())?;
    let (unverified_stage, _staging) = unverified_dest.create_staging()?;
    let _q = FsQuirks::install(
        unverified_root.path(),
        Quirks {
            fail: vec![(Op::Stat, ".strata-extraction-*", 0, rustix::io::Errno::IO)],
            ..Quirks::ext4()
        },
    );
    assert_eq!(
        unverified_dest.publish_staging_as_folder(&unverified_stage, "bundle.zip")?,
        "bundle"
    );
    let unverified_mode = fs::symlink_metadata(unverified_root.path().join("bundle"))?
        .permissions()
        .mode()
        & 0o7777;
    assert_eq!(unverified_mode, expected_mode(0o700));

    // A default ACL decides the mode of a new folder, which the umask alone would get wrong.
    let acl_root = tempfile::tempdir()?;
    let acl_dest = ExtractionDestination::open(acl_root.path())?;
    let (acl_stage, _staging) = acl_dest.create_staging()?;
    let _q = FsQuirks::install(
        acl_root.path(),
        Quirks {
            reported_mode: Some((".strata-extraction-*", 0o770)),
            ..Quirks::ext4()
        },
    );
    assert_eq!(
        acl_dest.publish_staging_as_folder(&acl_stage, "bundle.zip")?,
        "bundle"
    );
    let acl_bundle = acl_root.path().join("bundle");
    assert_eq!(
        fs::symlink_metadata(&acl_bundle)?.permissions().mode() & 0o7777,
        0o770
    );
    assert!(fs::read_dir(&acl_bundle)?.next().is_none());

    enum Swap {
        PrivateDir,
        PermissiveDir,
        Symlink,
    }
    for (hook_op, swap) in [
        (Op::OpenAt, Swap::PrivateDir),
        (Op::OpenAt, Swap::Symlink),
        (Op::Stat, Swap::PermissiveDir),
        (Op::Stat, Swap::Symlink),
    ] {
        let dir = tempfile::tempdir()?;
        let outside = tempfile::tempdir()?;
        fs::write(outside.path().join("secret.txt"), b"outside")?;
        let swapped_path = Arc::new(Mutex::new(None));
        let swapped_inode = Arc::new(Mutex::new(None));
        let dir_path = dir.path().to_path_buf();
        let outside_path = outside.path().to_path_buf();
        let path_slot = Arc::clone(&swapped_path);
        let inode_slot = Arc::clone(&swapped_inode);
        let _q = FsQuirks::install(
            dir.path(),
            Quirks {
                before: vec![(
                    hook_op,
                    ".strata-extraction-*",
                    0,
                    Box::new(move || {
                        let stage = find_staging_entry(&dir_path);
                        let parked = dir_path.join("parked");
                        fs::rename(&stage, &parked).expect("park");
                        match swap {
                            Swap::PrivateDir => {
                                fs::create_dir(&stage).expect("replace dir");
                                fs::set_permissions(&stage, fs::Permissions::from_mode(0o700))
                                    .expect("chmod 0700");
                            }
                            Swap::PermissiveDir => {
                                fs::create_dir(&stage).expect("replace dir");
                                fs::set_permissions(&stage, fs::Permissions::from_mode(0o755))
                                    .expect("chmod 0755");
                            }
                            Swap::Symlink => symlink(&outside_path, &stage).expect("symlink"),
                        }
                        let meta = fs::symlink_metadata(&stage).expect("meta");
                        *path_slot.lock().expect("lock") = Some(stage);
                        *inode_slot.lock().expect("lock") = Some(meta.ino());
                    }),
                )],
                ..Quirks::ext4()
            },
        );
        let ed = ExtractionDestination::open(dir.path())?;
        assert!(ed.create_staging().is_err(), "swap must be rejected");
        let stage = swapped_path
            .lock()
            .expect("lock")
            .clone()
            .expect("racer ran");
        let expected_ino = swapped_inode.lock().expect("lock").expect("inode");
        assert_eq!(fs::symlink_metadata(&stage)?.ino(), expected_ino);
        assert_eq!(fs::read(outside.path().join("secret.txt"))?, b"outside");
    }

    // 3. Transient open failure cleans up our unchanged staging directory.
    let fail_root = tempfile::tempdir()?;
    let _q = FsQuirks::install(
        fail_root.path(),
        Quirks {
            fail: vec![(
                Op::OpenAt,
                ".strata-extraction-*",
                0,
                rustix::io::Errno::ACCESS,
            )],
            ..Quirks::ext4()
        },
    );
    let fail_dest = ExtractionDestination::open(fail_root.path())?;
    assert!(fail_dest.create_staging().is_err());
    assert!(fail_root.path().read_dir()?.next().is_none());

    // sshfs shows the remote login as the owner, whoever the local user is.
    let remote_owner = rustix::process::geteuid().as_raw().wrapping_add(1);
    for (quirks, accepted) in [(Quirks::sshfs(), true), (Quirks::ext4(), false)] {
        let owner_root = tempfile::tempdir()?;
        let _q = FsQuirks::install(
            owner_root.path(),
            Quirks {
                reported_owner: Some((".strata-extraction-*", remote_owner)),
                ..quirks
            },
        );
        let owner_dest = ExtractionDestination::open(owner_root.path())?;
        assert_eq!(owner_dest.create_staging().is_ok(), accepted);
    }
    Ok(())
}
