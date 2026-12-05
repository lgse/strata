// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn set_aside_names_stranded_item_and_probe_learns_mount_quirks() -> Result<(), Box<dyn Error>> {
    let r = tempfile::tempdir()?;
    let item = r.path().join("target");
    fs::write(&item, b"original")?;
    let expected = identity(&item);
    let (moved, stranger) = (r.path().join("moved"), item.clone());
    let racer: Racer = Box::new(move || {
        fs::rename(&stranger, &moved).expect("ok");
        fs::write(&stranger, b"stranger").expect("ok");
    });
    let _s = FsQuirks::install(
        r.path(),
        q_before(Quirks::default(), Op::Rename, "target", 0, racer),
    );
    let p = open_local_parent_directory(r.path())?;
    let res = set_aside(fs(), Entry::new(&p, OsStr::new("target")), expected, None).map(drop);
    let left = names(r.path())?;
    let [hidden, _] = &left[..] else {
        panic!("{left:?}");
    };
    assert!(
        hidden.starts_with(HiddenName::Originals.prefix())
            && fs::read(r.path().join("moved"))? == b"original"
    );
    assert_eq!(fs::read(r.path().join(hidden).join("target"))?, b"stranger");
    let temporary = Path::new(hidden).join("target").into_os_string();
    assert_eq!(
        res,
        Err(RenameFailure::Stranded {
            temporary,
            error: PlaceError::Unconfirmed
        })
    );

    use Feasibility::{No, Yes};
    use InodeNumbers::{Kept, Renewed};
    let p = |nr, hl, rof, oe, lkn| Probed {
        no_replace: nr,
        hard_links: hl,
        rename_over_file: rof,
        rename_over_empty_directory: oe,
        links_keep_numbers: lkn,
    };
    let cases: [(Preset, Probed, Feasibility, Feasibility, InodeNumbers); 4] = [
        (
            Quirks::default,
            p(Some(true), Some(true), None, Some(true), true),
            Yes,
            Yes,
            Kept,
        ),
        (
            Quirks::vboxsf,
            p(Some(false), Some(false), Some(true), Some(false), false),
            Yes,
            Yes,
            Renewed,
        ),
        (
            Quirks::without_placement,
            p(Some(false), None, None, Some(false), false),
            No,
            No,
            Kept,
        ),
        (
            Quirks::sshfs,
            p(Some(false), Some(false), Some(true), Some(true), false),
            Yes,
            Yes,
            Renewed,
        ),
    ];
    for (preset, expected, files, folders, numbers) in cases {
        let mk = || match preset() {
            q if q.mount_type.is_none() => q.on_ext4(),
            q => q,
        };
        let r = tempfile::tempdir()?;
        let parent = open_local_parent_directory(r.path())?;
        {
            let _s = FsQuirks::install(r.path(), mk());
            assert_eq!(probe(fs(), parent.as_fd(), true, true, true), Ok(expected));
        }
        let _s = FsQuirks::install(r.path(), mk());
        assert_eq!(
            [false, true].map(|f| can_set_aside(fs(), parent.as_fd(), f)),
            [Ok(files), Ok(folders)]
        );
        links_hold(fs(), parent.as_fd());
        assert!(
            known_mount(fs(), parent.as_fd()).1.identity.numbers == numbers
                && names(r.path())?.is_empty()
        );
    }

    let r = tempfile::tempdir()?;
    let parent = open_local_parent_directory(r.path())?;
    let dir = r.path().to_path_buf();
    let hook: Racer = Box::new(move || {
        for n in names(&dir).expect("ok") {
            fs::write(dir.join("theirs"), b"theirs").expect("ok");
            fs::rename(dir.join("theirs"), dir.join(n)).expect("ok");
        }
    });
    let _s = FsQuirks::install(
        r.path(),
        q_before(Quirks::sshfs(), Op::Stat, ".strata-probe-*", 1, hook),
    );
    assert_eq!(
        probe(fs(), parent.as_fd(), true, true, false)?.hard_links,
        Some(false)
    );
    let left = names(r.path())?;
    assert!(
        left.len() == 2
            && left
                .iter()
                .all(|n| fs::read(r.path().join(n)).unwrap_or_default() == b"theirs")
    );
    Ok(())
}

#[test]
fn probe_refreshes_identity_after_renumbered_rename() -> Result<(), Box<dyn Error>> {
    // 1. Renaming the probe file renumbers its inode: probe_links must still
    //    recognize working hard links and remove_probe_file must clean up.
    let r = tempfile::tempdir()?;
    let parent = open_local_parent_directory(r.path())?;
    let dir_rename = r.path().to_path_buf();
    let dir_link = r.path().to_path_buf();
    let q = q_after(
        Quirks::cifs_noserverino(),
        Op::Rename,
        ".strata-probe-*",
        0,
        Box::new(move || {
            for n in names(&dir_rename).expect("ok") {
                fs_quirks::renumbered(&dir_rename.join(n));
            }
        }),
    );
    let q = q_after(
        q,
        Op::Link,
        ".strata-probe-*",
        0,
        Box::new(move || {
            for n in names(&dir_link).expect("ok") {
                fs_quirks::renumbered(&dir_link.join(n));
            }
        }),
    );
    let _s = FsQuirks::install(r.path(), q);
    let probed = probe(fs(), parent.as_fd(), true, true, false)?;
    assert_eq!(probed.no_replace, Some(true));
    assert_eq!(probed.hard_links, Some(true));
    assert!(probed.links_keep_numbers);
    assert!(
        names(r.path())?.is_empty(),
        "probe file leaked after renumbered rename: {:?}",
        names(r.path())?
    );

    // 2. Renaming the probe folder in probe_folders renumbers its inode:
    //    probe_folders must still remove the renamed placeholder folder.
    let r = tempfile::tempdir()?;
    let parent = open_local_parent_directory(r.path())?;
    let dir = r.path().to_path_buf();
    let q = q_after(
        Quirks::cifs_noserverino(),
        Op::Rename,
        ".strata-probe-*",
        0,
        Box::new(move || {
            for n in names(&dir).expect("ok") {
                fs_quirks::renumbered(&dir.join(n));
            }
        }),
    );
    let _s = FsQuirks::install(r.path(), q);
    let probed = probe(fs(), parent.as_fd(), false, false, true)?;
    assert_eq!(probed.rename_over_empty_directory, Some(true));
    assert!(
        names(r.path())?.is_empty(),
        "probe folder leaked after renumbered rename: {:?}",
        names(r.path())?
    );
    Ok(())
}

#[test]
fn probe_cleans_up_after_stat_failure() -> Result<(), Box<dyn Error>> {
    // 1. Failing Op::Stat during probe(false, true, false) hits create_probe_file
    //    (if it stats by path) or probe_links's stat(linked, true); neither may leak.
    let r = tempfile::tempdir()?;
    let parent = open_local_parent_directory(r.path())?;
    let _s = FsQuirks::install(
        r.path(),
        q_fail(Quirks::ext4(), Op::Stat, ".strata-probe-*", 0, Errno::IO),
    );
    let _ = probe(fs(), parent.as_fd(), false, true, false);
    assert!(
        names(r.path())?.is_empty(),
        "probe file leaked on Op::Stat failure: {:?}",
        names(r.path())?
    );

    // 2. Failing Op::StatFd right after create_exclusive must clean up the probe file.
    let r = tempfile::tempdir()?;
    let parent = open_local_parent_directory(r.path())?;
    let _s = FsQuirks::install(
        r.path(),
        q_fail(Quirks::ext4(), Op::StatFd, ".strata-probe-*", 0, Errno::IO),
    );
    let _ = probe(fs(), parent.as_fd(), false, false, false);
    assert!(
        names(r.path())?.is_empty(),
        "probe file leaked on Op::StatFd failure: {:?}",
        names(r.path())?
    );

    // 3. Failing Op::Stat right after probe_folders's mkdir must not leak the probe folder.
    let r = tempfile::tempdir()?;
    let parent = open_local_parent_directory(r.path())?;
    let _s = FsQuirks::install(
        r.path(),
        q_fail(Quirks::ext4(), Op::Stat, ".strata-probe-*", 1, Errno::IO),
    );
    let _ = probe(fs(), parent.as_fd(), false, false, true);
    assert!(
        names(r.path())?.is_empty(),
        "probe folder leaked on Op::Stat failure: {:?}",
        names(r.path())?
    );
    Ok(())
}

#[test]
fn can_set_aside_matches_place_on_sftp_without_posix_rename_rclone_and_ntfs_3g()
-> Result<(), Box<dyn Error>> {
    // 1. SFTP without posix-rename@openssh.com: renaming over an existing file returns EPERM.
    //    can_set_aside must not promise Yes if place returns Unsupported for regular files.
    let r = tempfile::tempdir()?;
    let q = q_fail(
        q_fail(
            Quirks::sshfs(),
            Op::Rename,
            ".strata-probe-*",
            1,
            Errno::PERM,
        ),
        Op::Rename,
        "target",
        1,
        Errno::PERM,
    );
    let _s = FsQuirks::install(r.path(), q);
    let parent = open_local_parent_directory(r.path())?;
    let feasibility = can_set_aside(fs(), parent.as_fd(), false).expect("ok");
    assert_eq!(feasibility, Feasibility::No);
    make(&r.path().join("source"), false);
    let orig = identity(&r.path().join("source"));
    let placed = place_in(r.path(), "source", "target", Some(orig));
    assert_eq!(placed, Err(PlaceError::Unsupported));

    // 2. rclone: renames_folders_in_steps falls back to after_check, so Yes matches place.
    for folder in [false, true] {
        let r = tempfile::tempdir()?;
        let _s = FsQuirks::install(r.path(), Quirks::rclone());
        let parent = open_local_parent_directory(r.path())?;
        let feasibility = can_set_aside(fs(), parent.as_fd(), folder).expect("ok");
        assert_eq!(feasibility, Feasibility::Yes);
        make(&r.path().join("source"), folder);
        let orig = identity(&r.path().join("source"));
        let placed = place_in(r.path(), "source", "target", Some(orig));
        assert!(placed.is_ok(), "rclone folder={folder}: {placed:?}");
    }

    // 3. Default ntfs-3g supports NOREPLACE and hard links, so Yes matches place even for long names.
    let long = "x".repeat(237);
    for folder in [false, true] {
        let r = tempfile::tempdir()?;
        let _s = FsQuirks::install(r.path(), Quirks::ntfs_3g());
        let parent = open_local_parent_directory(r.path())?;
        let feasibility = can_set_aside(fs(), parent.as_fd(), folder).expect("ok");
        assert_eq!(feasibility, Feasibility::Yes);
        make(&r.path().join("source"), folder);
        let orig = identity(&r.path().join("source"));
        let placed = place_in(r.path(), "source", &long, Some(orig));
        assert!(placed.is_ok(), "ntfs_3g folder={folder}: {placed:?}");
    }
    Ok(())
}
