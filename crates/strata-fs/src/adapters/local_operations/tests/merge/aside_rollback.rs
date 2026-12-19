// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn merge_aside_preserves_unreplaced_originals_when_stat_fails() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    for errno in [Errno::IO, Errno::ACCESS, Errno::STALE] {
        let (_r, src, dst) = dirs()?;
        fs::create_dir(&src)?;
        let _sock_x = std::os::unix::net::UnixListener::bind(src.join("x"))?;
        let _sock_z = std::os::unix::net::UnixListener::bind(src.join("z"))?;
        write_files(
            &dst,
            &[("x", "original x"), ("z", "original z"), ("y", "kept")],
        )?;
        // Fail the stat in put_back_unreplaced after set_aside and copy have finished.
        let dq = q_fail(without_trash(qd()), Op::Stat, "x", 5, errno);
        let _m = fq_pair(&src, qd(), &dst, dq);
        let (res, _) = merge_through_trash(&src, &dst, false, real_copy());
        let err = res.expect_err("stat failure in put_back_unreplaced must fail merge");
        let aside = aside_folder(&dst)?.ok_or("aside folder must be preserved")?;
        let msg = err.message();
        assert!(
            msg.contains(&aside) && msg.contains("originals that could not be put back"),
            "{errno:?}: unexpected error {msg:?}"
        );
        assert!(
            !dst.join("x").exists()
                && fs::read(dst.join(&aside).join("x"))? == b"original x"
                && fs::read(dst.join("z"))? == b"original z"
                && !dst.join(&aside).join("z").exists()
                && fs::read(dst.join("y"))? == b"kept",
            "{errno:?}: aside or restored files in unexpected state"
        );
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum PutBackDisruption {
    RemoveAsideEntry { cancel: bool },
    PostMoveUnconfirmed,
    RenameAsideFolder,
}

fn disrupt_aside_during_copy(
    target: &Path,
    aside: &str,
    disruption: PutBackDisruption,
) -> Result<(), glib::Error> {
    match disruption {
        PutBackDisruption::RemoveAsideEntry { .. } => {
            fs::remove_file(target.join(aside).join("a.txt")).map_err(io_error)?;
        }
        PutBackDisruption::RenameAsideFolder => {
            fs::rename(target.join(aside), target.join("moved-aside")).map_err(io_error)?;
            fs::write(target.join("a.txt"), b"theirs").map_err(io_error)?;
        }
        PutBackDisruption::PostMoveUnconfirmed => {}
    }
    Err(match disruption {
        PutBackDisruption::RemoveAsideEntry { cancel: false } => {
            glib::Error::new(gio::IOErrorEnum::Failed, "injected copy failure")
        }
        _ => super::super::super::cancelled_local_operation(),
    })
}

fn run_disrupted_put_back_case(
    label: &str,
    disruption: PutBackDisruption,
    expected_detail: &str,
) -> Result<(), Box<dyn Error>> {
    let (_r, src, dst) = dirs()?;
    write_files(&src, &[("a.txt", "new a"), ("b.txt", "new b")])?;
    write_files(&dst, &[("a.txt", "old a"), ("b.txt", "old b")])?;
    let mut dq = without_trash(qd());
    if matches!(disruption, PutBackDisruption::PostMoveUnconfirmed) {
        let dst_a = dst.join("a.txt");
        dq = q_after(dq, Op::Rename, "a.txt", 1, move || {
            fs::remove_file(&dst_a).expect("remove restored a.txt before verify");
        });
    }
    let _m = fq_pair(&src, qd(), &dst, dq);
    let seen_aside = Rc::new(RefCell::new(None));
    let recorded = seen_aside.clone();
    let step: CopyStep = Rc::new(move |_, target, _, _| {
        let recorded = recorded.clone();
        Box::pin(async move {
            let target = target.path().expect("target path");
            let aside = aside_folder(&target)
                .map_err(io_error)?
                .ok_or_else(|| io_error("aside folder missing"))?;
            *recorded.borrow_mut() = Some(aside.clone());
            disrupt_aside_during_copy(&target, &aside, disruption)?;
            Ok(MergeCopied::default())
        })
    });
    let (res, _) = merge_through_trash(&src, &dst, false, step);
    let aside = seen_aside.take().ok_or("recorded aside folder")?;
    let err = res.expect_err("put_back failure must fail abandoned merge");
    assert!(
        aside_folder(&dst)?.is_none()
            && !was_cancelled(&err)
            && err.message().contains(&aside)
            && err
                .message()
                .contains("Originals that could not be put back")
            && err.message().contains(expected_detail),
        "{label}: unexpected error {:?} (cancelled={})",
        err.message(),
        was_cancelled(&err)
    );
    assert_eq!(fs::read(dst.join("b.txt"))?, b"old b", "{label}");
    if matches!(disruption, PutBackDisruption::RenameAsideFolder) {
        assert_eq!(fs::read(dst.join("a.txt"))?, b"theirs", "{label}");
        assert_eq!(
            fs::read(dst.join("moved-aside/a.txt"))?,
            b"old a",
            "{label}"
        );
    } else {
        assert!(!dst.join("a.txt").exists(), "{label}");
    }
    Ok(())
}

#[test]
fn merge_aside_put_back_surfaces_failure_when_aside_folder_disappears() -> Result<(), Box<dyn Error>>
{
    use super::super::super::{placement::PlaceError, placement_reason};

    let _serial = serial()?;
    let unconfirmed = crate::services::error_detail(placement_reason(PlaceError::Unconfirmed));
    let exists = crate::services::error_detail(placement_reason(PlaceError::Exists));
    for (label, disruption, expected_detail) in [
        (
            "entry disappeared (cancelled)",
            PutBackDisruption::RemoveAsideEntry { cancel: true },
            unconfirmed.as_str(),
        ),
        (
            "entry disappeared (copy error)",
            PutBackDisruption::RemoveAsideEntry { cancel: false },
            "injected copy failure",
        ),
        (
            "post-move unconfirmed",
            PutBackDisruption::PostMoveUnconfirmed,
            unconfirmed.as_str(),
        ),
        (
            "aside folder renamed",
            PutBackDisruption::RenameAsideFolder,
            exists.as_str(),
        ),
    ] {
        run_disrupted_put_back_case(label, disruption, expected_detail)?;
    }
    Ok(())
}

fn has_copy_stage(dir: &Path) -> io::Result<bool> {
    Ok(names(dir)?.iter().any(|n| n.starts_with(".strata-copy-")))
}

fn merge_gio_with(
    src: gio::File,
    dst: &Path,
    copy: CopyStep,
    cancellable: gio::Cancellable,
) -> (Result<(), glib::Error>, Vec<MergePlan>) {
    let (plans, on_merged) = recorded_plans();
    let res = block_on(merge_local_with(
        src,
        gf(dst),
        false,
        cancellable,
        None,
        hooks(
            NamePolicy::default(),
            copy,
            Rc::new(trash_stage_overwrite),
            &on_merged,
        ),
    ));
    (res, plans.take())
}

#[cfg(feature = "test-support")]
#[test]
fn gio_resource_merge_without_trash_rolls_back_overwritten_files_on_abort()
-> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    register_test_resources();
    let src = || gio::File::for_uri("resource:///io/github/lgse/Strata/icons/scalable");
    let orig = [
        ("actions/strata-arrow-down.svg", "original action"),
        ("apps/io.github.lgse.Strata.svg", "original app"),
        ("stays.txt", "keep"),
    ];

    let root = tempfile::tempdir()?;
    let dst = root.path().join("scalable");
    write_files(&dst, &orig)?;
    let cancel = gio::Cancellable::new();
    let saw_placed = Arc::new(AtomicBool::new(false));
    let mut q = without_trash(qd());
    for (name, rel, old) in [
        (
            "strata-arrow-down.svg",
            "actions/strata-arrow-down.svg",
            b"original action".as_slice(),
        ),
        (
            "io.github.lgse.Strata.svg",
            "apps/io.github.lgse.Strata.svg",
            b"original app".as_slice(),
        ),
    ] {
        let (c2, seen, path) = (cancel.clone(), saw_placed.clone(), dst.join(rel));
        q = q_after(q, Op::Rename, name, 1, move || {
            if fs::read(&path).is_ok_and(|bytes| bytes != old) {
                seen.store(true, Ordering::Release);
                c2.cancel();
            }
        });
    }
    let _s = fq_at(root.path(), q);
    let (res, plans) = merge_gio_with(src(), &dst, real_copy(), cancel);
    let err = res.expect_err("mid-merge cancel must fail");
    let (_, over, placed) = undo_parts(plans);
    assert!(
        saw_placed.load(Ordering::Acquire)
            && was_cancelled(&err)
            && aside_folder(&dst)?.is_none()
            && !has_copy_stage(&dst.join("actions"))?
            && !has_copy_stage(&dst.join("apps"))?
            && over.is_empty()
            && placed.is_empty()
    );
    assert_files(&dst, &orig, "resource cancel rollback")?;

    let root = tempfile::tempdir()?;
    let dst = root.path().join("scalable");
    write_files(&dst, &orig)?;
    let _s = fq_at(
        root.path(),
        q_fail(
            without_trash(Quirks::cifs_posix()),
            Op::SyncData,
            "*",
            0,
            Errno::IO,
        ),
    );
    let (res, _) = merge_gio_with(src(), &dst, real_copy(), gio::Cancellable::new());
    let err = res.expect_err("sync failure must fail merge");
    assert!(
        !err.message()
            .contains("Originals that could not be put back")
            && aside_folder(&dst)?.is_none()
    );
    assert_files(&dst, &orig, "resource sync rollback")?;
    Ok(())
}

fn check_gio_file_and_symlink_rollback(
    label: &str,
    base: Quirks,
    symlinks: bool,
    skip: usize,
) -> Result<(), Box<dyn Error>> {
    let (root, src, dst) = dirs()?;
    write_files(
        &src,
        &[
            ("a.txt", "new a"),
            ("b.txt", "new b"),
            ("new.txt", "created"),
            ("new_sub/c.txt", "nested"),
        ],
    )?;
    write_files(
        &dst,
        &[
            ("a.txt", "old a"),
            ("b.txt", "old b"),
            ("stays.txt", "keep"),
        ],
    )?;
    if symlinks {
        std::os::unix::fs::symlink("new-a", src.join("link_a"))?;
        std::os::unix::fs::symlink("new-b", src.join("link_b"))?;
        std::os::unix::fs::symlink("old-a", dst.join("link_a"))?;
        std::os::unix::fs::symlink("old-b", dst.join("link_b"))?;
    }
    let cancel = gio::Cancellable::new();
    let saw_placed = Arc::new(AtomicBool::new(false));
    let op = if symlinks && label == "sshfs-links" {
        Op::Symlink
    } else {
        Op::Rename
    };
    let mut q = without_trash(base);
    if symlinks {
        for (name, target) in [("link_a", "new-a"), ("link_b", "new-b")] {
            let (c2, seen, path) = (cancel.clone(), saw_placed.clone(), dst.join(name));
            q = q_after(q, op, name, skip, move || {
                if fs::read_link(&path).ok().as_deref() == Some(Path::new(target)) {
                    seen.store(true, Ordering::Release);
                    c2.cancel();
                }
            });
        }
    } else {
        for (name, body) in [
            ("a.txt", b"new a".as_slice()),
            ("b.txt", b"new b".as_slice()),
        ] {
            let (c2, seen, path) = (cancel.clone(), saw_placed.clone(), dst.join(name));
            q = q_after(q, op, name, skip, move || {
                if fs::read(&path).ok().as_deref() == Some(body) {
                    seen.store(true, Ordering::Release);
                    c2.cancel();
                }
            });
        }
    }
    let _s = fq_at(root.path(), q);
    let gio_copy = super::super::super::gio_merge_copy(NamePolicy::default());
    let (res, _) = merge_gio_with(gf(&src), &dst, gio_copy, cancel);
    let err = res.expect_err(label);
    assert!(
        saw_placed.load(Ordering::Acquire)
            && was_cancelled(&err)
            && aside_folder(&dst)?.is_none()
            && !has_copy_stage(&dst)?,
        "{label}: unexpected rollback state, err={:?}",
        err.message()
    );
    assert_files(
        &dst,
        &[
            ("a.txt", "old a"),
            ("b.txt", "old b"),
            ("stays.txt", "keep"),
        ],
        label,
    )?;
    if symlinks {
        assert_eq!(
            fs::read_link(dst.join("link_a"))?,
            Path::new("old-a"),
            "{label}"
        );
        assert_eq!(
            fs::read_link(dst.join("link_b"))?,
            Path::new("old-b"),
            "{label}"
        );
    }
    Ok(())
}

#[test]
fn gio_merge_copy_without_trash_rolls_back_files_symlinks_and_guards_racers()
-> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    for (label, base, symlinks, skip) in [
        ("ext4-files", qd(), false, 1),
        ("exfat-files", Quirks::exfat(), false, 1),
        ("ext4-links", qd(), true, 1),
        ("sshfs-links", Quirks::sshfs(), true, 0),
    ] {
        check_gio_file_and_symlink_rollback(label, base, symlinks, skip)?;
    }

    let (root, src, dst) = dirs()?;
    write_files(&src, &[("a.txt", "new a"), ("b.txt", "new b")])?;
    write_files(&dst, &[("a.txt", "old a"), ("b.txt", "old b")])?;
    let cancel = gio::Cancellable::new();
    let touched = Arc::new(std::sync::Mutex::new(None::<&'static str>));
    let mut q = without_trash(qd());
    for name in ["a.txt", "b.txt"] {
        let (c2, t2, path) = (cancel.clone(), touched.clone(), dst.join(name));
        q = q_after(q, Op::Rename, name, 1, move || {
            let mut slot = t2.lock().expect("ok");
            if slot.is_none() && path.exists() {
                fs::write(&path, b"theirs, longer").expect("write racer");
                *slot = Some(name);
                c2.cancel();
            }
        });
    }
    let _s = fq_at(root.path(), q);
    let gio_copy = super::super::super::gio_merge_copy(NamePolicy::default());
    let (res, _) = merge_gio_with(gf(&src), &dst, gio_copy, cancel);
    let err = res.expect_err("raced rollback must preserve original in aside");
    let aside = aside_folder(&dst)?.ok_or("aside preserved")?;
    let modified = touched.lock().expect("ok").ok_or("modified name")?;
    let other = if modified == "a.txt" {
        "b.txt"
    } else {
        "a.txt"
    };
    let orig_modified = if modified == "a.txt" {
        "old a"
    } else {
        "old b"
    };
    let orig_other = if other == "a.txt" { "old a" } else { "old b" };
    assert!(err.message().contains(&aside) && !has_copy_stage(&dst)?);
    assert_files(
        &dst,
        &[
            (modified, "theirs, longer"),
            (other, orig_other),
            (&format!("{aside}/{modified}"), orig_modified),
        ],
        "raced after place",
    )?;

    let (root, src, dst) = dirs()?;
    write_files(&src, &[("a.txt", "new a"), ("b.txt", "new b")])?;
    write_files(&dst, &[("a.txt", "old a"), ("b.txt", "old b")])?;
    let d2 = dst.clone();
    let _s = fq_at(
        root.path(),
        q_before(without_trash(qd()), Op::Rename, "a.txt", 1, move || {
            fs::write(d2.join("a.txt"), b"racer").expect("write racer");
        }),
    );
    let gio_copy = super::super::super::gio_merge_copy(NamePolicy::default());
    let (res, _) = merge_gio_with(gf(&src), &dst, gio_copy, gio::Cancellable::new());
    let err = res.expect_err("existing racer must fail placement");
    let aside = aside_folder(&dst)?.ok_or("aside preserved")?;
    assert!(err.message().contains(&aside) && !has_copy_stage(&dst)?);
    assert_files(
        &dst,
        &[
            ("a.txt", "racer"),
            ("b.txt", "old b"),
            (&format!("{aside}/a.txt"), "old a"),
        ],
        "raced before place",
    )?;
    Ok(())
}
