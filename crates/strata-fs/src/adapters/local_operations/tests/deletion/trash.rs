// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn trash_identity_roundtrip_raced_swaps_and_noop_trash() {
    crate::test_support::isolated_test(
        "adapters::local_operations::tests::deletion::trash::trash_identity_roundtrip_raced_swaps_and_noop_trash",
        || {
            for perm in [false, true] {
                let root = tempfile::tempdir().expect("ok");
                let dir = root.path().join("folder");
                fs::create_dir(&dir).expect("ok");
                let id = numbers_at(&dir);
                let ev = delete_and_wait(vec![directory_entry(&dir)], perm);
                assert!(matches!(ev.last(), Some(OperationEvent::Deleted { .. })));
                assert_eq!(
                    trashed_items(&ev),
                    if perm {
                        vec![]
                    } else {
                        vec![(Location::local(&dir), id)]
                    }
                );
                if let Some(trashed) = ev.iter().find_map(|e| match e {
                    OperationEvent::ItemTrashed { identity, .. } => Some(*identity),
                    _ => None,
                }) {
                    let rev = Rc::new(RefCell::new(Vec::new()));
                    let em = rev.clone();
                    let req = RestoreRequest {
                        id: OperationRequestId(96),
                        source: RestoreSource::OriginalLocations {
                            locations: vec![Location::local(&dir)],
                            originals: HashMap::new(),
                        },
                    };
                    let _r = LocalOperationProvider
                        .restore(req, Rc::new(move |e| em.borrow_mut().push(e)));
                    wait_for_restore(&rev);
                    assert!(rev.borrow().iter().any(|e| matches!(e, OperationEvent::ItemRestored { location, identity, .. } if *location == Location::local(&dir) && identity.unchanged(&trashed))));
                }
            }

            for (preset, aside_first, arrival_won) in [
                (Quirks::ext4 as Preset, false, true),
                (Quirks::sshfs, true, true),
                (Quirks::nfs3, false, false),
            ] {
                let root = tempfile::tempdir().expect("ok");
                let (item, arr, aside) = (
                    root.path().join("r.txt"),
                    root.path().join("a.txt"),
                    root.path().join("r~"),
                );
                fs::write(&item, b"c").expect("ok");
                fs::write(&arr, b"a").expect("ok");
                let (checked, arrived) = (numbers_at(&item), numbers_at(&arr));
                let ic = item.clone();
                let racer: Racer = Box::new(move || {
                    if aside_first {
                        fs::rename(&ic, &aside).expect("ok");
                    }
                    fs::rename(&arr, &ic).expect("ok");
                });
                let _q = FsQuirks::install(
                    root.path(),
                    Quirks {
                        before: vec![(Op::Trash, "r.txt", 0, racer)],
                        ..preset()
                    },
                );
                let ev = delete_and_wait(vec![file_entry(&item)], false);
                assert_eq!(
                    trashed_items(&ev),
                    [(
                        Location::local(&item),
                        if arrival_won { arrived } else { checked }
                    )]
                );
            }

            for (trash, preset, evict_on) in [
                (Trash::FalseWithoutError, Quirks::default as Preset, false),
                (Trash::SucceedsWithoutMoving, Quirks::vfat, true),
            ] {
                let root = tempfile::tempdir().expect("ok");
                let dir = root.path().join("folder");
                fs::create_dir(&dir).expect("ok");
                let evicted = Arc::new(Mutex::new(None));
                let (p, out) = (dir.clone(), evicted.clone());
                let after = evict_on
                    .then(|| {
                        (
                            Op::Trash,
                            "folder",
                            0,
                            Box::new(move || *out.lock().expect("ok") = Some(fs_quirks::evict(&p)))
                                as Racer,
                        )
                    })
                    .into_iter()
                    .collect();
                let _q = FsQuirks::install(
                    root.path(),
                    Quirks {
                        trash,
                        after,
                        ..preset()
                    },
                );
                let ev = delete_and_wait(vec![directory_entry(&dir)], false);
                assert!(
                    matches!(ev.last(), Some(OperationEvent::CompletedWithErrors { deleted_locations, retryable_locations, .. }) if deleted_locations.is_empty() && retryable_locations == &[Location::local(&dir)])
                );
                assert!(
                    trashed_items(&ev).is_empty()
                        && dir.is_dir()
                        && *evicted.lock().expect("ok") == evict_on.then_some(false)
                );
            }
        },
    );
}

#[test]
fn verified_trash_learns_fuse_refusals_and_cleans_leftovers_on_both_worker_routes() {
    use crate::adapters::trash_support::{self, TrashFailure, UnsupportedReason};
    const NAME: &str = "adapters::local_operations::tests::deletion::trash::verified_trash_learns_fuse_refusals_and_cleans_leftovers_on_both_worker_routes";
    crate::test_support::isolated_test(NAME, || {
        let Some((_home, volume)) = crate::test_support::distinct_device_dirs(NAME) else {
            return;
        };
        for synchronous in [false, true] {
            for trash in [
                Trash::FalseWithoutError,
                Trash::SucceedsWithoutMoving,
                Trash::ProtocolRefused,
            ] {
                let root = tempfile::TempDir::new_in(volume.path()).expect("ok");
                let dir = root.path().join("folder");
                fs::create_dir(&dir).expect("ok");
                fs::write(dir.join("keep"), b"keep").expect("ok");
                let lo = trash_support::tests::leftover_trash(root.path());
                let lo_c = lo.clone();
                let racer: Racer = Box::new(move || {
                    fs::create_dir_all(lo_c.join("files")).expect("ok");
                    fs::create_dir_all(lo_c.join("info")).expect("ok");
                });
                let _q = FsQuirks::install(
                    root.path(),
                    Quirks {
                        trash,
                        before: vec![(Op::Trash, "folder", 0, racer)],
                        ..Quirks::default()
                    },
                );
                crate::adapters::volume::set_mountinfo_for_isolated_test(Some(format!(
                    "9001 1 0:91 / {} rw - fuse.sshfs f rw\n",
                    root.path().display()
                )));
                let ctx = glib::MainContext::default();
                let res = if !synchronous {
                    ctx.block_on(trash_support::trash_with_cleanup(
                        &gio::File::for_path(&dir),
                        &gio::Cancellable::new(),
                    ))
                    .map(drop)
                } else {
                    let p = dir.clone();
                    ctx.block_on(super::super::super::run_blocking(move || {
                        let parent =
                            open_local_parent_directory(p.parent().expect("ok")).expect("ok");
                        let at =
                            super::super::super::Entry::new(&parent, p.file_name().expect("ok"));
                        let st = super::super::super::fs().stat(at, false).expect("ok");
                        Ok(super::super::super::trash::trash_verified(
                            at,
                            &p,
                            &st,
                            &gio::Cancellable::new(),
                        )
                        .map(drop))
                    }))
                    .expect("ok")
                };
                let want = if matches!(trash, Trash::ProtocolRefused) {
                    UnsupportedReason::FuseRefused
                } else {
                    UnsupportedReason::Reported
                };
                assert_eq!(
                    res.expect_err("err").failure,
                    TrashFailure::Unsupported(want)
                );
                assert_eq!(
                    trash_support::unsupported_reason_for(&dir).map(|(_, r)| r),
                    Some(want)
                );
                assert!(!lo.exists() && fs::read(dir.join("keep")).expect("ok") == b"keep");
                trash_support::forget_all();
                crate::adapters::volume::set_mountinfo_for_isolated_test(None);
            }
        }
    });
}

#[test]
fn permanent_delete_of_trash_item_treats_already_removed_entries_as_deleted() {
    let root = tempfile::tempdir().expect("ok");
    let (present, non_empty, gone) = (
        root.path().join("p"),
        root.path().join("ne"),
        root.path().join("g"),
    );
    fs::write(&present, b"k").expect("ok");
    fs::create_dir(&non_empty).expect("ok");
    fs::write(non_empty.join("c"), b"s").expect("ok");
    crate::test_support::PrivateContext::new().block_on(async {
        let (act, can) = (gio::Cancellable::new(), gio::Cancellable::new());
        can.cancel();
        let (del, res) = (
            super::super::super::deletion::delete_trash_item,
            super::super::super::deletion::resolve_trash_delete,
        );
        let fail = || glib::Error::new(gio::IOErrorEnum::Failed, "expunge");
        del(&gio::File::for_path(&gone), &act).await.expect("ok");
        assert!(
            del(&gio::File::for_path(&non_empty), &act)
                .await
                .expect_err("err")
                .matches(gio::IOErrorEnum::NotEmpty)
        );
        res(&gio::File::for_path(&gone), Err(fail()), &act)
            .await
            .expect("ok");
        assert!(
            res(&gio::File::for_path(&present), Err(fail()), &act)
                .await
                .expect_err("err")
                .matches(gio::IOErrorEnum::Failed)
        );
        assert!(
            res(&gio::File::for_path(&gone), Err(fail()), &can)
                .await
                .expect_err("err")
                .matches(gio::IOErrorEnum::Cancelled)
        );
    });
}
