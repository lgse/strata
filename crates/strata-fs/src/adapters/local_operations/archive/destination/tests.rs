// SPDX-License-Identifier: MIT

use std::{
    error::Error,
    ffi::{OsStr, OsString},
    fs,
    io::Write,
    os::unix::{
        ffi::OsStringExt,
        fs::{MetadataExt, symlink},
    },
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use super::{
    super::fixtures::names, ExtractNameResolver, ExtractionDestination, FUSE_SUPER_MAGIC,
    MemberMetadata, archive_stem, sanitized_archive_path,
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
    ] {
        assert!(sanitized_archive_path(bad).is_err(), "accepted {bad:?}");
    }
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
