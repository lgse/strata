// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn a_partial_replacing_move_undo_restores_only_completed_originals() {
    crate::test_support::isolated_test(
        "adapters::local_operations::tests::undo::replacements::partial::a_partial_replacing_move_undo_restores_only_completed_originals",
        || {
            let first = ReplacingMove::new(false).expect("first replacing move");
            let second = ReplacingMove::new(false).expect("second replacing move");
            fs::write(second.source(), b"newer").expect("occupy second source");
            let request = undo_request(
                2078,
                vec![
                    fail_if_exists(first.record.clone()),
                    fail_if_exists(second.record.clone()),
                ],
            );

            let events = undo_move(request);

            assert_eq!(
                completed_before_failing(&events),
                std::slice::from_ref(&first.record.current)
            );
            expect_contents(&[
                (first.source().to_path_buf(), b"incoming"),
                (first.target().to_path_buf(), b"original"),
                (second.source().to_path_buf(), b"newer"),
                (second.target().to_path_buf(), b"incoming"),
                (second.staged, b"original"),
            ]);
            assert!(!first.staged.exists());
        },
    );
}

#[test]
fn a_missing_original_does_not_hold_back_the_undo() {
    crate::test_support::isolated_test(
        "adapters::local_operations::tests::undo::replacements::partial::a_missing_original_does_not_hold_back_the_undo",
        || {
            let emptied = ReplacingMove::new(false).expect("first replacing move");
            let kept = ReplacingMove::new(false).expect("second replacing move");
            fs::remove_file(&emptied.staged).expect("remove staged original");
            let request = undo_request(
                2078,
                vec![
                    fail_if_exists(emptied.record.clone()),
                    fail_if_exists(kept.record.clone()),
                ],
            );

            let events = undo_move(request);

            assert_eq!(
                completed_before_failing(&events),
                [emptied.record.current.clone(), kept.record.current.clone()]
            );
            expect_contents(&[
                (emptied.source().to_path_buf(), b"incoming"),
                (kept.source().to_path_buf(), b"incoming"),
                (kept.target().to_path_buf(), b"original"),
            ]);
            assert!(!emptied.target().exists());
            assert!(!kept.staged.exists());
            assert!(matches!(
                events.last(),
                Some(OperationEvent::TransferFailed { message, .. })
                    if message.contains("no longer available")
            ));
        },
    );
}

#[test]
fn cancelling_a_replacing_move_undo_restores_committed_items_only() {
    crate::test_support::isolated_test(
        "adapters::local_operations::tests::undo::replacements::partial::cancelling_a_replacing_move_undo_restores_committed_items_only",
        || {
            let first = ReplacingMove::new(false).expect("first replacing move");
            let second = ReplacingMove::new(false).expect("second replacing move");
            let operation = Rc::new(RefCell::new(None));
            let cancel = operation.clone();
            let request = undo_request(
                2078,
                vec![
                    fail_if_exists(first.record.clone()),
                    fail_if_exists(second.record.clone()),
                ],
            );
            let (load, events) = start_undo_move_observing(request, move |event| {
                if matches!(event, OperationEvent::ItemMoved { .. }) {
                    drop(cancel.take());
                }
            });
            operation.replace(Some(load));

            drive_until_transfer_settles(&events);

            let events = events.take();
            let result = cancelled_result(&events, "cancel after the first move committed");
            assert_eq!(
                result.completed,
                std::slice::from_ref(&first.record.current)
            );
            assert_eq!(
                result.not_attempted,
                std::slice::from_ref(&second.record.current)
            );
            assert!(result.failed.is_empty());
            assert!(!second.source().exists());
            expect_contents(&[
                (first.source().to_path_buf(), b"incoming"),
                (first.target().to_path_buf(), b"original"),
                (second.target().to_path_buf(), b"incoming"),
                (second.staged, b"original"),
            ]);
            assert!(!first.staged.exists());
        },
    );
}

#[test]
fn a_replacing_move_restores_its_original_only_after_the_move_back_is_durable() {
    crate::test_support::isolated_test(
        "adapters::local_operations::tests::undo::replacements::partial::a_replacing_move_restores_its_original_only_after_the_move_back_is_durable",
        || {
            for flushed in [true, false] {
                let fixture = ReplacingMove::new(false).expect("replacing move");
                let (target, staged) = (fixture.target().to_path_buf(), fixture.staged.clone());
                let source = FsQuirks::install(
                    fixture.source().parent().expect("source parent"),
                    Quirks {
                        before: vec![(
                            Op::SyncFs,
                            "*",
                            0,
                            Box::new(move || {
                                expect_contents(&[
                                    (target.clone(), b"incoming"),
                                    (staged.clone(), b"original"),
                                ]);
                            }),
                        )],
                        fail: if flushed {
                            Vec::new()
                        } else {
                            vec![(Op::SyncFs, "*", 0, Errno::IO)]
                        },
                        ..Quirks::ext4()
                    },
                );

                let events = fixture.undo();

                assert!(
                    source.calls().iter().any(|call| call.op == Op::SyncFs),
                    "the move copied across volumes"
                );
                expect_contents(&[(fixture.source().to_path_buf(), b"incoming")]);
                if flushed {
                    assert_pasted(&events, "durable move-back");
                    expect_contents(&[(fixture.target().to_path_buf(), b"original")]);
                    assert!(!fixture.staged.exists());
                } else {
                    assert!(completed_before_failing(&events).is_empty());
                    expect_contents(&[
                        (fixture.target().to_path_buf(), b"incoming"),
                        (fixture.staged, b"original"),
                    ]);
                }
            }
        },
    );
}

#[test]
fn cancelling_during_replaced_original_restore_aborts_copy_and_keeps_trash() {
    crate::test_support::isolated_test(
        "adapters::local_operations::tests::undo::replacements::partial::cancelling_during_replaced_original_restore_aborts_copy_and_keeps_trash",
        || {
            let payload = vec![0x5a; 4 * 1024 * 1024];
            let first = ReplacingMove::with_folders(
                &[("incoming.txt", b"incoming")],
                &[("original.bin", &payload)],
            )
            .expect("first replacing move");
            let second = ReplacingMove::new(false).expect("second replacing move");
            let cancel = CancelFromMain::default();
            let _scope = FsQuirks::install(
                &std::env::temp_dir(),
                Quirks {
                    before: vec![
                        (Op::CopyRange, "original.bin", 0, cancel.racer()),
                        (Op::Write, "original.bin", 0, cancel.racer()),
                    ],
                    reflink: Support::Rejected(Errno::OPNOTSUPP),
                    ..Quirks::without_placement()
                },
            );
            let request = undo_request(
                2079,
                vec![
                    fail_if_exists(first.record.clone()),
                    fail_if_exists(second.record.clone()),
                ],
            );
            let (load, events) = start_undo_move_observing(request, |_| {});
            let mut operation = Some(load);
            let context = glib::MainContext::default();
            let deadline = Instant::now() + Duration::from_secs(20);
            while !events.borrow().iter().any(|event| {
                matches!(
                    event,
                    OperationEvent::Pasted { .. }
                        | OperationEvent::Cancelled { .. }
                        | OperationEvent::TransferFailed { .. }
                )
            }) {
                assert!(
                    Instant::now() < deadline,
                    "timed out: {:?}",
                    events.borrow()
                );
                cancel.serve(|| drop(operation.take()));
                context.iteration(false);
                std::thread::sleep(Duration::from_millis(1));
            }
            assert!(cancel.served(), "cancel fired during Trash copy restore");

            let events = events.take();
            let result = cancelled_result(&events, "cancel during replaced original copy");
            assert_eq!(
                result.completed,
                [first.record.current.clone(), second.record.current.clone()]
            );
            assert_eq!(
                result.not_attempted,
                [first.record.current.clone(), second.record.current.clone()]
            );
            assert!(result.failed.is_empty());
            expect_contents(&[
                (first.source().join("incoming.txt"), b"incoming"),
                (second.source().to_path_buf(), b"incoming"),
                (first.staged.join("original.bin"), &payload),
                (second.staged.clone(), b"original"),
            ]);
            assert!(
                fs::symlink_metadata(first.target()).is_err(),
                "partial target copy must be cleaned up on cancel"
            );
            assert!(
                fs::symlink_metadata(second.target()).is_err(),
                "remaining staged original must not be restored after cancel"
            );
        },
    );
}

#[test]
fn restoring_a_replaced_original_reports_live_progress() {
    crate::test_support::isolated_test(
        "adapters::local_operations::tests::undo::replacements::partial::restoring_a_replaced_original_reports_live_progress",
        || {
            let incoming = b"in";
            let original_a = vec![0x41; 512 * 1024];
            let original_b = vec![0x42; 512 * 1024];
            let fixture = ReplacingMove::with_folders(
                &[("incoming.txt", incoming)],
                &[("part-a.bin", &original_a), ("part-b.bin", &original_b)],
            )
            .expect("replacing move");
            let scope = FsQuirks::install(
                &std::env::temp_dir(),
                Quirks {
                    before: vec![(
                        Op::OpenSource,
                        "part-b.bin",
                        0,
                        Box::new(|| std::thread::sleep(Duration::from_millis(45))),
                    )],
                    reflink: Support::Rejected(Errno::OPNOTSUPP),
                    ..Quirks::without_placement()
                },
            );

            let events = fixture.undo();

            assert!(
                scope
                    .calls()
                    .iter()
                    .any(|call| matches!(call.op, Op::CopyRange | Op::Write)),
                "Trash restore must fall back to copying"
            );
            assert_pasted(&events, "replacing move undo with copy restore");
            expect_contents(&[
                (fixture.source().join("incoming.txt"), incoming),
                (fixture.target().join("part-a.bin"), &original_a),
                (fixture.target().join("part-b.bin"), &original_b),
            ]);
            assert!(!fixture.staged.exists(), "original left Trash");

            let moved_at = events
                .iter()
                .position(|event| matches!(event, OperationEvent::ItemMoved { .. }))
                .expect("ItemMoved precedes restore phase");
            let expected_bytes = (incoming.len() + original_a.len() + original_b.len()) as u64;
            let restore_progress: Vec<_> = events[moved_at + 1..]
                .iter()
                .filter_map(|event| match event {
                    OperationEvent::TransferProgress {
                        transferred_bytes,
                        total_bytes,
                        completed_files,
                        total_files,
                        ..
                    } => Some((
                        *transferred_bytes,
                        *total_bytes,
                        *completed_files,
                        *total_files,
                    )),
                    _ => None,
                })
                .collect();
            assert!(
                restore_progress.iter().any(
                    |&(bytes, _, _, _)| bytes > incoming.len() as u64 && bytes < expected_bytes
                ),
                "restore phase must emit intermediate live progress during copy: {restore_progress:?}"
            );
            let &(last_bytes, last_total_bytes, last_files, last_total_files) =
                restore_progress.last().expect("final restore progress");
            assert!(
                last_bytes >= expected_bytes,
                "transferred bytes {last_bytes} must cover moved + restored ({expected_bytes})"
            );
            assert!(
                last_total_bytes.is_some_and(|total| total >= expected_bytes),
                "total bytes {last_total_bytes:?} must include restored original ({expected_bytes})"
            );
            assert_eq!(last_files, 3, "moved file + 2 restored files");
            assert_eq!(last_total_files, Some(3));
        },
    );
}
