// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn permanent_delete_symlinks_and_retargeted_aliases() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let root = tempfile::tempdir()?;
    let outside = root.path().join("outside");
    fs::create_dir(&outside)?;
    fs::write(outside.join("sentinel"), b"keep")?;

    let (decoy, tree) = (root.path().join("decoy"), root.path().join("tree"));
    std::os::unix::fs::symlink(&outside, &decoy)?;
    fs::create_dir_all(tree.join("sub"))?;
    std::os::unix::fs::symlink(&outside, tree.join("sub/decoy"))?;
    let ev = delete_and_wait(vec![directory_entry(&decoy), directory_entry(&tree)], true);
    assert!(
        matches!(ev.last(), Some(OperationEvent::Deleted { .. }))
            && !decoy.is_symlink()
            && !tree.exists()
            && outside.join("sentinel").exists()
    );

    let (actual, alias) = (root.path().join("actual"), root.path().join("alias"));
    fs::create_dir_all(actual.join("tree/sub"))?;
    fs::write(actual.join("target"), b"rm")?;
    fs::write(actual.join("keep"), b"keep")?;
    std::os::unix::fs::symlink("actual", &alias)?;
    std::os::unix::fs::symlink(".", actual.join("self"))?;
    delete_and_wait(vec![file_entry(&alias.join("target"))], true);
    assert!(!actual.join("target").exists() && alias.is_symlink());
    perm_del(alias.join("self"), None)?;
    assert!(!actual.join("self").is_symlink() && actual.join("keep").exists());

    let parent = open_local_parent_directory(&alias)?;
    let ctx = glib::MainContext::default();
    let expected = ctx.block_on(local_file_identity(&gio::File::for_path(
        alias.join("keep"),
    )))?;
    fs::create_dir(outside.join("tree"))?;
    fs::write(outside.join("tree/s"), b"keep")?;
    fs::write(outside.join("keep"), b"keep")?;
    std::os::unix::fs::symlink(&outside, root.path().join("rep"))?;
    fs::rename(root.path().join("rep"), &alias)?;
    ctx.block_on(permanently_delete_local(
        parent,
        "tree".into(),
        None,
        gio::Cancellable::new(),
    ))?;
    assert!(!actual.join("tree").exists() && outside.join("tree/s").exists());
    let err = perm_del(alias.join("keep"), expected).expect_err("err");
    assert!(
        err.to_string().contains("changed")
            && actual.join("keep").exists()
            && outside.join("keep").exists()
    );
    Ok(())
}

#[test]
fn a_removal_by_a_recorded_identity_follows_the_mounts_rule() -> Result<(), Box<dyn Error>> {
    #[derive(Clone, Copy)]
    enum Since {
        Evicted,
        Replaced,
        ReplacedAlike,
        NoServerIno,
    }
    use Since::*;
    let _serial = serial()?;
    let samba = || Quirks {
        births: Births::MadeUp,
        ..Quirks::cifs()
    };
    let hour = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)?
        .as_secs()
        - 3600;
    for (preset, since, perm, removed) in [
        (Quirks::vfat as Preset, Evicted, true, true),
        (Quirks::vfat, Evicted, false, true),
        (Quirks::vfat, Replaced, true, false),
        (Quirks::ext4, Evicted, true, false),
        (samba, ReplacedAlike, true, false),
        (samba, NoServerIno, false, false),
    ] {
        let root = tempfile::tempdir()?;
        let (p, theirs) = (root.path().join("item"), root.path().join("theirs"));
        fs::write(&p, b"recorded")?;
        fs::write(&theirs, b"theirs")?;
        set_times(&p, hour, 0)?;
        set_times(&theirs, hour, 0)?;
        let _s = FsQuirks::install(root.path(), preset());
        let exp = glib::MainContext::default()
            .block_on(local_file_identity(&gio::File::for_path(&p)))?
            .expect("ok");
        match since {
            Evicted => assert!(fs_quirks::evict(&p)),
            Replaced => {
                wait_for_a_later_birth_time(&root.path().join("probe"), &fs::metadata(&p)?);
                fs::remove_file(&p)?;
                fs::write(&p, b"theirs")?;
                fs_quirks::recreated(&p);
            }
            ReplacedAlike => fs::rename(&theirs, &p)?,
            NoServerIno => {
                assert!(fs_quirks::autodisable_serverino(&p));
                fs::rename(&theirs, &p)?;
            }
        }
        let gone = if perm {
            let r = perm_del(p.clone(), Some(exp));
            if let Err(e) = &r {
                assert!(e.to_string().contains("changed"));
            }
            r.is_ok()
        } else {
            let parent = open_local_parent_directory(root.path())?;
            thread::scope(|s| {
                s.spawn(|| {
                    super::super::super::placement::remove_if_unchanged(
                        super::super::super::fs_ops::fs(),
                        super::super::super::fs_ops::Entry::new(&parent, OsStr::new("item")),
                        exp.identity,
                        exp.attributes,
                        rustix::fs::AtFlags::empty(),
                    )
                })
                .join()
            })
            .expect("ok")
        };
        assert_eq!((gone, p.exists()), (removed, !removed));
    }
    Ok(())
}

#[test]
fn removal_rejects_made_up_birth_same_size_or_no_birth_and_exfat_swapped_folder()
-> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let hour = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)?
        .as_secs()
        - 3600;

    // 1. CIFS without serverino + Births::MadeUp: replacing a file with a same-size,
    //    same-mtime file with a later ctime while retaining cached (inode, birth) must
    //    fail permanent deletion (Recorded::of must keep ctime).
    {
        let root = tempfile::tempdir()?;
        let (p, theirs, probe) = (
            root.path().join("item"),
            root.path().join("theirs"),
            root.path().join("probe"),
        );
        fs::write(&p, b"recorded")?;
        set_times(&p, hour, 0)?;
        let before = fs::metadata(&p)?;
        let _s = FsQuirks::install(
            root.path(),
            Quirks {
                births: Births::MadeUp,
                ..Quirks::cifs()
            },
        );
        let exp = glib::MainContext::default()
            .block_on(local_file_identity(&gio::File::for_path(&p)))?
            .expect("recorded");
        assert!(fs_quirks::autodisable_serverino(&p));
        super::super::moves::wait_later_ctime(&probe, &before);
        fs::write(&theirs, b"replaced")?;
        set_times(&theirs, hour, 0)?;
        fs::rename(&theirs, &p)?;
        let err = perm_del(p.clone(), Some(exp)).expect_err("must reject same-size ctime change");
        assert!(err.to_string().contains("changed"), "{err}");
        assert_eq!(fs::read(&p)?, b"replaced");
    }

    // 2. CIFS without serverino + no_birth_time: replacing a file while retaining
    //    cached inode and birth == None must still check recorded attributes.
    {
        let root = tempfile::tempdir()?;
        let (p, theirs) = (root.path().join("item"), root.path().join("theirs"));
        fs::write(&p, b"recorded")?;
        fs::write(&theirs, b"theirs")?;
        set_times(&p, hour, 0)?;
        set_times(&theirs, hour, 0)?;
        let _s = FsQuirks::install(
            root.path(),
            Quirks {
                no_birth_time: true,
                ..Quirks::cifs()
            },
        );
        let exp = glib::MainContext::default()
            .block_on(local_file_identity(&gio::File::for_path(&p)))?
            .expect("recorded");
        assert!(fs_quirks::autodisable_serverino(&p));
        fs::rename(&theirs, &p)?;
        let err =
            perm_del(p.clone(), Some(exp)).expect_err("must reject replacement without birth");
        assert!(err.to_string().contains("changed"), "{err}");
        assert_eq!(fs::read(&p)?, b"theirs");
    }

    // 3. exFAT (!folder_births): replacing a folder with a brand-new unrelated folder
    //    (different inode, non-zero birth) must never be treated as birth_reset_folder.
    {
        let root = tempfile::tempdir()?;
        let name = ".strata-originals-repro";
        let (dir, old) = (root.path().join(name), root.path().join("old"));
        fs::create_dir(&dir)?;
        let _s = FsQuirks::install(root.path(), Quirks::exfat());
        let exp = glib::MainContext::default()
            .block_on(local_file_identity(&gio::File::for_path(&dir)))?
            .expect("recorded");
        fs::rename(&dir, &old)?;
        fs::create_dir(&dir)?;

        let parent = open_local_parent_directory(root.path())?;
        let removed = thread::scope(|s| {
            s.spawn(|| {
                super::super::super::placement::remove_if_unchanged(
                    super::super::super::fs_ops::fs(),
                    super::super::super::fs_ops::Entry::new(&parent, OsStr::new(name)),
                    exp.identity,
                    exp.attributes,
                    rustix::fs::AtFlags::REMOVEDIR,
                )
            })
            .join()
        })
        .expect("ok");
        assert!(!removed && dir.is_dir());

        let err = perm_del(dir.clone(), Some(exp)).expect_err("must reject swapped exfat folder");
        assert!(err.to_string().contains("changed"), "{err}");
        assert!(dir.is_dir());
    }

    Ok(())
}
