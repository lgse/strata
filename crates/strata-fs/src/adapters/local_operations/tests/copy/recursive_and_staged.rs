// SPDX-License-Identifier: MIT

use std::os::unix::fs::{FileTypeExt, MetadataExt};

use super::super::super::{
    CopyInto, CopyRecord, GioNames, NewCopy, RemoteFileStageCommit, RemoteFileStageCopy,
    copy_recursively_with_progress, copy_remote_file, probes,
};
use super::super::replacement::guarded_progress;
use super::*;
use crate::services::SpecialKind;

fn publish(st: StagedSibling, target: &Path) -> Result<(), glib::Error> {
    block_on(publish_staged_without_replace(
        st,
        target.to_path_buf(),
        false,
        gio::Cancellable::new(),
    ))
    .map(drop)
}

#[test]
fn recursive_copy_worker_budget_symlinks_cancellation_and_stage_races() -> Result<(), Box<dyn Error>>
{
    let _serial = serial()?;
    // 1. Nested copy shares one worker budget across subdirectories.
    let (_r, src, target) = dirs()?;
    fs::remove_dir(&target)?;
    for f in 0..9 {
        fs::create_dir(src.join(f.to_string()))?;
        for i in 0..9 {
            let p = format!("{f}/{i}");
            fs::write(src.join(&p), &p)?;
        }
    }
    *copy_activity() = (0, 0);
    let opts = Options {
        workers: Some(2),
        ..Options::default()
    };
    block_on(copy_local(
        src,
        Destination::New(target.clone(), Taken::Fail),
        opts,
        None,
        &gio::Cancellable::new(),
    ))?;
    let (active, peak) = *copy_activity();
    assert!(active == 0 && peak <= 2 && fs::read_to_string(target.join("8/8"))? == "8/8");

    // 2. Recursive copy + merge numbering; nested/top-level/aliased symlinks are never followed.
    let (root, src, target) = dirs()?;
    fs::remove_dir(&target)?;
    let outside = root.path().join("outside");
    fs::create_dir(src.join("nested"))?;
    fs::create_dir(&outside)?;
    fs::write(outside.join("secret.txt"), b"secret")?;
    fs::write(src.join("top.txt"), b"top")?;
    fs::write(src.join("nested/child.txt"), b"child")?;
    symlink(&outside, src.join("nested/decoy"))?;
    copy_rec(&src, &target, false)?;
    assert_files(
        &target,
        &[("top.txt", "top"), ("nested/child.txt", "child")],
        "copy",
    )?;
    assert_eq!(fs::read_link(target.join("nested/decoy"))?, outside);

    fs::write(src.join("top.txt"), b"rep")?;
    copy_rec(&src, &target, true)?;
    assert_files(
        &target,
        &[
            ("top.txt", "top"),
            ("top (1).txt", "rep"),
            ("nested/child (1).txt", "child"),
        ],
        "merge",
    )?;
    let (actual, alias, top_link) = (
        root.path().join("actual"),
        root.path().join("alias"),
        root.path().join("top-link"),
    );
    fs::create_dir(&actual)?;
    symlink(&actual, &alias)?;
    symlink(&outside, &top_link)?;
    fs::write(actual.join("keep.txt"), b"keep")?;
    copy_rec(&top_link, &alias.join("al"), false)?;
    copy_new(&alias.join("keep.txt"), &alias.join("new.txt"))?;
    assert!(
        fs::read(actual.join("new.txt"))? == b"keep"
            && fs::read_link(actual.join("al"))? == outside
    );

    // 3. Cancellation (file & recursive dir) removes only staging; lost stage reply; replaced stage & swapped dir.
    let no_tmp = || Quirks {
        tmpfile: Support::Rejected(Errno::OPNOTSUPP),
        ..Quirks::ext4()
    };
    for dir in [false, true] {
        let root = tempfile::tempdir()?;
        let (src, target) = (root.path().join("source"), root.path().join("target"));
        if dir {
            fs::create_dir_all(src.join("nested"))?;
            fs::write(src.join("nested/item.txt"), b"contents")?;
        } else {
            fs::write(&src, vec![0x5a; 4 * 1024 * 1024])?;
        }
        fs::write(root.path().join("keep.txt"), b"keep")?;
        let c = gio::Cancellable::new();
        let (c1, c2) = (c.clone(), c.clone());
        let q = if dir {
            q_before(qd(), Op::OpenSource, "item.txt", 0, move || c1.cancel())
        } else {
            q_before(
                q_before(
                    Quirks {
                        reflink: Support::Rejected(Errno::OPNOTSUPP),
                        ..no_tmp()
                    },
                    Op::CopyRange,
                    "*",
                    0,
                    move || c1.cancel(),
                ),
                Op::Write,
                "*",
                0,
                move || c2.cancel(),
            )
        };
        let _s = fq_at(root.path(), q);
        assert!(
            copy_new_with(&src, &target, c)
                .expect_err("err")
                .matches(gio::IOErrorEnum::Cancelled)
                && names(root.path())? == ["keep.txt", "source"]
        );
    }

    for (op, folder, taken) in [(Op::Create, false, false), (Op::Mkdir, true, true)] {
        let root = tempfile::tempdir()?;
        let (src, target) = (root.path().join("source"), root.path().join("target"));
        if folder {
            fs::create_dir(&src)?;
            fs::write(src.join("in.txt"), b"copied")?;
        } else {
            fs::write(&src, b"copied")?;
        }
        let par = root.path().to_path_buf();
        let mut q = Quirks {
            lost_reply: vec![(op, ".strata-copy-*", Errno::EXIST)],
            ..no_tmp()
        };
        if taken {
            q = q_before(q, Op::Stat, ".strata-copy-*", 0, move || {
                fs::write(only_entry(&par, ".strata-copy-").join("theirs"), b"theirs").expect("ok")
            });
        }
        let scope = fq_at(root.path(), q);
        copy_new(&src, &target)?;
        let stages: HashSet<_> = scope
            .calls()
            .into_iter()
            .filter(|c| c.op == op)
            .flat_map(|c| c.names)
            .filter(|n| n.to_string_lossy().starts_with(".strata-copy-"))
            .collect();
        assert!(
            stages.len() == if taken { 2 } else { 1 }
                && fs::read(if folder {
                    target.join("in.txt")
                } else {
                    target
                })? == b"copied"
        );
        assert_eq!(
            names(root.path())?
                .into_iter()
                .filter(|n| n.starts_with(".strata-copy-"))
                .count(),
            usize::from(taken)
        );
    }

    let (_r, src, dst) = dirs()?;
    fs::write(src.join("s.bin"), vec![1; 64 * 1024])?;
    let live = dst.clone();
    let dq = q_fail(
        q_before(no_tmp(), Op::Write, "*", 0, move || {
            let st = only_entry(&live, ".strata-copy-");
            fs::remove_file(&st).expect("ok");
            fs::write(&st, b"theirs").expect("ok");
        }),
        Op::Write,
        "*",
        0,
        Errno::IO,
    );
    let _m = fq_pair(&src, qd(), &dst, dq);
    assert!(
        copy_new(&src.join("s.bin"), &dst.join("t.bin"))
            .expect_err("err")
            .message()
            .contains("incomplete copy could not be removed")
            && fs::read(only_entry(&dst, ".strata-copy-"))? == b"theirs"
    );

    let (root, src, outside) = dirs()?;
    fs::create_dir(src.join("nested"))?;
    fs::write(src.join("nested/in.txt"), b"in")?;
    fs::write(outside.join("secret.txt"), b"secret")?;
    let (nested, moved) = (src.join("nested"), src.join("moved"));
    let _s = fq_at(
        root.path(),
        q_before(qd(), Op::OpenDir, "nested", 0, move || {
            fs::rename(&nested, &moved).expect("ok");
            symlink("../destination", &nested).expect("ok");
        }),
    );
    assert!(
        copy_new(&src, &root.path().join("target"))
            .expect_err("err")
            .message()
            .contains("changed")
            && names(&outside)? == ["secret.txt"]
    );
    Ok(())
}

fn guarded_gio_copy(
    source: &Path,
    target: &Path,
    folder: bool,
    progress: Rc<TransferProgressTracker>,
) -> Result<(), glib::Error> {
    if folder {
        block_on(copy_recursively_with_progress(
            gf(source),
            gf(target),
            CopyInto::New,
            gio::Cancellable::new(),
            CopyRecord::Nothing,
            Some(progress),
            GioNames::default(),
        ))
    } else {
        let copy = NewCopy {
            taken: Taken::Fail,
            cancellable: gio::Cancellable::new(),
            progress: Some(progress),
            names: NamePolicy::default(),
            left: None,
        };
        block_on(copy_remote_file(gf(source), gf(target), copy)).map(drop)
    }
}

#[test]
fn guarded_gio_copy_rechecks_the_selected_item_before_reading() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    for (folder, substitute) in [(false, false), (false, true), (true, false), (true, true)] {
        let (root, src, dst) = dirs()?;
        let source = src.join("item");
        let arrival = src.join("arrival");
        let target = dst.join("item");
        if folder {
            write_files(&source, &[("child", "selected")])?;
            write_files(&arrival, &[("child", "substitute")])?;
        } else {
            fs::write(&source, "selected")?;
            fs::write(&arrival, "substitute")?;
        }
        let mut progress = guarded_progress(&source);
        let (original, saved, output) = (source.clone(), root.path().join("saved"), dst.clone());
        Rc::get_mut(&mut progress).expect("sole tracker").emit = Rc::new(move |_| {
            if substitute && !saved.exists() {
                // GIO announces the first file after creating the stage or destination folder.
                assert_eq!(names(&output).expect("destination").len(), 1);
                fs::rename(&original, &saved).expect("keep selected item");
                fs::rename(&arrival, &original).expect("replace source");
            }
        });
        let result = guarded_gio_copy(&source, &target, folder, progress.clone());
        if !substitute {
            result?;
            assert_eq!(
                fs::read(if folder { target.join("child") } else { target })?,
                b"selected"
            );
            continue;
        }
        assert_eq!(
            result.expect_err("substituted source").message(),
            probes::source_error().message()
        );
        assert_eq!(progress.completed_files.get(), 0);
        assert!(names(if folder { &target } else { &dst })?.is_empty());
        assert_eq!(
            fs::read(if folder { source.join("child") } else { source })?,
            b"substitute"
        );
    }
    Ok(())
}

#[test]
fn staged_remote_file_copy_and_special_files() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    // 1. Remote file staging: cancel, racing target, KeepBoth race, long name, and cleanup error reporting.
    let copy_stage = || -> RemoteFileStageCopy {
        Rc::new(|s, st, _| {
            Box::pin(async move {
                fs::copy(s.path().expect("ok"), st.path().expect("ok"))
                    .map(drop)
                    .map_err(super::super::io_error)
            })
        })
    };
    let race_at = |name: &'static str| -> RemoteFileStageCommit {
        Rc::new(move |st, dst, _| {
            Box::pin(async move {
                let d = dst.path().expect("ok");
                if d.ends_with(name) {
                    fs::write(&d, b"racing").map_err(super::super::io_error)?;
                    return Err(glib::Error::new(gio::IOErrorEnum::Exists, "race"));
                }
                fs::rename(st.path().expect("ok"), d).map_err(super::super::io_error)
            })
        })
    };
    let run_rem = |src: &Path, dst: &Path, taken, cp, cm| {
        block_on(copy_new_remote_file_with(
            gf(src),
            gf(dst),
            taken,
            gio::Cancellable::new(),
            cp,
            cm,
        ))
    };
    let root = tempfile::tempdir()?;
    let (src, dst) = (root.path().join("s.bin"), root.path().join("t.bin"));
    fs::write(&src, b"source")?;
    let cancel_cp: RemoteFileStageCopy = Rc::new(|_, st, _| {
        Box::pin(async move {
            fs::write(st.path().expect("ok"), b"p").map_err(super::super::io_error)?;
            Err(glib::Error::new(gio::IOErrorEnum::Cancelled, "c"))
        })
    });
    assert!(
        run_rem(
            &src,
            &dst,
            Taken::Fail,
            cancel_cp,
            Rc::new(|_, _, _| Box::pin(async { panic!("no commit") }))
        )
        .is_err_and(|e| e.matches(gio::IOErrorEnum::Cancelled))
            && names(root.path())? == ["s.bin"]
    );
    assert!(
        run_rem(&src, &dst, Taken::Fail, copy_stage(), race_at("t.bin"))
            .is_err_and(|e| e.matches(gio::IOErrorEnum::Exists))
    );
    assert_eq!(
        run_rem(
            &src,
            &dst,
            Taken::Number,
            copy_stage(),
            race_at("t (1).bin")
        )?
        .path(),
        Some(root.path().join("t (2).bin"))
    );
    let (long, num) = (
        root.path().join(format!("{}.bin", "t".repeat(251))),
        root.path().join(format!("{} (1).bin", "t".repeat(247))),
    );
    fs::write(&long, b"old")?;
    let ren: RemoteFileStageCommit = Rc::new(|st, d, _| {
        Box::pin(async move {
            fs::rename(st.path().expect("ok"), d.path().expect("ok"))
                .map_err(super::super::io_error)
        })
    });
    assert_eq!(
        run_rem(&src, &long, Taken::Number, copy_stage(), ren)?.path(),
        Some(num)
    );
    let cancel = || glib::Error::new(gio::IOErrorEnum::Cancelled, "injected cancellation");
    assert!(copy_failure_after_cleanup(cancel(), Ok(())).matches(gio::IOErrorEnum::Cancelled));
    let cleanup = glib::Error::new(gio::IOErrorEnum::Failed, "injected cleanup failure");
    let err = copy_failure_after_cleanup(cancel(), Err(cleanup));
    assert!(!err.matches(gio::IOErrorEnum::Cancelled));
    assert!(
        err.to_string()
            .contains("incomplete copy could not be removed")
    );
    assert!(err.to_string().contains("injected cleanup failure"));

    // Cancelling a remote staged copy whose incomplete stage cannot be deleted reports a failure, not a cancel.
    let cancel_cleanup_fail: RemoteFileStageCopy = Rc::new(|_, st, _| {
        Box::pin(async move {
            let p = st.path().expect("native stage");
            fs::remove_file(&p).map_err(super::super::io_error)?;
            fs::create_dir(&p).map_err(super::super::io_error)?;
            fs::write(p.join("stuck"), b"x").map_err(super::super::io_error)?;
            Err(glib::Error::new(
                gio::IOErrorEnum::Cancelled,
                "injected cancellation",
            ))
        })
    });
    let cleanup_err = run_rem(
        &src,
        &dst,
        Taken::Fail,
        cancel_cleanup_fail,
        Rc::new(|_, _, _| Box::pin(async { panic!("cancelled copy must not commit") })),
    )
    .expect_err("failed stage cleanup must fail");
    assert!(!cleanup_err.matches(gio::IOErrorEnum::Cancelled));
    assert!(
        cleanup_err
            .to_string()
            .contains("incomplete copy could not be removed")
    );

    // 2. Special files: FIFO mode/mtime + socket skipped; FAT skips keep un-sanitized names; FIFO errnos & vfat error.
    let (_r, src, dst) = dirs()?;
    make_fifo(&src.join("00-pipe"), 0o600)?;
    set_mode(&src.join("00-pipe"), 0o640)?;
    let _sock = std::os::unix::net::UnixListener::bind(src.join("socket"))?;
    set_times(&src.join("00-pipe"), 1_000_000_000, 0)?;
    let _m = fq_pair(&src, qd(), &dst, qd());
    let target = dst.join("copy");
    let rep = copy_reporting(&src, &target, None)?;
    let pipe = fs::symlink_metadata(target.join("00-pipe"))?;
    assert!(
        pipe.file_type().is_fifo()
            && (pipe.mode() & 0o7777) == 0o640
            && pipe.mtime() == 1_000_000_000
            && rep.skipped.len() == 1
            && rep.skipped[0].kind == SpecialKind::Socket
    );

    let (_r, src, stick) = dirs()?;
    make_fifo(&src.join("p:ipe"), 0o600)?;
    let _sock = std::os::unix::net::UnixListener::bind(src.join("s:ock"))?;
    let _s = fq_at(&stick, Quirks::vfat());
    let target = stick.join("copy");
    let (copied, rep) = reporting(
        &src,
        Destination::New(target.clone(), Taken::Fail),
        Options {
            names: fixing(),
            ..Options::default()
        },
    );
    copied?;
    let mut sk: Vec<_> = rep
        .skipped
        .into_iter()
        .map(|i| (i.location, i.kind))
        .collect();
    sk.sort_by(|a, b| a.0.compare(&b.0));
    assert!(
        sk == [
            (Location::local(target.join("p:ipe")), SpecialKind::Pipe),
            (Location::local(target.join("s:ock")), SpecialKind::Socket)
        ] && rep.renamed.is_empty()
    );

    for (errno, skipped) in [(Errno::OPNOTSUPP, true), (Errno::NOSPC, false)] {
        let (_r, src, dst) = dirs()?;
        make_fifo(&src.join("pipe"), 0o600)?;
        fs::write(src.join("f.txt"), b"f")?;
        let _d = fq_at(
            &dst,
            Quirks {
                fifos: Support::Rejected(errno),
                ..qd()
            },
        );
        let res = copy_reporting(&src, &dst.join("copy"), None);
        if skipped {
            assert_eq!(res?.skipped.len(), 1);
        } else {
            assert!(res.is_err() && names(&dst)?.is_empty());
        }
    }
    for (dq, pipes) in [
        (qd(), true),
        (Quirks::without_placement(), true),
        (Quirks::vfat(), false),
    ] {
        let (_r, src, dst) = dirs()?;
        let pipe = src.join("pipe");
        make_fifo(&pipe, 0o600)?;
        let _d = fq_at(&dst, dq);
        let res = copy_new(&pipe, &dst.join("pipe"));
        if pipes {
            res?;
            assert!(
                fs::symlink_metadata(dst.join("pipe"))?
                    .file_type()
                    .is_fifo()
            );
        } else {
            assert!(
                res.expect_err("err").message()
                    == rust_i18n::t!(
                        "Cannot copy %{name}: it is not a regular file, directory, or symbolic link",
                        name = "pipe"
                    )
                    && names(&dst)?.is_empty()
            );
        }
    }
    for selected in [true, false] {
        let (_r, src, dst) = dirs()?;
        make_fifo(&src.join("pipe"), 0o640)?;
        fs::write(src.join("a.txt"), b"a")?;
        let scope = fq_at(
            &dst,
            q_fail(
                Quirks::without_folder_placement(),
                Op::SetTimes,
                if selected { ".strata-copy-*" } else { "pipe" },
                0,
                Errno::IO,
            ),
        );
        learn_in_place(&scope);
        let (from, to) = if selected {
            (src.join("pipe"), dst.join("pipe"))
        } else {
            (src, dst.join("copy"))
        };
        assert!(copy_new(&from, &to).is_err() && names(&dst)?.is_empty());
    }
    Ok(())
}

#[test]
fn staged_publication_fallbacks_races_swaps_and_read_only_xattrs() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    // 1. Publish without rename flags preserves inode; refuses overwrite & cleans stage.
    for (dq, dir) in [
        (Quirks::without_rename_flags(), true),
        (Quirks::sshfs(), false),
    ] {
        let root = tempfile::tempdir()?;
        let _s = fq_at(root.path(), dq);
        let st = stage(root.path(), dir)?;
        let (sp, target) = (root.path().join(&st.name), root.path().join("target"));
        if dir {
            fs::create_dir(sp.join("n"))?;
            fs::write(sp.join("n/f.txt"), b"d")?;
        } else {
            fs::write(&sp, b"f")?;
        }
        let ino = fs::metadata(&sp)?.ino();
        publish(st, &target)?;
        let st2 = stage(root.path(), dir)?;
        let sp2 = root.path().join(&st2.name);
        assert!(
            names(root.path())? == [st2.name.to_string_lossy().as_ref(), "target"]
                && fs::metadata(&target)?.ino() == ino
        );
        assert!(
            publish(st2, &target)
                .expect_err("err")
                .matches(gio::IOErrorEnum::Exists)
                && !sp2.exists()
        );
    }

    // 2. Preserves racing destinations (file/dir/symlink) on fallback rung.
    for (dir, kind) in [(false, "file"), (true, "directory"), (true, "symlink")] {
        let root = tempfile::tempdir()?;
        let target = root.path().join("target");
        let raced = target.clone();
        let base = Quirks {
            rename_flags: Support::Rejected(Errno::OPNOTSUPP),
            ..qd()
        };
        let q = q_before(
            base,
            if dir { Op::Mkdir } else { Op::Link },
            "target",
            0,
            move || match kind {
                "file" => fs::write(&raced, b"racing").expect("ok"),
                "directory" => fs::create_dir(&raced).expect("ok"),
                _ => symlink("protected", &raced).expect("ok"),
            },
        );
        let _s = fq_at(root.path(), q);
        let st = stage(root.path(), dir)?;
        let sp = root.path().join(&st.name);
        fs::write(root.path().join("protected"), b"protected")?;
        assert!(publish(st, &target).is_err() && !sp.exists());
        match kind {
            "file" => assert_eq!(fs::read(&target)?, b"racing"),
            "directory" => assert_eq!(fs::read_dir(&target)?.count(), 0),
            _ => assert_eq!(fs::read_link(&target)?, Path::new("protected")),
        }
    }

    // 3. Staged symlink on vboxsf & symlink merge child; fallback dir cancel; swapped stage; read-only xattrs.
    let root = tempfile::tempdir()?;
    let _s = fq_at(root.path(), Quirks::vboxsf());
    let st = staged(root.path(), StageContent::Symlink("missing".into()))?;
    let sp = root.path().join(&st.name);
    publish(st, &root.path().join("target"))?;
    assert!(
        fs::read_link(root.path().join("target"))? == Path::new("missing")
            && fs::symlink_metadata(sp).is_err()
    );
    drop(_s);

    let (_r, src, target) = dirs()?;
    symlink("elsewhere", src.join("Link"))?;
    fs::write(target.join("Link"), b"existing")?;
    copy_rec(&src, &target, true)?;
    assert!(
        fs::read(target.join("Link"))? == b"existing"
            && fs::read_link(target.join("Link (1)"))? == Path::new("elsewhere")
    );

    let root = tempfile::tempdir()?;
    let target = root.path().join("target");
    let c = gio::Cancellable::new();
    let reserved = Arc::new(AtomicBool::new(false));
    let (seen, made, cancel) = (reserved.clone(), target.clone(), c.clone());
    let scope = fq_at(
        root.path(),
        q_before(
            Quirks::without_placement(),
            Op::OpenSource,
            "large.bin",
            0,
            move || {
                seen.store(made.is_dir(), std::sync::atomic::Ordering::Relaxed);
                cancel.cancel();
            },
        ),
    );
    learn_mount_capability(scope.key(), |cap| {
        cap.rename_over_empty_directory = Some(false)
    });
    let st = stage(root.path(), true)?;
    let sp = root.path().join(&st.name);
    fs::File::create(sp.join("large.bin"))?.set_len(64 * 1024 * 1024)?;
    let res = block_on(publish_staged_without_replace(st, target.clone(), false, c));
    assert!(
        reserved.load(std::sync::atomic::Ordering::Relaxed)
            && res.is_err_and(|e| e.matches(gio::IOErrorEnum::Cancelled))
            && !target.exists()
            && !sp.exists()
    );

    for (op, skip, foreign, msg) in [
        (Op::Stat, 2, None, "staging copy could not be removed"),
        (
            Op::Rename,
            0,
            Some(b"foreign".as_slice()),
            "incomplete copy could not be removed",
        ),
    ] {
        let root = tempfile::tempdir()?;
        let dir = root.path().to_path_buf();
        let base = Quirks {
            reused_inodes: Some(".strata-copy-*"),
            no_birth_time: true,
            ..Quirks::without_placement()
        };
        let _s = fq_at(
            root.path(),
            q_before(base, op, ".strata-copy-*", skip, move || {
                let st = only_entry(&dir, ".strata-copy-");
                fs::remove_file(&st).expect("ok");
                fs::create_dir(&st).expect("ok");
                if let Some(f) = foreign {
                    fs::write(st.join("c.txt"), f).expect("ok");
                }
            }),
        );
        let st = stage(root.path(), false)?;
        let (sp, target) = (root.path().join(&st.name), root.path().join("target"));
        fs::write(&sp, b"copied")?;
        assert!(
            publish(st, &target)
                .expect_err("err")
                .message()
                .contains(msg)
        );
        if let Some(f) = foreign {
            assert_eq!(fs::read(sp.join("c.txt"))?, f);
        } else {
            assert!(sp.is_dir() && fs::read(&target)? == b"copied");
        }
    }

    for (dir, mode) in [(false, 0o444), (true, 0o555)] {
        let root = tempfile::tempdir()?;
        let (src, target) = (root.path().join("source"), root.path().join("target"));
        if dir {
            fs::create_dir(&src)?;
            fs::write(src.join("in.txt"), b"c")?;
        } else {
            fs::write(&src, b"c")?;
        }
        rustix::fs::setxattr(
            &src,
            "user.strata-test",
            b"meta",
            rustix::fs::XattrFlags::empty(),
        )?;
        set_mode(&src, mode)?;
        let copied = copy_new(&src, &target);
        let got_mode = fs::metadata(&target).map(|m| m.mode() & 0o7777);
        let mut buf = [0u8; 32];
        let xattr = rustix::fs::getxattr(&target, "user.strata-test", &mut buf);
        for p in [&src, &target].into_iter().filter(|p| p.is_dir()) {
            set_mode(p, 0o755)?;
        }
        copied?;
        assert!(got_mode? == mode && &buf[..xattr?] == b"meta");
    }
    Ok(())
}
