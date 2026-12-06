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
fn removal_rejects_a_birthless_replacement_and_a_swapped_exfat_folder() -> Result<(), Box<dyn Error>>
{
    let _serial = serial()?;
    let hour = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)?
        .as_secs()
        - 3600;

    // cifs without serverino keeps a replaced file's cached number; without birth times only
    // the recorded size and time can tell the replacement.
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

    // exFAT resets a folder's birth time, but another folder under the name has another number.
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
