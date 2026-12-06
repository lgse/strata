// SPDX-License-Identifier: MIT

use std::sync::atomic::AtomicBool;

use super::*;
use crate::adapters::local_operations::{copy_engine, run_blocking};

#[test]
fn cross_manifest_hardlinks_track_ctime_on_ext4_and_cifs_noserverino() -> Result<(), Box<dyn Error>>
{
    let _serial = serial()?;
    let hour = an_hour_ago()?;

    for (case, base, tamper) in [
        ("ext4 unmodified", Quirks::ext4(), false),
        ("ext4 chmod tamper", Quirks::ext4(), true),
        (
            "cifs_noserverino unmodified",
            Quirks::cifs_noserverino(),
            false,
        ),
        (
            "cifs_noserverino chmod tamper",
            Quirks::cifs_noserverino(),
            true,
        ),
    ] {
        let (root, src_dir, dst) = dirs()?;
        let (dir_a, dir_b) = (src_dir.join("dir_a"), src_dir.join("dir_b"));
        fs::create_dir(&dir_a)?;
        fs::create_dir(&dir_b)?;
        let (file_a, file_b) = (dir_a.join("shared.txt"), dir_b.join("shared.txt"));
        fs::write(&file_a, b"shared payload")?;
        set_mode(&file_a, 0o644)?;
        set_times(&file_a, hour, 0)?;
        fs::hard_link(&file_a, &file_b)?;

        let tampered = Arc::new(AtomicBool::new(false));
        let sq = if tamper {
            let (target, probe, flag) =
                (file_b.clone(), root.path().join("probe"), tampered.clone());
            // skip 0 opens dir_b during copy; skip 1 opens dir_b during manifest 2 deletion
            // after manifest 1 has finished unlinking dir_a/shared.txt.
            q_before(base, Op::OpenDir, "dir_b", 1, move || {
                let before = fs::metadata(&target).expect("before");
                wait_later_ctime(&probe, &before);
                set_mode(&target, 0o600).expect("chmod");
                flag.store(true, Ordering::Release);
            })
        } else {
            base
        };
        let _m = fq_pair(&src_dir, sq, &dst, Quirks::ext4());
        let (_op, ev) = paste_moves(97, &dst, &[&dir_a, &dir_b], TC::FailIfExists);
        pump_until_transfer(&ev);
        assert_pasted(&ev, case);
        assert_eq!(fs::read(dst.join("dir_a/shared.txt"))?, b"shared payload");
        assert_eq!(fs::read(dst.join("dir_b/shared.txt"))?, b"shared payload");
        assert!(
            !dir_a.exists(),
            "{case}: first source folder must be removed"
        );
        if tamper {
            assert!(tampered.load(Ordering::Acquire), "{case}: chmod must fire");
            assert!(
                file_b.exists() && (fs::metadata(&file_b)?.mode() & 0o777) == 0o600,
                "{case}: chmod-tampered second hardlink must stay"
            );
            assert_eq!(reported(&ev).kept, [kept(file_b, KC::Changed)], "{case}");
        } else {
            assert!(
                !dir_b.exists() && reported(&ev).kept.is_empty(),
                "{case}: unmodified second hardlink must be deleted, kept={:?}",
                reported(&ev).kept
            );
        }
    }
    Ok(())
}

#[test]
fn top_level_hardlinks_on_cifs_noserverino_are_not_falsely_kept() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let hour = an_hour_ago()?;
    let (_r, src_dir, dst) = dirs()?;
    let (file_a, file_b) = (src_dir.join("a.txt"), src_dir.join("b.txt"));
    fs::write(&file_a, b"linked")?;
    set_times(&file_a, hour, 0)?;
    fs::hard_link(&file_a, &file_b)?;
    let _m = fq_pair(&src_dir, Quirks::cifs_noserverino(), &dst, Quirks::ext4());
    let (_op, ev) = paste_moves(98, &dst, &[&file_a, &file_b], TC::FailIfExists);
    pump_until_transfer(&ev);
    assert_pasted(&ev, "cifs_noserverino top-level hardlinks");
    assert!(
        !file_a.exists()
            && !file_b.exists()
            && reported(&ev).kept.is_empty()
            && fs::read(dst.join("a.txt"))? == b"linked"
            && fs::read(dst.join("b.txt"))? == b"linked",
        "top-level hardlinks on cifs_noserverino must both be deleted, kept={:?}",
        reported(&ev).kept
    );
    Ok(())
}

#[test]
fn left_after_removing_refuses_intermediate_symlink_traversal() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let hour = an_hour_ago()?;

    for (case, quirks) in [
        ("cifs_noserverino", Quirks::cifs_noserverino()),
        ("ext4", Quirks::ext4()),
    ] {
        let root = tempfile::tempdir()?;
        let src_dir = root.path().join("source");
        let outside = root.path().join("outside");
        let folder = src_dir.join("folder");
        let sub = folder.join("sub");
        fs::create_dir_all(&sub)?;
        fs::create_dir_all(&outside)?;

        let (link_a, link_b, link_c) = (folder.join("a"), sub.join("b"), src_dir.join("c"));
        fs::write(&link_a, b"secret")?;
        set_times(&link_a, hour, 0)?;
        fs::hard_link(&link_a, &link_b)?;
        fs::hard_link(&link_a, &link_c)?;

        let swapped = Arc::new(AtomicBool::new(false));
        let (sub_src, sub_out, flag) = (sub.clone(), outside.join("real_sub"), swapped.clone());
        let sq = q_before(quirks, Op::OpenDir, "folder", 1, move || {
            fs::rename(&sub_src, &sub_out).expect("move sub outside");
            symlink(&sub_out, &sub_src).expect("symlink sub to outside");
            flag.store(true, Ordering::Release);
        });
        let _s = fq_at(&src_dir, sq);

        let cancel = gio::Cancellable::new();
        let manifest_folder = block_on(copy_engine::snapshot(folder.clone(), &cancel))?;
        let manifest_c = block_on(copy_engine::snapshot(link_c.clone(), &cancel))?;
        let unlinks = Arc::new(copy_engine::Unlinks::default());

        let (kept_folder, res_folder) = block_on(copy_engine::delete_unchanged_sources(
            manifest_folder,
            unlinks.clone(),
            &cancel,
        ));
        res_folder?;
        assert!(
            swapped.load(Ordering::Acquire) && !link_a.exists(),
            "{case}"
        );
        assert!(outside.join("real_sub/b").exists(), "{case}");
        assert!(
            kept_folder
                .iter()
                .any(|(path, cause)| path == Path::new("folder/sub") && *cause == KC::Changed),
            "{case}: symlinked folder/sub must be kept as Changed, got {kept_folder:?}"
        );

        let (kept_c, res_c) = block_on(copy_engine::delete_unchanged_sources(
            manifest_c, unlinks, &cancel,
        ));
        res_c?;
        assert!(
            link_c.exists() && kept_c == [(PathBuf::from("c"), KC::Changed)],
            "{case}: left_after_removing must not traverse symlink to outside/real_sub/b; \
             link_c.exists()={}, kept_c={kept_c:?}",
            link_c.exists()
        );
    }
    Ok(())
}

#[test]
fn unlinks_clean_up_on_copy_gone_and_dropped_manifest() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let hour = an_hour_ago()?;
    let cancel = gio::Cancellable::new();
    let (_r, src_dir, dst) = dirs()?;
    let (file_a, file_b) = (src_dir.join("a.txt"), src_dir.join("b.txt"));
    fs::write(&file_a, b"linked")?;
    set_times(&file_a, hour, 0)?;
    fs::hard_link(&file_a, &file_b)?;
    let _m = fq_pair(&src_dir, Quirks::ext4(), &dst, Quirks::ext4());
    let unlinks = Arc::new(copy_engine::Unlinks::default());

    // 1. CopyGone early return in manifest::delete unregisters its links.
    let copied = block_on(copy_engine::copy_local(
        file_a,
        copy_engine::Destination::New(dst.join("a.txt"), Taken::Fail),
        copy_engine::Options {
            manifest: true,
            unlinks: Some(unlinks.clone()),
            ..copy_engine::Options::default()
        },
        None,
        &cancel,
    ))?;
    let mut manifest = copied.manifest.ok_or("expected manifest")?;
    unlinks.register_manifest(&mut manifest);
    assert_eq!(unlinks.linked_entries_for_test(), 1);
    fs::remove_file(dst.join("a.txt"))?;
    let (kept, res) = block_on(copy_engine::delete_unchanged_sources(
        manifest,
        unlinks.clone(),
        &cancel,
    ));
    res?;
    assert_eq!(kept, [(PathBuf::from("a.txt"), KC::CopyGone)]);
    assert_eq!(
        unlinks.linked_entries_for_test(),
        0,
        "CopyGone must unregister its manifest from Unlinks"
    );

    // 2. Dropping a registered Manifest (e.g. failed flush / aborted move) unregisters via RAII.
    let copied = block_on(copy_engine::copy_local(
        file_b,
        copy_engine::Destination::New(dst.join("b.txt"), Taken::Fail),
        copy_engine::Options {
            manifest: true,
            unlinks: Some(unlinks.clone()),
            ..copy_engine::Options::default()
        },
        None,
        &cancel,
    ))?;
    let mut manifest = copied.manifest.ok_or("expected manifest")?;
    unlinks.register_manifest(&mut manifest);
    assert_eq!(unlinks.linked_entries_for_test(), 1);
    block_on(run_blocking(move || {
        drop(manifest);
        Ok(())
    }))?;
    assert_eq!(
        unlinks.linked_entries_for_test(),
        0,
        "dropping a Manifest without deleting must unregister from Unlinks"
    );
    Ok(())
}

#[test]
fn remove_placed_unregisters_on_compare_and_not_found_exits() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let hour = an_hour_ago()?;
    let cancel = gio::Cancellable::new();
    let unlinks = Arc::new(copy_engine::Unlinks::default());
    let root = tempfile::tempdir()?;
    let (sub_a, sub_b) = (root.path().join("sub_a"), root.path().join("sub_b"));
    fs::create_dir(&sub_a)?;
    fs::create_dir(&sub_b)?;
    let (p_a, p_b) = (sub_a.join("x"), sub_b.join("x"));
    fs::write(&p_a, b"placed")?;
    set_times(&p_a, hour, 0)?;
    fs::hard_link(&p_a, &p_b)?;

    let budget = copy_engine::placed_budget();
    let snap_a =
        block_on(copy_engine::placed(p_a.clone(), budget.clone(), &cancel)).ok_or("placed a")?;
    let snap_b = block_on(copy_engine::placed(p_b.clone(), budget, &cancel)).ok_or("placed b")?;
    let guards = block_on(copy_engine::register_placed_links(
        vec![
            (Location::local(&p_a), p_a.clone(), snap_a.clone()),
            (Location::local(&p_b), p_b.clone(), snap_b.clone()),
        ],
        unlinks.clone(),
    ));
    assert_eq!(unlinks.linked_entries_for_test(), 2);

    fs::write(&p_a, b"tampered")?;
    let removed_a = block_on(copy_engine::remove_placed(
        p_a,
        snap_a,
        unlinks.clone(),
        &cancel,
    ));
    removed_a.result?;
    assert!(!removed_a.kept.is_empty());
    assert_eq!(
        unlinks.linked_entries_for_test(),
        1,
        "remove_placed must unregister when compare keeps the item"
    );

    fs::remove_dir_all(&sub_b)?;
    let removed_b = block_on(copy_engine::remove_placed(
        p_b,
        snap_b,
        unlinks.clone(),
        &cancel,
    ));
    removed_b.result?;
    assert_eq!(
        unlinks.linked_entries_for_test(),
        0,
        "remove_placed must unregister when parent is NotFound"
    );
    block_on(run_blocking(move || {
        drop(guards);
        Ok(())
    }))?;
    Ok(())
}

const NESTED_MOUNT_HARDLINK_CHILD: &str = "STRATA_TEST_NESTED_MOUNT_HARDLINK";

#[test]
fn left_after_removing_tracks_hardlinks_inside_nested_mount() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let unshare_ok = std::process::Command::new("unshare")
        .args(["-Ur", "-m", "true"])
        .status()
        .is_ok_and(|status| status.success());
    if !unshare_ok {
        return Ok(());
    }
    let inner =
        "adapters::local_operations::tests::moves::hardlinks::nested_mount_hardlinks_in_namespace";
    let out = std::process::Command::new("unshare")
        .args(["-Ur", "-m", "--"])
        .arg(std::env::current_exe()?)
        .args([inner, "--exact", "--ignored", "--test-threads=1"])
        .env(NESTED_MOUNT_HARDLINK_CHILD, "1")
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
#[ignore = "run by left_after_removing_tracks_hardlinks_inside_nested_mount"]
fn nested_mount_hardlinks_in_namespace() -> Result<(), Box<dyn Error>> {
    if std::env::var_os(NESTED_MOUNT_HARDLINK_CHILD).is_none() {
        return Ok(());
    }
    let _serial = serial()?;
    let hour = an_hour_ago()?;
    let root = tempfile::tempdir()?;
    let folder = root.path().join("folder");
    let submount = folder.join("submount");
    fs::create_dir_all(&submount)?;
    let status = std::process::Command::new("mount")
        .args(["-t", "tmpfs", "tmpfs"])
        .arg(&submount)
        .status()?;
    assert!(status.success(), "mount tmpfs failed: {status}");
    struct Umount(PathBuf);
    impl Drop for Umount {
        fn drop(&mut self) {
            let _ = std::process::Command::new("umount").arg(&self.0).status();
        }
    }
    let _umount = Umount(submount.clone());

    let (link_a, link_b) = (submount.join("a"), submount.join("b"));
    fs::write(&link_a, b"nested")?;
    set_times(&link_a, hour, 0)?;
    fs::hard_link(&link_a, &link_b)?;

    let cancel = gio::Cancellable::new();
    let manifest = block_on(copy_engine::snapshot(folder, &cancel))?;
    let unlinks = Arc::new(copy_engine::Unlinks::default());
    let (kept, res) = block_on(copy_engine::delete_unchanged_sources(
        manifest,
        unlinks.clone(),
        &cancel,
    ));
    res?;
    assert!(
        !link_a.exists() && !link_b.exists(),
        "both hardlinks inside nested mount must be deleted, kept={kept:?}"
    );
    assert!(
        !kept.iter().any(|(_, cause)| *cause == KC::Changed),
        "neither hardlink inside nested mount may be falsely kept as Changed, kept={kept:?}"
    );
    assert_eq!(unlinks.linked_entries_for_test(), 0);
    Ok(())
}

fn colliding_hardlink_folder(src_dir: &Path, hour: u64) -> io::Result<PathBuf> {
    let folder = src_dir.join("folder");
    fs::create_dir(&folder)?;
    let (upper, lower) = (folder.join("Note.txt"), folder.join("note.txt"));
    fs::write(&upper, b"linked payload")?;
    set_times(&upper, hour, 0)?;
    fs::hard_link(&upper, &lower)?;
    Ok(folder)
}

fn race_placeholder_unlink(
    mut dq: Quirks,
    moved: &Path,
) -> (Quirks, Arc<std::sync::Mutex<Option<&'static str>>>) {
    let raced = Arc::new(std::sync::Mutex::new(None::<&'static str>));
    for name in ["Note.txt", "note.txt"] {
        let (target, flag) = (moved.join(name), raced.clone());
        dq = q_after(dq, Op::Unlink, name, 0, move || {
            let mut slot = flag.lock().expect("lock");
            if slot.is_none() {
                fs::write(&target, b"concurrent arrival").expect("write concurrent arrival");
                *slot = Some(name);
            }
        });
    }
    (dq, raced)
}

#[test]
fn renumbered_claimed_hardlink_in_direct_folder_passes_ownership_stays()
-> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let hour = an_hour_ago()?;
    for (case, link_fallback) in [("hardlink", false), ("copy fallback", true)] {
        let (_r, src_dir, dst) = dirs()?;
        let folder = colliding_hardlink_folder(&src_dir, hour)?;
        let moved = dst.join("folder");
        let mut dq = q_mt("fuse.testfs", "rw");
        if link_fallback {
            dq = q_fail(dq, Op::Link, "Note (1).txt", 0, Errno::MLINK);
            dq = q_fail(dq, Op::Link, "note (1).txt", 0, Errno::MLINK);
        }
        let (dq, raced) = race_placeholder_unlink(dq, &moved);
        let _s = fq_at(&src_dir, Quirks::ext4());
        let d_scope = fq_at(&dst, dq);

        let ev = run_move(&dst, &folder, TC::FailIfExists);
        assert_pasted(&ev, case);
        assert!(
            d_scope
                .calls()
                .iter()
                .any(|call| call.op == Op::Mkdir && call.names.iter().any(|name| name == "folder"))
                && !d_scope.used_name(".strata-copy-*"),
            "{case}: expected live direct_folder without folder staging"
        );
        let raced_name = raced
            .lock()
            .expect("lock")
            .expect("claimed hardlink placeholder unlink hook must fire");
        let (first_name, renumbered_name) = if raced_name == "note.txt" {
            ("Note.txt", "note (1).txt")
        } else {
            ("note.txt", "Note (1).txt")
        };

        assert!(
            !folder.exists() && reported(&ev).kept.is_empty(),
            "{case}: source must be deleted without spurious CopyGone, kept={:?}",
            reported(&ev).kept
        );
        assert_eq!(
            fs::read(moved.join(raced_name))?,
            b"concurrent arrival",
            "{case}: concurrent arrival at {raced_name} must remain untouched"
        );
        let (first_path, renumbered_path) = (moved.join(first_name), moved.join(renumbered_name));
        assert_eq!(fs::read(&first_path)?, b"linked payload", "{case}");
        assert_eq!(fs::read(&renumbered_path)?, b"linked payload", "{case}");
        let (first_ino, renumbered_ino, concurrent_ino) = (
            fs::metadata(&first_path)?.ino(),
            fs::metadata(&renumbered_path)?.ino(),
            fs::metadata(moved.join(raced_name))?.ino(),
        );
        assert_eq!(
            first_ino == renumbered_ino,
            !link_fallback,
            "{case}: unexpected destination inode sharing"
        );
        assert_ne!(first_ino, concurrent_ino, "{case}");
        assert_ne!(renumbered_ino, concurrent_ino, "{case}");
    }
    Ok(())
}

#[test]
fn failed_claimed_hardlink_cleanup_preserves_concurrent_arrival_with_reused_inode()
-> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let hour = an_hour_ago()?;
    let (_r, src_dir, dst) = dirs()?;
    let folder = colliding_hardlink_folder(&src_dir, hour)?;
    let moved = dst.join("folder");
    let mut dq = Quirks {
        no_birth_time: true,
        reused_inodes: Some("*"),
        ..q_mt("fuse.testfs", "rw")
    };
    dq = q_fail(dq, Op::Link, "Note (1).txt", 0, Errno::NOSPC);
    dq = q_fail(dq, Op::Link, "note (1).txt", 0, Errno::NOSPC);
    let (dq, raced) = race_placeholder_unlink(dq, &moved);
    let _s = fq_at(&src_dir, Quirks::ext4());
    let d_scope = fq_at(&dst, dq);

    let ev = run_move(&dst, &folder, TC::FailIfExists);
    let raced_name = raced
        .lock()
        .expect("lock")
        .expect("claimed hardlink placeholder unlink hook must fire");
    let unlinks: Vec<_> = d_scope
        .calls()
        .into_iter()
        .filter(|call| call.op == Op::Unlink && call.names.iter().any(|n| n == raced_name))
        .collect();
    assert_eq!(
        unlinks.len(),
        1,
        "direct_folder cleanup must not unlink {raced_name} again after links::make unlinked its placeholder; calls={unlinks:?}"
    );
    assert!(
        matches!(
            terminal_transfer(&ev.borrow()),
            Some(OperationEvent::TransferFailed { .. })
        ),
        "expected failed move on ENOSPC, got {:?}",
        ev.borrow()
    );
    assert_eq!(
        fs::read(moved.join(raced_name))?,
        b"concurrent arrival",
        "direct_folder cleanup must not delete concurrent arrival at {raced_name} after placeholder unlink"
    );
    assert!(
        folder.join("Note.txt").exists() && folder.join("note.txt").exists(),
        "source files must remain intact on failed move"
    );
    Ok(())
}

#[test]
fn failed_placeholder_unlink_os_error_keeps_placeholder_in_created_for_rollback()
-> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let hour = an_hour_ago()?;
    let (_r, src_dir, dst) = dirs()?;
    let folder = src_dir.join("folder");
    fs::create_dir(&folder)?;
    let (upper, lower) = (folder.join("noteA.txt"), folder.join("notea.txt"));
    fs::write(&upper, b"linked payload")?;
    set_times(&upper, hour, 0)?;
    fs::hard_link(&upper, &lower)?;

    let moved = dst.join("folder");
    let dq = q_fail(
        q_mt("fuse.testfs", "rw"),
        Op::Unlink,
        "note*",
        0,
        Errno::BUSY,
    );
    let _s = fq_at(&src_dir, Quirks::ext4());
    let d_scope = fq_at(&dst, dq);

    let ev = run_move(&dst, &folder, TC::FailIfExists);
    assert!(
        matches!(
            terminal_transfer(&ev.borrow()),
            Some(OperationEvent::TransferFailed { .. })
        ),
        "expected failed move on EBUSY placeholder unlink, got {:?}",
        ev.borrow()
    );
    assert!(
        d_scope
            .calls()
            .iter()
            .any(|call| call.op == Op::Mkdir && call.names.iter().any(|name| name == "folder"))
            && !d_scope.used_name(".strata-copy-*"),
        "expected live direct_folder without folder staging"
    );
    assert!(
        !moved.exists(),
        "direct_folder rollback must remove the still-present placeholder and destination folder"
    );
    assert!(
        upper.exists() && lower.exists(),
        "source files must remain intact on failed move"
    );
    Ok(())
}
