// SPDX-License-Identifier: MIT

use super::*;
use crate::services::{PlaceEntryRequest, TypedPath};

fn place(source: &Path, dir: bool, typed: &str, new_item: bool) -> OperationEvent {
    let _guard = ASYNC_MAIN_CONTEXT_DEFAULT.lock();
    let ctx = glib::MainContext::default();
    let _owner = ctx.acquire().expect("ok");
    let events = Rc::new(RefCell::new(Vec::new()));
    let rec = events.clone();
    let entry = if dir {
        directory_entry(source)
    } else {
        file_entry(source)
    };
    let req = PlaceEntryRequest {
        id: OperationRequestId(1),
        entry,
        path: TypedPath::parse(typed, dir, true).expect("ok"),
        new_item,
    };
    let _load = LocalOperationProvider.place_entry(req, Rc::new(move |e| rec.borrow_mut().push(e)));
    let dl = Instant::now() + Duration::from_secs(5);
    while events.borrow().is_empty() {
        assert!(Instant::now() < dl);
        ctx.iteration(false);
        thread::sleep(Duration::from_millis(1));
    }
    events.take().remove(0)
}

fn fixture(dir: bool, contents: &[u8]) -> Result<(tempfile::TempDir, PathBuf), Box<dyn Error>> {
    let r = tempfile::tempdir()?;
    fs::create_dir(r.path().join("kept"))?;
    fs::write(r.path().join("kept/other"), "keep")?;
    fs::write(r.path().join("file"), "keep")?;
    std::os::unix::fs::symlink(r.path().join("kept"), r.path().join("link"))?;
    let src = r.path().join(if dir { "new folder" } else { "new file" });
    if dir {
        fs::create_dir(&src)?;
    } else {
        fs::write(&src, contents)?;
    }
    Ok((r, src))
}

#[test]
fn place_entry_paths_refusals_and_rollback() -> Result<(), Box<dyn Error>> {
    for (dir, contents, new_item, typed, created) in [
        (false, &b""[..], true, "new file/", &["new file"][..]),
        (
            false,
            b"draft",
            false,
            "notes/today.txt",
            &["notes", "notes/today.txt"],
        ),
        (true, b"", false, "kept/moved", &["kept/moved"]),
    ] {
        let (r, src) = fixture(dir, contents)?;
        let ev = place(&src, dir, typed, new_item);
        let exp: Vec<_> = created
            .iter()
            .map(|p| Location::local(r.path().join(p)))
            .collect();
        assert!(matches!(&ev, OperationEvent::EntryPlaced { placed, .. } if *placed == exp));
        let placed = r.path().join(created[created.len() - 1]);
        assert!(placed.is_dir() == (dir || typed.ends_with('/')));
    }

    let (r, _) = fixture(false, b"")?;
    fs::create_dir(r.path().join("inner"))?;
    let (src, src2) = (
        r.path().join("inner/draft.txt"),
        r.path().join("inner/other"),
    );
    fs::write(&src, "draft")?;
    fs::write(&src2, "draft")?;
    assert!(matches!(
        place(&src, false, "../made/moved.txt", false),
        OperationEvent::EntryPlaced { .. }
    ));
    assert!(fs::read(r.path().join("made/moved.txt"))? == b"draft" && !src.exists());
    assert!(
        matches!(place(&src2, false, "../kept/other", false), OperationEvent::Failed { message, .. } if message.contains("already exists"))
    );
    assert_eq!(fs::read(r.path().join("kept/other"))?, b"keep");

    for (typed, contents, new_item, needle) in [
        ("file/today.txt", &b""[..], true, "is not a folder"),
        ("link/today.txt", b"", true, "is not a folder"),
        ("kept/other", b"", true, "already exists"),
        ("made/deeper/docs/", b"typed", true, "changed"),
        ("made/docs/", b"", false, "can’t become a folder"),
    ] {
        let (r, src) = fixture(false, contents)?;
        let before = names(r.path())?;
        assert!(
            matches!(place(&src, false, typed, new_item), OperationEvent::Failed { message, .. } if message.contains(needle))
        );
        assert!(names(r.path())? == before && fs::read(&src)? == contents);
    }

    let (r, src) = fixture(false, b"")?;
    let before = names(r.path())?;
    let _q = FsQuirks::install(
        r.path(),
        Quirks {
            fail: vec![(fs_quirks::Op::Mkdir, "new file", 0, rustix::io::Errno::IO)],
            ..Quirks::default()
        },
    );
    assert!(matches!(
        place(&src, false, "new file/", true),
        OperationEvent::Failed { .. }
    ));
    assert!(names(r.path())? == before && src.is_file());
    Ok(())
}

fn assert_placed(ev: &OperationEvent, root: &Path, expected: &[&str], context: &str) {
    let exp: Vec<_> = expected
        .iter()
        .map(|p| Location::local(root.join(p)))
        .collect();
    assert!(
        matches!(ev, OperationEvent::EntryPlaced { placed, .. } if *placed == exp),
        "{context}: expected {exp:?}, got {ev:?}"
    );
}

fn assert_revalidated_before_mkdir(calls: &[fs_quirks::Call], from: &str, to: &str) {
    let unlink = calls
        .iter()
        .position(|c| c.op == fs_quirks::Op::Unlink && c.names == [OsStr::new(from)])
        .expect("unlink of source");
    let mkdir = calls
        .iter()
        .position(|c| c.op == fs_quirks::Op::Mkdir && c.names == [OsStr::new(to)])
        .expect("mkdir of target");
    assert!(
        calls[unlink + 1..mkdir]
            .iter()
            .any(|c| c.op == fs_quirks::Op::Stat && c.forced && c.names == [OsStr::new(to)]),
        "expected forced stat of {to} between unlink and mkdir: {calls:?}"
    );
}

fn check_case_alias_mount(label: &str, quirks: Preset) -> Result<(), Box<dyn Error>> {
    // Direct same-folder case-alias: "foo" -> "Foo/"
    let r = tempfile::tempdir()?;
    let q = FsQuirks::install(r.path(), quirks());
    let src = r.path().join("foo");
    fs::write(&src, b"")?;
    assert_placed(&place(&src, false, "Foo/", true), r.path(), &["Foo"], label);
    assert_eq!(names(r.path())?, ["Foo"], "{label}");
    assert!(r.path().join("Foo").is_dir(), "{label}");
    if label == "cifs-stale" {
        assert_revalidated_before_mkdir(&q.calls(), "foo", "Foo");
    }

    // Same directory reached via "..": "foo" -> "../sub/Foo/"
    let r = tempfile::tempdir()?;
    let _q = FsQuirks::install(r.path(), quirks());
    let sub = r.path().join("sub");
    fs::create_dir(&sub)?;
    let src = sub.join("foo");
    fs::write(&src, b"")?;
    assert_placed(
        &place(&src, false, "../sub/Foo/", true),
        &sub,
        &["Foo"],
        label,
    );
    assert_eq!(names(&sub)?, ["Foo"], "{label} via ..");
    assert!(sub.join("Foo").is_dir(), "{label} via ..");

    // Modified non-empty source refuses with "changed" without touching it.
    let r = tempfile::tempdir()?;
    let _q = FsQuirks::install(r.path(), quirks());
    let src = r.path().join("foo");
    fs::write(&src, b"typed")?;
    let ev = place(&src, false, "Foo/", true);
    assert!(
        matches!(&ev, OperationEvent::Failed { message, .. } if message.contains("changed")),
        "{label} non-empty: unexpected event {ev:?}"
    );
    assert_eq!(names(r.path())?, ["foo"], "{label} non-empty");
    assert_eq!(fs::read(&src)?, b"typed", "{label} non-empty");

    // Failed mkdir restores the removed empty source file.
    let r = tempfile::tempdir()?;
    let mut failing = quirks();
    failing
        .fail
        .push((fs_quirks::Op::Mkdir, "Foo", 0, rustix::io::Errno::IO));
    let _q = FsQuirks::install(r.path(), failing);
    let src = r.path().join("foo");
    fs::write(&src, b"")?;
    let ev = place(&src, false, "Foo/", true);
    assert!(
        matches!(&ev, OperationEvent::Failed { .. }),
        "{label} mkdir failure: unexpected event {ev:?}"
    );
    assert_eq!(names(r.path())?, ["foo"], "{label} mkdir failure");
    assert!(src.is_file(), "{label} mkdir failure");
    Ok(())
}

#[test]
fn place_entry_case_insensitive_into_folder_replaces_own_alias() -> Result<(), Box<dyn Error>> {
    let mounts: [(&str, Preset); 5] = [
        ("ext4-casefolded", || Quirks {
            case_insensitive: true,
            ..Quirks::ext4()
        }),
        ("vfat", Quirks::vfat),
        ("cifs-stale", || Quirks {
            stale_aliases: true,
            ..Quirks::cifs()
        }),
        ("ext4-casefolded-alias-inodes", || Quirks {
            case_insensitive: true,
            alias_inodes: true,
            ..Quirks::ext4()
        }),
        ("vfat-alias-inodes", || Quirks {
            alias_inodes: true,
            ..Quirks::vfat()
        }),
    ];
    for (label, quirks) in mounts {
        check_case_alias_mount(label, quirks)?;
    }

    // Separate folder with case-variant name and directory case-only placement both succeed.
    let r = tempfile::tempdir()?;
    let _q = FsQuirks::install(r.path(), Quirks::vfat());
    let src = r.path().join("foo");
    fs::write(&src, b"")?;
    assert_placed(
        &place(&src, false, "nested/Foo/", true),
        r.path(),
        &["nested", "nested/Foo"],
        "nested",
    );
    assert!(r.path().join("nested/Foo").is_dir() && !src.exists());

    let dir_src = r.path().join("bar");
    fs::create_dir(&dir_src)?;
    assert_placed(
        &place(&dir_src, true, "Bar/", false),
        r.path(),
        &["Bar"],
        "dir",
    );
    assert!(r.path().join("Bar").is_dir() && !r.path().join("bar").exists());

    // On a case-sensitive mount, an existing distinct "Foo" is NOT an alias of "foo".
    let r = tempfile::tempdir()?;
    let _q = FsQuirks::install(r.path(), Quirks::ext4());
    let src = r.path().join("foo");
    fs::write(&src, b"")?;
    fs::write(r.path().join("Foo"), b"keep")?;
    let ev = place(&src, false, "Foo/", true);
    assert!(matches!(
        &ev,
        OperationEvent::Failed { message, .. } if message.contains("already exists")
    ));
    assert!(src.is_file());
    assert_eq!(fs::read(r.path().join("Foo"))?, b"keep");
    Ok(())
}

#[test]
fn place_entry_unlisted_source_alias_and_hardlink_collisions() -> Result<(), Box<dyn Error>> {
    // Unlisted source spelling ("foo" for on-disk "Foo") under alias_inodes and nlink >= 2.
    for (alias_inodes, hardlink) in [(true, false), (false, true)] {
        for expected_name in ["Foo", "FOO"] {
            let r = tempfile::tempdir()?;
            let _q = FsQuirks::install(
                r.path(),
                Quirks {
                    case_insensitive: true,
                    alias_inodes,
                    ..Quirks::ext4()
                },
            );
            fs::write(r.path().join("Foo"), b"")?;
            if hardlink {
                fs::hard_link(r.path().join("Foo"), r.path().join("other"))?;
            }
            let typed = format!("{expected_name}/");
            let label = format!("alias_inodes={alias_inodes} hardlink={hardlink} -> {typed}");
            assert_placed(
                &place(&r.path().join("foo"), false, &typed, true),
                r.path(),
                &[expected_name],
                &label,
            );
            assert!(r.path().join(expected_name).is_dir(), "{label}");
            if hardlink {
                assert!(r.path().join("other").is_file(), "{label}");
            }
        }
    }

    // Distinct same-directory hard links still collide and leave source untouched.
    for (case_insensitive, link_name, typed, kept) in [
        (true, "bar", "Bar/", ["bar", "foo"]),
        (false, "Foo", "Foo/", ["Foo", "foo"]),
    ] {
        let r = tempfile::tempdir()?;
        let _q = FsQuirks::install(
            r.path(),
            Quirks {
                case_insensitive,
                ..Quirks::ext4()
            },
        );
        let src = r.path().join("foo");
        fs::write(&src, b"")?;
        fs::hard_link(&src, r.path().join(link_name))?;
        let ev = place(&src, false, typed, true);
        assert!(matches!(
            &ev,
            OperationEvent::Failed { message, .. } if message.contains("already exists")
        ));
        assert_eq!(names(r.path())?, kept);
        assert!(src.is_file() && r.path().join(link_name).is_file());
    }
    Ok(())
}

#[test]
fn place_entry_reports_non_contiguous_created_folders_and_preserves_external_on_rollback()
-> Result<(), Box<dyn Error>> {
    let cases: [(&str, &[u8], bool, &[&str]); 3] = [
        ("a/b/moved.txt", b"draft", false, &["a", "a/b/moved.txt"]),
        (
            "a/b/c/moved.txt",
            b"draft",
            false,
            &["a", "a/b/c", "a/b/c/moved.txt"],
        ),
        ("a/b/docs/", b"", true, &["a", "a/b/docs"]),
    ];
    for (typed, contents, new_item, expected) in cases {
        let r = tempfile::tempdir()?;
        let src = r.path().join("draft.txt");
        fs::write(&src, contents)?;
        let raced_b = r.path().join("a/b");
        let _q = FsQuirks::install(
            r.path(),
            Quirks {
                after: vec![(
                    fs_quirks::Op::Mkdir,
                    "a",
                    0,
                    Box::new(move || fs::create_dir(&raced_b).expect("raced mkdir a/b")),
                )],
                ..Quirks::default()
            },
        );
        assert_placed(
            &place(&src, false, typed, new_item),
            r.path(),
            expected,
            typed,
        );
        let final_path = r.path().join(expected[expected.len() - 1]);
        assert!(!src.exists());
        if typed.ends_with('/') {
            assert!(final_path.is_dir());
        } else {
            assert_eq!(fs::read(&final_path)?, contents);
        }
    }

    // Rollback removes folders we made ("a/b/c") without deleting externally created "a/b".
    let r = tempfile::tempdir()?;
    let src = r.path().join("draft.txt");
    fs::write(&src, b"draft")?;
    let raced_b = r.path().join("a/b");
    let _q = FsQuirks::install(
        r.path(),
        Quirks {
            after: vec![(
                fs_quirks::Op::Mkdir,
                "a",
                0,
                Box::new(move || {
                    fs::create_dir(&raced_b).expect("raced mkdir a/b");
                    fs::write(raced_b.join("external.txt"), b"keep").expect("external file");
                }),
            )],
            fail: vec![(fs_quirks::Op::Rename, "moved.txt", 0, rustix::io::Errno::IO)],
            ..Quirks::default()
        },
    );
    let ev = place(&src, false, "a/b/c/moved.txt", false);
    assert!(matches!(&ev, OperationEvent::Failed { .. }));
    assert!(!r.path().join("a/b/c").exists());
    assert_eq!(fs::read(r.path().join("a/b/external.txt"))?, b"keep");
    assert_eq!(fs::read(&src)?, b"draft");
    Ok(())
}
