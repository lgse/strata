// SPDX-License-Identifier: MIT

use super::*;

fn is_cancelled(r: &Result<(), glib::Error>) -> bool {
    r.as_ref()
        .is_err_and(|e| e.matches(gio::IOErrorEnum::Cancelled))
}

#[test]
fn staged_publication_arrivals_reporting_and_semantics() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    // Concurrent file/dir arrival wins and stage is removed; swapped stage dir is not clobbered.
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

    // Symlink replacement and directory no-merge + decoy symlink safety.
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
    // Cancel on close preserves target; cross-volume cancel records both modified roots.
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
