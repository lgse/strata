// SPDX-License-Identifier: MIT

use std::sync::atomic::AtomicBool;

use super::*;
use crate::adapters::local_operations::copy_engine;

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
