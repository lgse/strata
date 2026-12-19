// SPDX-License-Identifier: MIT

use super::*;

fn assert_guarded_failure(events: &[OperationEvent]) {
    assert!(trashed_items(events).is_empty());
    assert!(matches!(
        events.last(),
        Some(OperationEvent::CompletedWithErrors {
            deleted_locations,
            retryable_locations,
            has_non_retryable_failures: true,
            blocker: None,
            ..
        }) if deleted_locations.is_empty() && retryable_locations.is_empty()
    ));
}

#[test]
fn checked_trash_refuses_an_unverifiable_remote_id_at_dispatch() {
    use crate::services::{ExpectedSource, SourceIdentity};
    let uri = "resource:///strata-tests/missing";
    let expected = ExpectedSource {
        key: Location::uri(uri),
        folder: false,
        link: false,
        identity: SourceIdentity::Remote("resource".into(), "volume".into(), "original".into()),
    };
    let result = crate::test_support::PrivateContext::new().block_on(
        super::super::super::trash::trash_target(
            &gio::File::for_uri(uri),
            Some(expected),
            &gio::Cancellable::new(),
            &Deadline::default(),
        ),
    );
    assert_eq!(
        result.expect_err("missing identity").message(),
        super::super::super::probes::source_error().message()
    );
}

#[test]
fn checked_trash_never_offers_a_permanent_retry_on_refusal() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let root = tempfile::tempdir()?;
    let item = root.path().join("item");
    fs::write(&item, "keep")?;
    let q = FsQuirks::install(
        root.path(),
        Quirks {
            trash: Trash::Refused,
            ..Quirks::ext4()
        },
    );
    let entry = file_entry(&item);
    let expected = capture_source(&entry);
    assert_guarded_failure(&delete_checked(vec![entry.clone()], false, Some(expected)));
    let ordinary = delete_and_wait(vec![entry], false);
    assert!(matches!(
        ordinary.last(),
        Some(OperationEvent::CompletedWithErrors { retryable_locations, .. })
            if retryable_locations == &[Location::local(&item)]
    ));
    assert_eq!(q.count(Op::Trash), 2);
    assert_eq!(fs::read(&item)?, b"keep");
    Ok(())
}

#[test]
fn checked_trash_rejects_swaps_while_pinning_and_at_dispatch() {
    const NAME: &str = "adapters::local_operations::tests::deletion::trash::checked_trash_rejects_swaps_while_pinning_and_at_dispatch";
    crate::test_support::isolated_test(NAME, || {
        for op in [None, Some(Op::OpenAt), Some(Op::Trash)] {
            let root = tempfile::tempdir().expect("root");
            let path = root.path().join("item");
            let saved = root.path().join("saved");
            fs::write(&path, "original").expect("write");
            let entry = file_entry(&path);
            let (item, aside) = (path.clone(), saved.clone());
            let swap: Racer = Box::new(move || {
                fs::rename(&item, &aside).expect("save original");
                fs::write(&item, "replacement").expect("replace");
            });
            let q = FsQuirks::install(
                root.path(),
                Quirks {
                    before: op.map(|op| (op, "item", 0, swap)).into_iter().collect(),
                    ..Quirks::ext4()
                },
            );
            let expected = capture_source(&entry);
            let original = numbers_at(&path);
            let events = delete_checked(vec![entry], false, Some(expected));
            if op.is_none() {
                assert_eq!(trashed_items(&events), [(Location::local(&path), original)]);
                assert!(!path.exists());
                continue;
            }
            if op == Some(Op::OpenAt) {
                assert_eq!(
                    q.count(Op::Trash),
                    0,
                    "reject the wrong pin before dispatch"
                );
            }
            assert_eq!(fs::read(&saved).expect("saved original"), b"original");
            assert_eq!(
                fs::read(&path).expect("untouched replacement"),
                b"replacement"
            );
            assert_guarded_failure(&events);
        }
    });
}

#[test]
fn checked_trash_revalidates_the_full_path_on_deferred_folder_retry() {
    const NAME: &str = "adapters::local_operations::tests::deletion::trash::checked_trash_revalidates_the_full_path_on_deferred_folder_retry";
    crate::test_support::isolated_test(NAME, || {
        for swap_parent in [false, true] {
            let root = tempfile::tempdir().expect("root");
            let parent = root.path().join("parent");
            let folder = parent.join("folder");
            let saved = root.path().join("saved");
            fs::create_dir_all(&folder).expect("folder");
            fs::write(folder.join("original"), "keep").expect("original");
            let entry = directory_entry(&folder);
            let (item, aside) = (folder.clone(), saved.clone());
            let swap: Racer = Box::new(move || {
                fs::rename(&parent, &aside).expect("save parent");
                fs::create_dir_all(&item).expect("replace folder");
                fs::write(item.join("replacement"), "new").expect("replace");
            });
            let q = FsQuirks::install(
                root.path(),
                Quirks {
                    fail: vec![(Op::Trash, "folder", 0, rustix::io::Errno::ACCESS)],
                    before: swap_parent
                        .then_some((Op::Trash, "folder", 1, swap))
                        .into_iter()
                        .collect(),
                    ..Quirks::cifs()
                },
            );
            let expected = capture_source(&entry);
            let events = delete_checked(vec![entry], false, Some(expected));
            assert_eq!(q.count(Op::Trash), 2);
            if swap_parent {
                assert_eq!(
                    fs::read(saved.join("folder/original")).expect("saved"),
                    b"keep"
                );
                assert_eq!(
                    fs::read(folder.join("replacement")).expect("untouched"),
                    b"new"
                );
                assert_guarded_failure(&events);
            } else {
                assert!(matches!(
                    events.last(),
                    Some(OperationEvent::Deleted { .. })
                ));
                assert!(!folder.exists());
            }
        }
    });
}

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
                let attempt = || {
                    if !synchronous {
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
                            let at = super::super::super::Entry::new(
                                &parent,
                                p.file_name().expect("ok"),
                            );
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
                    }
                };
                let want = if matches!(trash, Trash::ProtocolRefused) {
                    UnsupportedReason::FuseRefused
                } else {
                    UnsupportedReason::Reported
                };
                // `ProtocolRefused` answers `Io::Failed`, which removes nothing without Trash
                // until the mount has repeated it and is known to lack one.
                if want == UnsupportedReason::FuseRefused {
                    for _ in 0..2 {
                        assert_eq!(attempt().expect_err("err").failure, TrashFailure::Other);
                    }
                }
                let res = attempt();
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

fn trashinfo_bytes(
    path_bytes: &[u8],
    date: &[u8],
    extra_line: Option<&[u8]>,
    crlf: bool,
) -> Vec<u8> {
    let eol: &[u8] = if crlf { b"\r\n" } else { b"\n" };
    let mut out = Vec::new();
    out.extend_from_slice(b"[Trash Info]");
    out.extend_from_slice(eol);
    if let Some(extra) = extra_line {
        out.extend_from_slice(extra);
        out.extend_from_slice(eol);
    }
    out.extend_from_slice(b"Path=");
    out.extend_from_slice(path_bytes);
    out.extend_from_slice(eol);
    out.extend_from_slice(b"DeletionDate=");
    out.extend_from_slice(date);
    out.extend_from_slice(eol);
    out
}

fn write_trash_pair(trash: &Path, entry_name: &[u8], body: &[u8], info_bytes: &[u8]) -> PathBuf {
    use std::os::unix::ffi::OsStrExt;
    let file_path = trash
        .join("files")
        .join(std::ffi::OsStr::from_bytes(entry_name));
    fs::write(&file_path, body).expect("file");
    let mut info_name = entry_name.to_vec();
    info_name.extend_from_slice(b".trashinfo");
    fs::write(
        trash
            .join("info")
            .join(std::ffi::OsStr::from_bytes(&info_name)),
        info_bytes,
    )
    .expect("info");
    file_path
}

fn trashed_instead_off_main(
    roots: Vec<(PathBuf, Option<PathBuf>)>,
    path: &Path,
) -> Option<(u64, u64)> {
    let path = path.to_owned();
    std::thread::spawn(move || {
        super::super::super::trash::trashed_instead_in(&roots, &path).map(numbers)
    })
    .join()
    .expect("trashed_instead thread")
}

#[test]
fn raced_swap_trash_finds_arrival_across_index_gaps_and_non_utf8_trashinfo() {
    use std::os::unix::ffi::OsStrExt;
    const NAME: &str = "adapters::local_operations::tests::deletion::trash::raced_swap_trash_finds_arrival_across_index_gaps_and_non_utf8_trashinfo";
    crate::test_support::isolated_test(NAME, || {
        let trash = glib::user_data_dir().join("Trash");
        fs::create_dir_all(trash.join("files")).expect("files");
        fs::create_dir_all(trash.join("info")).expect("info");

        let root = tempfile::tempdir().expect("ok");
        let (item, arr) = (root.path().join("report.txt"), root.path().join("arr.txt"));
        fs::write(&item, b"original").expect("ok");
        fs::write(&arr, b"arrived").expect("ok");
        let arrived = numbers_at(&arr);
        let old_info = trashinfo_bytes(
            item.as_os_str().as_bytes(),
            b"2020-01-01T00:00:00",
            None,
            false,
        );
        for seeded in [b"report.txt".as_slice(), b"report.2.txt", b"report.txt.2"] {
            write_trash_pair(&trash, seeded, b"old", &old_info);
        }
        let ic = item.clone();
        let swap: Racer = Box::new(move || fs::rename(&arr, &ic).expect("ok"));
        let trash_gap = trash.clone();
        let make_gap: Racer = Box::new(move || {
            for gap in ["report.2.txt", "report.txt.2"] {
                let _ = fs::remove_file(trash_gap.join("files").join(gap));
                let _ = fs::remove_file(trash_gap.join("info").join(format!("{gap}.trashinfo")));
            }
        });
        let _q = FsQuirks::install(
            root.path(),
            Quirks {
                before: vec![(Op::Trash, "report.txt", 0, swap)],
                after: vec![(Op::Trash, "report.txt", 0, make_gap)],
                ..Quirks::ext4()
            },
        );
        assert_eq!(
            trashed_items(&delete_and_wait(vec![file_entry(&item)], false)),
            [(Location::local(&item), arrived)],
            "gap in numbered .trashinfo must not return older index 1"
        );

        let root2 = tempfile::tempdir().expect("ok");
        let raw_name = std::ffi::OsStr::from_bytes(b"bad\xff.txt");
        let (item2, arr2) = (root2.path().join(raw_name), root2.path().join("arr2.txt"));
        fs::write(&item2, b"original").expect("ok");
        fs::write(&arr2, b"arrived-raw").expect("ok");
        let arrived2 = numbers_at(&arr2);
        let ic2 = item2.clone();
        let swap2: Racer = Box::new(move || fs::rename(&arr2, &ic2).expect("ok"));
        let trash_raw = trash.clone();
        let raw_target = item2.clone();
        let rewrite_non_utf8: Racer = Box::new(move || {
            let info = trashinfo_bytes(
                raw_target.as_os_str().as_bytes(),
                b"2099-01-01T00:00:00",
                Some(b"# \xfe\xff"),
                false,
            );
            let mut info_name = b"bad\xff.txt".to_vec();
            info_name.extend_from_slice(b".trashinfo");
            fs::write(
                trash_raw
                    .join("info")
                    .join(std::ffi::OsStr::from_bytes(&info_name)),
                info,
            )
            .expect("ok");
        });
        let _q2 = FsQuirks::install(
            root2.path(),
            Quirks {
                before: vec![(Op::Trash, "*", 0, swap2)],
                after: vec![(Op::Trash, "*", 0, rewrite_non_utf8)],
                ..Quirks::ext4()
            },
        );
        assert_eq!(
            trashed_items(&delete_and_wait(vec![file_entry(&item2)], false)),
            [(Location::local(&item2), arrived2)],
            "non-UTF-8 .trashinfo must still resolve trashed arrival identity"
        );
    });
}

#[test]
fn trashed_instead_handles_gaps_non_utf8_orphans_and_ties() {
    use std::os::unix::ffi::OsStrExt;

    for newest_name in [b"report.txt.3".as_slice(), b"report.3.txt"] {
        let fx = tempfile::tempdir().expect("ok");
        let trash = fx.path().join("Trash");
        fs::create_dir_all(trash.join("files")).expect("files");
        fs::create_dir_all(trash.join("info")).expect("info");
        let orig = fx.path().join("report.txt");
        let old_info = trashinfo_bytes(
            orig.as_os_str().as_bytes(),
            b"2026-01-01T00:00:00",
            None,
            false,
        );
        let new_info = trashinfo_bytes(
            orig.as_os_str().as_bytes(),
            b"2026-01-01T00:00:05",
            None,
            false,
        );
        let orphan_info = trashinfo_bytes(
            orig.as_os_str().as_bytes(),
            b"2026-01-01T00:00:10",
            None,
            false,
        );
        write_trash_pair(&trash, b"report.txt", b"older", &old_info);
        let newest = write_trash_pair(&trash, newest_name, b"newer", &new_info);
        fs::write(trash.join("info/report.orphan.trashinfo"), &orphan_info).expect("orphan");

        assert_eq!(
            trashed_instead_off_main(vec![(trash.clone(), None)], &orig),
            Some(numbers_at(&newest))
        );

        write_trash_pair(&trash, b"report.tie.txt", b"tie", &new_info);
        assert_eq!(trashed_instead_off_main(vec![(trash, None)], &orig), None);
    }

    let fx = tempfile::tempdir().expect("ok");
    let trash = fx.path().join(".Trash-1000");
    fs::create_dir_all(trash.join("files")).expect("files");
    fs::create_dir_all(trash.join("info")).expect("info");
    let raw_rel = b"dir/bad\xff.txt";
    let orig = fx.path().join(std::ffi::OsStr::from_bytes(raw_rel));
    fs::write(trash.join("info/corrupt.trashinfo"), b"\xff\xfe\xfd").expect("corrupt");
    let info = trashinfo_bytes(
        raw_rel,
        b"2026-01-01T00:00:02",
        Some(b"X-Note=\x80\xff"),
        true,
    );
    let trashed = write_trash_pair(&trash, b"bad\xff.txt", b"payload", &info);
    assert_eq!(
        trashed_instead_off_main(vec![(trash, Some(fx.path().to_path_buf()))], &orig),
        Some(numbers_at(&trashed))
    );
}

#[test]
fn trashed_instead_skips_symlinks_fifos_oversized_and_dot_trashinfo_names() {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::symlink;

    let fx = tempfile::tempdir().expect("ok");
    let trash = fx.path().join("Trash");
    fs::create_dir_all(trash.join("files")).expect("files");
    fs::create_dir_all(trash.join("info")).expect("info");
    let orig = fx.path().join("report.txt");
    let newer_info = trashinfo_bytes(
        orig.as_os_str().as_bytes(),
        b"2099-01-01T00:00:00",
        None,
        false,
    );

    // `..trashinfo` and `...trashinfo` strip to `.` and `..`.
    fs::write(trash.join("info/..trashinfo"), &newer_info).expect("dot");
    fs::write(trash.join("info/...trashinfo"), &newer_info).expect("dotdot");
    assert_eq!(
        trashed_instead_off_main(vec![(trash.clone(), None)], &orig),
        None
    );

    let external = fx.path().join("external.trashinfo");
    fs::write(&external, &newer_info).expect("external");
    fs::write(trash.join("files/report.sym"), b"sym").expect("sym file");
    symlink(&external, trash.join("info/report.sym.trashinfo")).expect("symlink");

    let mut oversized = newer_info.clone();
    oversized.resize(super::super::super::trash::MAX_TRASHINFO_BYTES + 1, b' ');
    write_trash_pair(&trash, b"report.big", b"big", &oversized);

    fs::write(trash.join("files/report.fifo"), b"fifo").expect("fifo file");
    rustix::fs::mkfifoat(
        rustix::fs::CWD,
        trash.join("info/report.fifo.trashinfo"),
        rustix::fs::Mode::from_raw_mode(0o600),
    )
    .expect("mkfifo");

    let valid_info = trashinfo_bytes(
        orig.as_os_str().as_bytes(),
        b"2026-01-01T00:00:01",
        None,
        false,
    );
    let valid = write_trash_pair(&trash, b"report.txt", b"real", &valid_info);
    assert_eq!(
        trashed_instead_off_main(vec![(trash, None)], &orig),
        Some(numbers_at(&valid))
    );
}

#[test]
fn trashed_instead_enforces_trash_info_section_and_valid_deletion_date() {
    let fx = tempfile::tempdir().expect("ok");
    let orig = fx.path().join("report.txt");
    let p = orig.display();
    let invalid_cases = [
        (
            "missing_header",
            format!("Path={p}\nDeletionDate=2099-01-01T00:00:00\n"),
        ),
        (
            "other_section_only",
            format!("[Other]\nPath={p}\nDeletionDate=2099-01-01T00:00:00\n"),
        ),
        (
            "date_in_other_section_after",
            format!("[Trash Info]\nPath={p}\n[Other]\nDeletionDate=2099-01-01T00:00:00\n"),
        ),
        (
            "path_in_other_section_before",
            format!("[Other]\nPath={p}\n[Trash Info]\nDeletionDate=2099-01-01T00:00:00\n"),
        ),
        ("missing_date", format!("[Trash Info]\nPath={p}\n")),
        (
            "empty_date",
            format!("[Trash Info]\nPath={p}\nDeletionDate=\n"),
        ),
        (
            "whitespace_date",
            format!("[Trash Info]\nPath={p}\nDeletionDate= \t \n"),
        ),
    ];
    for (label, payload) in invalid_cases {
        let trash = fx.path().join(label);
        fs::create_dir_all(trash.join("files")).expect("files");
        fs::create_dir_all(trash.join("info")).expect("info");
        write_trash_pair(&trash, b"report.txt", b"x", payload.as_bytes());
        assert_eq!(
            trashed_instead_off_main(vec![(trash, None)], &orig),
            None,
            "{label} must be rejected"
        );
    }

    let trash = fx.path().join("trimmed");
    fs::create_dir_all(trash.join("files")).expect("files");
    fs::create_dir_all(trash.join("info")).expect("info");
    let padded = format!("[Trash Info]\nPath={p}\nDeletionDate=  2026-01-01T00:00:05 \t\n");
    let first = write_trash_pair(&trash, b"report.txt", b"a", padded.as_bytes());
    assert_eq!(
        trashed_instead_off_main(vec![(trash.clone(), None)], &orig),
        Some(numbers_at(&first))
    );
    let exact = format!("[Trash Info]\nPath={p}\nDeletionDate=2026-01-01T00:00:05\n");
    write_trash_pair(&trash, b"report.2.txt", b"b", exact.as_bytes());
    assert_eq!(trashed_instead_off_main(vec![(trash, None)], &orig), None);
}
