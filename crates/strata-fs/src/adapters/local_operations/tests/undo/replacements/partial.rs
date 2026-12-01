// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn partial_missing_cancelled_durable_and_copy_restore_undos() {
    crate::test_support::isolated_test(
        "adapters::local_operations::tests::undo::replacements::partial::partial_missing_cancelled_durable_and_copy_restore_undos",
        || {
            // Partial conflict restores only completed originals.
            let (f1, f2) = (
                ReplacingMove::new(false).expect("ok"),
                ReplacingMove::new(false).expect("ok"),
            );
            fs::write(f2.source(), b"newer").expect("ok");
            let ev = ReplacingMove::undo_pair(&f1, &f2);
            assert_eq!(
                completed_before_failing(&ev),
                std::slice::from_ref(&f1.record.current)
            );
            assert!(
                !f1.staged.exists()
                    && fs::read(f1.target()).expect("ok") == b"orig"
                    && fs::read(&f2.staged).expect("ok") == b"orig"
            );

            // Missing staged original does not hold back other originals.
            let (gone, kept) = (
                ReplacingMove::new(false).expect("ok"),
                ReplacingMove::new(false).expect("ok"),
            );
            fs::remove_file(&gone.staged).expect("ok");
            let ev = ReplacingMove::undo_pair(&gone, &kept);
            assert_eq!(
                completed_before_failing(&ev),
                [gone.record.current.clone(), kept.record.current.clone()]
            );
            assert!(
                !gone.target().exists()
                    && !kept.staged.exists()
                    && fs::read(kept.target()).expect("ok") == b"orig"
            );
            assert!(
                matches!(ev.last(), Some(OperationEvent::TransferFailed { message, .. }) if message.contains("no longer available"))
            );

            // Cancel after first move restores committed items only.
            let (f1, f2) = (
                ReplacingMove::new(false).expect("ok"),
                ReplacingMove::new(false).expect("ok"),
            );
            let op = Rc::new(RefCell::new(None));
            let cancel = op.clone();
            let req = undo_request(
                2078,
                vec![
                    fail_if_exists(f1.record.clone()),
                    fail_if_exists(f2.record.clone()),
                ],
            );
            let (load, ev) = start_undo_move_observing(req, move |e| {
                if matches!(e, OperationEvent::ItemMoved { .. }) {
                    drop(cancel.take());
                }
            });
            op.replace(Some(load));
            drive_until_transfer_settles(&ev);
            assert_eq!(
                cancelled_outcome(&ev.take()),
                (
                    vec![f1.record.current.clone()],
                    vec![],
                    vec![f2.record.current.clone()]
                )
            );
            assert!(
                !f2.source().exists()
                    && !f1.staged.exists()
                    && fs::read(f1.target()).expect("ok") == b"orig"
                    && fs::read(&f2.staged).expect("ok") == b"orig"
            );

            // Restores original only after cross-volume move-back is flushed durably.
            for flushed in [true, false] {
                let f = ReplacingMove::new(false).expect("ok");
                let (t, st) = (f.target().to_path_buf(), f.staged.clone());
                let s = FsQuirks::install(
                    f.source().parent().expect("ok"),
                    Quirks {
                        before: vec![(
                            Op::SyncFs,
                            "*",
                            0,
                            Box::new(move || {
                                assert!(
                                    fs::read(&t).expect("ok") == b"in"
                                        && fs::read(&st).expect("ok") == b"orig"
                                )
                            }),
                        )],
                        fail: if flushed {
                            vec![]
                        } else {
                            vec![(Op::SyncFs, "*", 0, Errno::IO)]
                        },
                        ..Quirks::ext4()
                    },
                );
                let ev = f.undo();
                assert!(
                    s.calls().iter().any(|c| c.op == Op::SyncFs)
                        && fs::read(f.source()).expect("ok") == b"in"
                );
                if flushed {
                    assert_pasted(&ev, "durable");
                    assert!(!f.staged.exists() && fs::read(f.target()).expect("ok") == b"orig");
                } else {
                    assert!(
                        completed_before_failing(&ev).is_empty()
                            && fs::read(f.target()).expect("ok") == b"in"
                            && fs::read(&f.staged).expect("ok") == b"orig"
                    );
                }
            }

            // Cancel during Trash copy restore aborts partial copy and keeps Trash intact.
            let payload = vec![0x5a; 64 * 1024];
            let f1 = ReplacingMove::with_folders(&[("in.txt", b"in")], &[("orig.bin", &payload)])
                .expect("ok");
            let f2 = ReplacingMove::new(false).expect("ok");
            let cancel = CancelFromMain::default();
            let _s = FsQuirks::install(
                &std::env::temp_dir(),
                Quirks {
                    before: vec![
                        (Op::CopyRange, "orig.bin", 0, cancel.racer()),
                        (Op::Write, "orig.bin", 0, cancel.racer()),
                    ],
                    reflink: Support::Rejected(Errno::OPNOTSUPP),
                    ..Quirks::without_placement()
                },
            );
            let req = undo_request(
                2079,
                vec![
                    fail_if_exists(f1.record.clone()),
                    fail_if_exists(f2.record.clone()),
                ],
            );
            let ev = drive_cancelled_undo(req, cancel);
            let both = vec![f1.record.current.clone(), f2.record.current.clone()];
            assert_eq!(cancelled_outcome(&ev), (both.clone(), vec![], both));
            assert!(
                fs::symlink_metadata(f1.target()).is_err()
                    && fs::read(f1.staged.join("orig.bin")).expect("ok") == payload
                    && fs::read(&f2.staged).expect("ok") == b"orig"
            );
        },
    );
}
