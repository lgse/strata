// SPDX-License-Identifier: MIT

use super::*;
use crate::test_support::PrivateContext;
use std::{cell::Cell, rc::Rc};

fn unique_fixture_root(label: &str) -> std::path::PathBuf {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("the system clock should be after the Unix epoch")
        .as_nanos();
    std::env::temp_dir().join(format!("strata-trash-{label}-{unique}"))
}

#[test]
fn delete_errors_count_as_deleted_only_when_absence_is_confirmed() {
    let root = tempfile::tempdir().expect("fixture");
    std::fs::write(root.path().join("present"), b"keep").expect("file");

    PrivateContext::new().block_on(async {
        let active = gio::Cancellable::new();
        let cancelled = gio::Cancellable::new();
        cancelled.cancel();
        for (name, code, cancellable, deleted) in [
            ("missing", gio::IOErrorEnum::Failed, &active, true),
            ("missing", gio::IOErrorEnum::Failed, &cancelled, false),
            ("missing", gio::IOErrorEnum::Cancelled, &active, false),
            ("present", gio::IOErrorEnum::Failed, &active, false),
            ("present/child", gio::IOErrorEnum::Failed, &active, false),
        ] {
            let info = gio::FileInfo::new();
            info.set_display_name(name);
            let error = glib::Error::new(code, "original delete error");
            let expected_errors = if deleted {
                Vec::new()
            } else {
                vec![format!("{name}: {error}")]
            };
            let mut outcome = EmptyTrashOutcome {
                deleted: 0,
                failed: 0,
                errors: Vec::new(),
            };
            outcome
                .record_deletion(
                    &gio::File::for_path(root.path().join(name)),
                    &info,
                    Err(error),
                    cancellable,
                )
                .await;
            assert_eq!(
                (outcome.deleted, outcome.failed),
                if deleted { (1, 0) } else { (0, 1) },
                "{name} {code:?} cancelled={}",
                cancellable.is_cancelled()
            );
            assert_eq!(
                outcome.errors,
                expected_errors,
                "{name} {code:?} cancelled={}",
                cancellable.is_cancelled()
            );
        }
    });
}

#[test]
fn empty_trash_deletes_every_top_level_entry_in_bounded_batches() {
    let root = unique_fixture_root("empty-trash-streaming");
    std::fs::create_dir_all(&root).expect("the trash fixture should be created");
    // More than one `next_files_future` batch, so this also exercises the batch-to-batch loop.
    let total_files = 150;
    for index in 0..total_files {
        std::fs::write(root.join(format!("file-{index}.txt")), b"content")
            .expect("the trash fixture file should be written");
    }

    let last_progress = Rc::new(Cell::new(0_usize));
    let progress_tick = last_progress.clone();
    let outcome = PrivateContext::new()
        .block_on(empty_trash(
            &gio::File::for_path(&root),
            &gio::Cancellable::new(),
            move |processed, _| {
                progress_tick.set(processed);
            },
        ))
        .expect("a plain directory tree should empty without error");
    std::fs::remove_dir_all(&root).expect("the trash fixture root should be removed");

    assert_eq!(
        outcome.deleted, total_files,
        "every top-level entry must be deleted, independent of any prior measurement budget"
    );
    assert_eq!(outcome.failed, 0);
    assert_eq!(
        last_progress.get(),
        total_files,
        "progress should account for every entry once the walk finishes"
    );
}

#[test]
fn items_trashed_while_the_trash_is_emptied_are_kept() {
    let outside = tempfile::tempdir().expect("outside");
    let root = tempfile::tempdir().expect("trash");
    for index in 0..100 {
        std::fs::write(root.path().join(format!("file-{index}")), b"old").expect("file");
    }
    let mut reports = Vec::new();
    let mut reused = None;
    let outcome = PrivateContext::new()
        .block_on(empty_trash(
            &gio::File::for_path(root.path()),
            &gio::Cancellable::new(),
            |processed, total| {
                reports.push((processed, total));
                if reused.is_some() {
                    return;
                }
                let waiting = std::fs::read_dir(root.path()).expect("trash").next();
                let waiting = waiting.expect("an item not deleted yet").expect("entry");
                let replacement = outside.path().join("replacement");
                std::fs::write(&replacement, b"new").expect("replacement");
                std::fs::rename(&replacement, waiting.path()).expect("reuse the name");
                std::fs::write(root.path().join("late"), b"new").expect("late");
                reused = Some(waiting.path());
            },
        ))
        .expect("outcome");

    assert_eq!(reports, [(64, 100), (100, 100)]);
    assert_eq!((outcome.deleted, outcome.failed), (99, 0));
    let mut kept: Vec<_> = std::fs::read_dir(root.path())
        .expect("trash")
        .map(|entry| entry.expect("entry").path())
        .collect();
    kept.sort();
    let mut expected = vec![reused.expect("a reused name"), root.path().join("late")];
    expected.sort();
    assert_eq!(kept, expected);
}

#[test]
fn aborting_empty_trash_stops_deletion_mid_flight() {
    let root = unique_fixture_root("abort-empty-trash-mid-flight");
    std::fs::create_dir_all(&root).expect("the trash fixture should be created");
    let total_files = 200;
    for index in 0..total_files {
        std::fs::write(root.join(format!("file-{index}.txt")), b"content")
            .expect("the trash fixture file should be written");
    }

    let context = PrivateContext::new();
    let (progress_before_abort, progress_after_abort) = context
        .with_thread_default(|| {
            let progress = Rc::new(Cell::new(0_usize));
            let progress_tick = progress.clone();
            let trash_root = gio::File::for_path(&root);
            let task = context.spawn_local(async move {
                empty_trash(
                    &trash_root,
                    &gio::Cancellable::new(),
                    move |processed, _| progress_tick.set(processed),
                )
                .await
            });

            for _ in 0..1_000 {
                if progress.get() > 0 {
                    break;
                }
                context.iteration(true);
            }
            let progress_before_abort = progress.get();

            task.abort();
            for _ in 0..20 {
                context.iteration(false);
            }

            (progress_before_abort, progress.get())
        })
        .expect("a freshly created main context should be acquirable as thread-default");
    let remaining = std::fs::read_dir(&root)
        .expect("the fixture root should still exist")
        .count();
    std::fs::remove_dir_all(&root).expect("the trash fixture should be removed");

    assert!(
        progress_before_abort > 0 && progress_before_abort < total_files,
        "the deletion should have made partial, not complete, progress before it is aborted"
    );
    assert_eq!(
        progress_after_abort, progress_before_abort,
        "aborting mid-flight should stop the deletion from making any further progress"
    );
    assert!(
        remaining > 0,
        "aborting mid-flight should leave undeleted entries behind, not finish the walk anyway"
    );
}

#[test]
fn deletion_caps_errors_and_still_processes_successful_siblings() {
    let root = tempfile::tempdir().expect("fixture");
    for index in 0..12 {
        let directory = root.path().join(format!("directory-{index}"));
        std::fs::create_dir(&directory).expect("directory");
        std::fs::write(directory.join("keep"), b"not empty").expect("child");
    }
    for index in 0..4 {
        std::fs::write(root.path().join(format!("file-{index}")), b"remove").expect("file");
    }
    let mut progress = Vec::new();
    let outcome = PrivateContext::new()
        .block_on(empty_trash(
            &gio::File::for_path(root.path()),
            &gio::Cancellable::new(),
            |processed, _| progress.push(processed),
        ))
        .expect("deletion outcome");
    assert_eq!(outcome.deleted, 4);
    assert_eq!(outcome.failed, 12);
    assert_eq!(outcome.errors.len(), 8);
    assert_eq!(progress.last(), Some(&16));
    assert!(progress.windows(2).all(|pair| pair[0] < pair[1]));
    assert_eq!(
        std::fs::read_dir(root.path())
            .expect("remaining entries")
            .count(),
        12
    );
}

#[test]
fn emptying_the_trash_releases_a_preview_of_a_trashed_file() {
    let mounts = MountTable::parse(
        "22 1 8:2 / / rw - ext4 /dev/sda2 rw\n\
         40 22 0:36 / /mnt/nas rw - nfs4 server:/export rw,vers=4.2\n\
         41 22 0:37 / /tmp rw - tmpfs tmpfs rw\n\
         75 22 8:33 / /run/media/me/USB rw - vfat /dev/sdc2 rw,flush\n\
         76 22 8:49 / /run/media/me/STICK rw - fuseblk /dev/sdd1 rw\n",
    );
    let home_trash = Path::new("/home/me/.local/share/Trash");
    assert_eq!(
        trash_file_roots(home_trash, &mounts, 1000),
        [
            "/home/me/.local/share/Trash/files",
            "/.Trash-1000/files",
            "/.Trash/1000/files",
            "/mnt/nas/.Trash-1000/files",
            "/mnt/nas/.Trash/1000/files",
            "/run/media/me/USB/.Trash-1000/files",
            "/run/media/me/USB/.Trash/1000/files",
            "/run/media/me/STICK/.Trash-1000/files",
            "/run/media/me/STICK/.Trash/1000/files",
        ]
        .map(PathBuf::from),
        "every mounted volume's Trash, network and FUSE ones included, never a virtual one"
    );

    let root = unique_fixture_root("empty-trash-release");
    std::fs::create_dir_all(&root).expect("the trash fixture should be created");
    let trashed = root.join("song.ogg");
    std::fs::write(&trashed, b"held").expect("the trashed file should be written");
    let (stop, stopped) = std::sync::mpsc::channel();
    let present = trashed.clone();
    let hold = crate::services::file_activity::hold([&trashed], move || {
        let _ = stop.send(present.exists());
    })
    .expect("a preview outside any operation");
    let reader = std::thread::spawn(move || {
        let present = stopped
            .recv_timeout(std::time::Duration::from_secs(10))
            .ok();
        drop(hold);
        present
    });

    let outcome = PrivateContext::new()
        .block_on(empty_releasing(
            &gio::File::for_path(&root),
            vec![root.clone()],
            &gio::Cancellable::new(),
            |_, _| {},
        ))
        .expect("a plain directory tree should empty without error");
    let present = reader.join().expect("the preview's worker");
    std::fs::remove_dir_all(&root).expect("the trash fixture root should be removed");

    assert_eq!(
        present,
        Some(true),
        "the preview stops before anything is deleted"
    );
    assert_eq!((outcome.deleted, outcome.failed), (1, 0));
}

#[test]
fn cancelling_empty_trash_via_cancellable_stops_deletion_mid_flight() {
    let pre = tempfile::tempdir().expect("pre-cancelled fixture");
    std::fs::write(pre.path().join("keep.txt"), b"keep").expect("file");
    let pre_cancelled = gio::Cancellable::new();
    pre_cancelled.cancel();
    let pre_err = PrivateContext::new()
        .block_on(empty_trash(
            &gio::File::for_path(pre.path()),
            &pre_cancelled,
            |_, _| panic!("pre-cancelled empty_trash must not report progress"),
        ))
        .err()
        .expect("pre-cancelled empty_trash must return Cancelled");
    assert!(pre_err.matches(gio::IOErrorEnum::Cancelled));
    assert!(
        pre.path().join("keep.txt").exists(),
        "pre-cancelled empty_trash must not delete any entry"
    );

    let root = tempfile::tempdir().expect("mid-flight fixture");
    let total_files = 200;
    for index in 0..total_files {
        std::fs::write(root.path().join(format!("file-{index}.txt")), b"content")
            .expect("fixture file");
    }

    let context = PrivateContext::new();
    let (progress_before_cancel, progress_after_cancel, result) = context
        .with_thread_default(|| {
            let progress = Rc::new(Cell::new(0_usize));
            let progress_tick = progress.clone();
            let cancellable = gio::Cancellable::new();
            let task_cancellable = cancellable.clone();
            let trash_root = gio::File::for_path(root.path());
            let finished = Rc::new(std::cell::RefCell::new(None));
            let finished_slot = finished.clone();
            let _task = context.spawn_local(async move {
                let outcome = empty_trash(&trash_root, &task_cancellable, move |processed, _| {
                    progress_tick.set(processed);
                })
                .await;
                finished_slot.replace(Some(outcome));
            });

            for _ in 0..1_000 {
                if progress.get() > 0 {
                    break;
                }
                context.iteration(true);
            }
            let progress_before_cancel = progress.get();
            cancellable.cancel();

            for _ in 0..1_000 {
                if finished.borrow().is_some() {
                    break;
                }
                context.iteration(true);
            }

            let result = finished.borrow_mut().take();
            (progress_before_cancel, progress.get(), result)
        })
        .expect("main context");

    let remaining = std::fs::read_dir(root.path())
        .expect("fixture root")
        .count();
    assert!(
        progress_before_cancel > 0 && progress_before_cancel < total_files,
        "expected partial progress before cancel, got {progress_before_cancel}"
    );
    assert_eq!(
        progress_after_cancel, progress_before_cancel,
        "cancelling must stop further batch progress"
    );
    let err = result
        .expect("cancelled task should resolve")
        .err()
        .expect("cancelled task should return Cancelled error");
    assert!(err.matches(gio::IOErrorEnum::Cancelled), "got {err}");
    assert!(
        remaining > 0,
        "cancelling mid-flight must leave undeleted entries behind"
    );
}

#[test]
fn concurrent_cancellation_normalizes_non_cancelled_errors_to_cancelled() {
    let active = gio::Cancellable::new();
    assert_eq!(normalize_cancelled(&active, Ok(7_usize)).ok(), Some(7));
    let preserved = normalize_cancelled(
        &active,
        Err::<(), _>(glib::Error::new(
            gio::IOErrorEnum::NotEmpty,
            "directory not empty",
        )),
    )
    .expect_err("active cancellable preserves non-cancelled error");
    assert!(preserved.matches(gio::IOErrorEnum::NotEmpty));

    let cancelled = gio::Cancellable::new();
    cancelled.cancel();
    for result in [
        Ok(()),
        Err(glib::Error::new(
            gio::IOErrorEnum::NotEmpty,
            "directory not empty",
        )),
        Err(glib::Error::new(
            gio::IOErrorEnum::PermissionDenied,
            "permission denied",
        )),
    ] {
        let err = normalize_cancelled(&cancelled, result)
            .expect_err("cancelled cancellable must normalize to Cancelled");
        assert!(err.matches(gio::IOErrorEnum::Cancelled), "got {err}");
    }

    // End-to-end: cancelling mid-flight across non-empty directories (which return NotEmpty)
    // must always resolve to IOErrorEnum::Cancelled, never a fatal NotEmpty error.
    let root = tempfile::tempdir().expect("non-empty dir fixture");
    for index in 0..140 {
        let dir = root.path().join(format!("dir-{index}"));
        std::fs::create_dir(&dir).expect("dir");
        std::fs::write(dir.join("keep"), b"keep").expect("child");
    }

    let context = PrivateContext::new();
    let result = context
        .with_thread_default(|| {
            let progress = Rc::new(Cell::new(0_usize));
            let progress_tick = progress.clone();
            let cancellable = gio::Cancellable::new();
            let task_cancellable = cancellable.clone();
            let trash_root = gio::File::for_path(root.path());
            let finished = Rc::new(std::cell::RefCell::new(None));
            let finished_slot = finished.clone();
            let _task = context.spawn_local(async move {
                let outcome = empty_trash(&trash_root, &task_cancellable, move |processed, _| {
                    progress_tick.set(processed);
                })
                .await;
                finished_slot.replace(Some(outcome));
            });

            for _ in 0..1_000 {
                if progress.get() > 0 {
                    break;
                }
                context.iteration(true);
            }
            assert!(
                progress.get() > 0,
                "first failing batch should report progress"
            );
            cancellable.cancel();

            for _ in 0..1_000 {
                if finished.borrow().is_some() {
                    break;
                }
                context.iteration(true);
            }
            finished.borrow_mut().take()
        })
        .expect("main context");

    let err = result
        .expect("cancelled task should resolve")
        .err()
        .expect("cancelled task should return Cancelled");
    assert!(
        err.matches(gio::IOErrorEnum::Cancelled),
        "cancelling while deletions fail with NotEmpty must return Cancelled, got {err}"
    );
}
