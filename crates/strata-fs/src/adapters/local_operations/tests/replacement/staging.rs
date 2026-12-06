// SPDX-License-Identifier: MIT

use super::*;

fn is_cancelled(r: &Result<(), glib::Error>) -> bool {
    r.as_ref()
        .is_err_and(|e| e.matches(gio::IOErrorEnum::Cancelled))
}

#[test]
fn staged_publication_arrivals_reporting_and_semantics() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    for dir in [false, true] {
        let root = tempfile::tempdir()?;
        let tgt = root.path().join("target");
        let st = if dir {
            staged(root.path(), StageContent::Directory)?
        } else {
            file_stage(root.path())?
        };
        let sp = root.path().join(&st.name);
        if dir {
            fs::write(sp.join("in"), b"new")?;
            fs::create_dir(&tgt)?;
        } else {
            fs::write(&sp, b"new")?;
            fs::write(&tgt, b"arrival")?;
        }
        assert!(
            glib::MainContext::default()
                .block_on(publish_staged_replacement(st, tgt.clone(), false))
                .is_err()
                && !sp.exists()
        );
        if dir {
            assert!(tgt.is_dir() && fs::read_dir(&tgt)?.count() == 0);
        } else {
            assert_eq!(fs::read(&tgt)?, b"arrival");
        }
    }
    for published in [true, false] {
        let root = tempfile::tempdir()?;
        let (src, tgt) = setup_pair(root.path(), true)?;
        let _sock = std::os::unix::net::UnixListener::bind(src.join("socket"))?;
        let q = if published {
            Quirks::default()
        } else {
            with_fail(
                Quirks::default(),
                Op::Rename,
                ".strata-copy-*",
                0,
                Errno::IO,
            )
        };
        let _s = FsQuirks::install(root.path(), q);
        let (res, skipped) = replace_collecting(&src, &tgt, false, |r| r.skipped);
        assert!(res.is_ok() == published && skipped.len() == usize::from(published));
    }
    let root = tempfile::tempdir()?;
    let tgt = root.path().join("target");
    fs::write(&tgt, b"existing")?;
    let _q = FsQuirks::install(
        root.path(),
        Quirks {
            reused_inodes: Some(".strata-copy-*"),
            no_birth_time: true,
            ..Quirks::default()
        },
    );
    let st = file_stage(root.path())?;
    let sp = root.path().join(&st.name);
    fs::remove_file(&sp)?;
    fs::create_dir(&sp)?;
    let err = glib::MainContext::default()
        .block_on(publish_staged_replacement(st, tgt.clone(), false))
        .expect_err("fail");
    assert!(
        err.message()
            .contains("incomplete copy could not be removed")
            && sp.is_dir()
            && fs::read(tgt)? == b"existing"
    );
    fs::remove_dir(sp)?;

    let root = tempfile::tempdir()?;
    let (sl, tl) = (root.path().join("sl"), root.path().join("tl"));
    std::os::unix::fs::symlink("new-t", &sl)?;
    std::os::unix::fs::symlink("old-t", &tl)?;
    assert!(replace(&sl, &tl, false).is_ok() && fs::read_link(&tl)? == Path::new("new-t"));
    let (sd, dd, out) = (
        root.path().join("sd"),
        root.path().join("dd"),
        root.path().join("out"),
    );
    for d in [sd.join("new"), dd.join("old"), out.clone()] {
        fs::create_dir_all(d)?;
    }
    fs::write(sd.join("new/a"), b"new")?;
    fs::write(dd.join("old/a"), b"old")?;
    fs::write(out.join("secret"), b"keep")?;
    std::os::unix::fs::symlink(&out, dd.join("decoy"))?;
    assert!(replace(&sd, &dd, false).is_ok() && fs::read(dd.join("new/a"))? == b"new");
    assert!(
        !dd.join("old").exists()
            && !dd.join("decoy").is_symlink()
            && fs::read(out.join("secret"))? == b"keep"
    );
    Ok(())
}

#[test]
fn staged_replacement_cancellation() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let root = tempfile::tempdir()?;
    let (src, tgt) = setup_pair(root.path(), false)?;
    let cancel = gio::Cancellable::new();
    let _s = FsQuirks::install(
        root.path(),
        without_trash(
            TMPFS_MAGIC,
            Quirks {
                before: vec![
                    (Op::Close, "#*", 0, cancelling(&cancel)),
                    (Op::Close, ".strata-copy-*", 0, cancelling(&cancel)),
                ],
                ..Quirks::default()
            },
        ),
    );
    assert!(is_cancelled(&replace_cancel(&src, &tgt, false, cancel)));
    expect_left(&tgt, false, b"old", &["source", "target"]);

    let root = tempfile::tempdir()?;
    let (src, tgt) = (root.path().join("s/source"), root.path().join("d/target"));
    fs::create_dir_all(src.join("new"))?;
    fs::create_dir_all(tgt.join("old"))?;
    let _v = separate_volumes(&root.path().join("s"), &root.path().join("d"));
    fs::write(src.join("new/item.txt"), b"new")?;
    for i in 0..8 {
        fs::write(tgt.join(format!("old/i-{i}.txt")), b"old")?;
    }
    let cancel = gio::Cancellable::new();
    let (c2, marker, ctx) = (
        cancel.clone(),
        tgt.join("new/item.txt"),
        glib::MainContext::default(),
    );
    let watcher = ctx.spawn_local(async move {
        while !marker.exists() {
            glib::timeout_future(Duration::ZERO).await;
        }
        c2.cancel();
    });
    let mut affected = HashSet::new();
    let res = ctx.block_on(replace_local(
        gio::File::for_path(&src),
        gio::File::for_path(&tgt),
        true,
        cancel,
        Some(&mut affected),
    ));
    ctx.block_on(watcher)?;
    settle_cancelled_io(&ctx);
    assert!(
        is_cancelled(&res)
            && affected.contains(&Location::local(&src))
            && affected.contains(&Location::local(&tgt))
    );
    assert!(fs::read(tgt.join("new/item.txt"))? == b"new" && src.exists());
    Ok(())
}

fn ntfs_3g_stage_unlink_eio() -> Quirks {
    with_fail(
        Quirks {
            rename_flags: Support::Rejected(Errno::INVAL),
            links: Support::Rejected(Errno::OPNOTSUPP),
            ..Quirks::ntfs_3g()
        },
        Op::Unlink,
        ".strata-copy-*",
        0,
        Errno::IO,
    )
}

#[test]
fn copy_from_stage_cleanup_eio_keeps_live_replacement_without_put_back()
-> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let target_name = "x".repeat(240);
    let long_pair = [OsString::from(&target_name), OsString::from(&target_name)];

    // Set-aside replacement on ntfs_3g with a 240-byte target name:
    // rename/link fall back to copy_from_stage; EIO unlinking .strata-copy-*
    // must not trigger put_back, strand .strata-originals-*, skip on_replaced,
    // or emit a contradictory "Could not replace" error.
    for (moving, separate_vol) in [(false, false), (true, true)] {
        let root = tempfile::tempdir()?;
        let (s_dir, d_dir) = if separate_vol {
            let (s, d) = (root.path().join("s"), root.path().join("d"));
            fs::create_dir(&s)?;
            fs::create_dir(&d)?;
            (s, d)
        } else {
            (root.path().to_path_buf(), root.path().to_path_buf())
        };
        let _vol = separate_vol.then(|| separate_volumes(&s_dir, &d_dir));
        let (src, tgt) = (s_dir.join("source"), d_dir.join(&target_name));
        fs::write(&src, b"new")?;
        fs::write(&tgt, b"old")?;

        let scope = FsQuirks::install(
            &d_dir,
            without_trash(FUSE_SUPER_MAGIC, ntfs_3g_stage_unlink_eio()),
        );
        let (res, rep) = replace_reporting(&src, &tgt, moving);

        assert_eq!(fs::read(&tgt)?, b"new");
        assert_eq!(rep, [ReplacedOriginal::Deleted]);
        assert!(
            originals_folder(&d_dir)?.is_none(),
            "set-aside .strata-originals-* must be cleaned up, not stranded"
        );
        let target_self_renames = scope
            .calls()
            .into_iter()
            .filter(|call| call.op == Op::Rename && call.names == long_pair)
            .count();
        assert_eq!(
            target_self_renames, 1,
            "put_back must not be attempted once copy_from_stage published target"
        );
        let err = res.expect_err("leftover staging cleanup EIO must still be reported");
        let msg = err.message();
        assert!(
            msg.contains("staging copy could not be removed"),
            "unexpected error message: {msg}"
        );
        assert!(
            !msg.contains("Could not replace") && !msg.contains("kept as"),
            "error must not contradict live replacement: {msg}"
        );
        assert!(
            names(&d_dir)?
                .iter()
                .any(|name| name.starts_with(".strata-copy-")),
            "failed-unlink staging file should remain on disk"
        );
        assert_eq!(fs::read(&src)?, b"new");
    }
    Ok(())
}

#[test]
fn copy_from_stage_cleanup_eio_after_trash_invokes_on_replaced_without_contradictory_error() {
    crate::test_support::isolated_test(
        "adapters::local_operations::tests::replacement::staging::copy_from_stage_cleanup_eio_after_trash_invokes_on_replaced_without_contradictory_error",
        || {
            let root = tempfile::tempdir_in(glib::home_dir()).expect("tempdir");
            let target_name = "x".repeat(240);
            let (src, tgt) = (root.path().join("source"), root.path().join(&target_name));
            fs::write(&src, b"new").expect("write src");
            fs::write(&tgt, b"old").expect("write tgt");
            let _scope = FsQuirks::install(root.path(), ntfs_3g_stage_unlink_eio());
            let (res, rep) = replace_reporting(&src, &tgt, false);
            assert_eq!(fs::read(&tgt).expect("read tgt"), b"new");
            assert!(
                matches!(rep.as_slice(), [ReplacedOriginal::Trashed(_)]),
                "expected on_replaced(Trashed), got {rep:?}"
            );
            let err = res.expect_err("leftover staging cleanup EIO must still be reported");
            let msg = err.message();
            assert!(
                msg.contains("staging copy could not be removed"),
                "unexpected error message: {msg}"
            );
            assert!(
                !msg.contains("Could not finish placing"),
                "error must not claim placement failed: {msg}"
            );
        },
    );
}

#[test]
fn post_trash_failures_preserve_in_trash_notice_and_report_trashed_original() {
    crate::test_support::isolated_test(
        "adapters::local_operations::tests::replacement::staging::post_trash_failures_preserve_in_trash_notice_and_report_trashed_original",
        || {
            let cases: [(&str, bool, Quirks, Option<&str>, bool); 4] = [
                (
                    "copy_after_trash barrier EIO",
                    true,
                    with_fail(
                        with_fail(Quirks::default(), Op::Rename, "source", 0, Errno::XDEV),
                        Op::OpenDir,
                        ".",
                        0,
                        Errno::IO,
                    ),
                    Some("Could not safely open"),
                    false,
                ),
                (
                    "copy_after_trash copy_to_stage EIO",
                    true,
                    with_fail(
                        with_fail(Quirks::default(), Op::Rename, "source", 0, Errno::XDEV),
                        Op::OpenSource,
                        "source",
                        0,
                        Errno::IO,
                    ),
                    None,
                    false,
                ),
                (
                    "place_after_trash exists",
                    true,
                    with_fail(Quirks::default(), Op::Rename, "source", 0, Errno::EXIST),
                    None,
                    false,
                ),
                (
                    "staged publish_trashed EIO",
                    false,
                    with_fail(
                        Quirks::default(),
                        Op::Rename,
                        ".strata-copy-*",
                        0,
                        Errno::IO,
                    ),
                    None,
                    true,
                ),
            ];
            for (label, moving, quirks, detail, expects_stage) in cases {
                let root = tempfile::tempdir_in(glib::home_dir()).expect("tempdir");
                let (src, tgt) = setup_pair(root.path(), false).expect("pair");
                let scope = FsQuirks::install(root.path(), quirks);
                let (res, rep) = replace_reporting(&src, &tgt, moving);
                let err = res.expect_err(&format!("{label}: expected post-trash failure"));
                let msg = err.message();
                assert!(
                    msg.contains("the original is in Trash"),
                    "{label}: dropped in-Trash notice: {msg}"
                );
                if let Some(detail) = detail {
                    assert!(
                        msg.contains(detail),
                        "{label}: missing detail {detail:?} in {msg}"
                    );
                }
                let [ReplacedOriginal::Trashed(Some(identity))] = rep.as_slice() else {
                    panic!("{label}: expected single on_replaced(Trashed(Some)), got {rep:?}");
                };
                assert!(
                    !tgt.exists() && fs::read(&src).expect("src") == b"new",
                    "{label}: unexpected post-failure files"
                );
                assert_eq!(
                    scope.used_name(".strata-copy-*"),
                    expects_stage,
                    "{label}: unexpected staging usage"
                );
                assert_eq!(
                    names(root.path()).expect("names"),
                    ["source"],
                    "{label}: leftover files in target folder"
                );
                let target_loc = Location::local(&tgt);
                let staged = glib::MainContext::default()
                    .block_on(crate::adapters::local_operations::trashed_merge_original(
                        target_loc.clone(),
                        gio::Cancellable::new(),
                        HashMap::from([(target_loc, *identity)]),
                    ))
                    .expect("trashed original must be recoverable from Trash");
                assert_eq!(
                    fs::read(staged.physical_path.expect("physical path")).expect("read trashed"),
                    b"old",
                    "{label}: trashed content mismatch"
                );
            }
        },
    );
}
