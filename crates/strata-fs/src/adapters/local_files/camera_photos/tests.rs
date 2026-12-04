// SPDX-License-Identifier: MIT

use super::*;

fn collect(root: &Path, max_entries: usize, time_budget: Duration) -> Vec<DirectoryEvent> {
    let _lock = crate::test_support::ASYNC_MAIN_CONTEXT_DEFAULT
        .lock()
        .expect("lock");
    let ctx = glib::MainContext::default();
    let _owner = ctx.acquire().expect("owner");
    let events = Rc::new(RefCell::new(Vec::new()));
    let em = events.clone();
    let handle = enumerate(
        DirectoryRequest {
            id: RequestId(901),
            location: Location::uri(gio::File::for_path(root).uri()),
            batch_size: 1,
            include_metadata: true,
            max_entries,
            time_budget,
            background: false,
        },
        Rc::new(move |e| em.borrow_mut().push(e)),
    );
    ctx.block_on(async {
        let deadline = Instant::now() + Duration::from_secs(30);
        while !events.borrow().iter().any(|e| {
            matches!(
                e,
                DirectoryEvent::Finished { .. } | DirectoryEvent::Failed { .. }
            )
        }) && Instant::now() < deadline
        {
            glib::timeout_future(Duration::from_millis(1)).await;
        }
    });
    drop(handle);
    Rc::try_unwrap(events).expect("released").into_inner()
}

fn files(events: &[DirectoryEvent]) -> Vec<FileEntry> {
    events
        .iter()
        .flat_map(|e| match e {
            DirectoryEvent::Batch { entries, .. } => entries.clone(),
            _ => vec![],
        })
        .collect()
}

#[test]
fn camera_scan_filters_walks_scales_bounds_and_cancels() {
    crate::test_support::isolated_test(
        "adapters::local_files::camera_photos::tests::camera_scan_filters_walks_scales_bounds_and_cancels",
        || {
            // Extension filtering, newest-first date folders, symlink cycle safety, hidden marking, and missing root.
            let tree = tempfile::tempdir().expect("tree");
            for d in ["202401_a", "202402_a/nested", ".private"] {
                fs::create_dir_all(tree.path().join(d)).expect("d");
            }
            let included = [
                "202401_a/IMG_0001.JPG",
                "202402_a/nested/IMG_0001.JPG",
                "photo.HEIC",
                "clip.MOV",
                "raw.DNG",
                ".private/hidden.JPG",
            ];
            for p in included
                .into_iter()
                .chain(["photo.AAE", "photo.PNG", "clip.MKV", "README"])
            {
                fs::write(tree.path().join(p), b"data").expect("f");
            }
            std::os::unix::fs::symlink(tree.path(), tree.path().join("loop")).expect("loop");
            std::os::unix::fs::symlink(tree.path().join(included[0]), tree.path().join("link"))
                .expect("link");

            let ev = collect(tree.path(), usize::MAX, Duration::MAX);
            let entries = files(&ev);
            let pos = |p: &str| {
                entries
                    .iter()
                    .position(|e| {
                        e.location == Location::uri(gio::File::for_path(tree.path().join(p)).uri())
                    })
                    .expect("pos")
            };
            assert!(matches!(
                ev.last(),
                Some(DirectoryEvent::Finished {
                    truncated: false,
                    ..
                })
            ));
            assert!(entries.len() == included.len() && pos(included[1]) < pos(included[0]));
            assert!(
                entries
                    .iter()
                    .find(|e| e.native_name == "hidden.JPG")
                    .expect("h")
                    .is_hidden
            );
            assert!(matches!(
                collect(&tree.path().join("disconnected"), usize::MAX, Duration::MAX).last(),
                Some(DirectoryEvent::Failed { .. })
            ));

            // Bounded entry/time peeks & deep nesting.
            let capped = collect(tree.path(), 1, Duration::from_secs(4));
            assert!(
                files(&capped).len() == 1
                    && matches!(
                        capped.last(),
                        Some(DirectoryEvent::Finished {
                            truncated: true,
                            ..
                        })
                    )
            );
            assert!(matches!(
                collect(tree.path(), 100, Duration::ZERO).last(),
                Some(DirectoryEvent::Finished {
                    truncated: true,
                    ..
                })
            ));

            let mut deep = tree.path().to_path_buf();
            for _ in 0..18 {
                deep = deep.join("nested");
            }
            fs::create_dir_all(&deep).expect("d");
            fs::write(deep.join("deep.jpg"), b"c").expect("f");
            assert_eq!(
                files(&collect(tree.path(), usize::MAX, Duration::MAX)).len(),
                included.len() + 1
            );

            // Scales past 4,096 folders without truncation.
            let big = tempfile::tempdir().expect("big");
            for i in 0..4_100 {
                let dir = big.path().join(format!("folder-{i}"));
                fs::create_dir(&dir).expect("d");
                fs::write(dir.join("photo.jpg"), b"p").expect("p");
            }
            let big_ev = collect(big.path(), usize::MAX, Duration::MAX);
            assert!(
                matches!(
                    big_ev.last(),
                    Some(DirectoryEvent::Finished {
                        truncated: false,
                        ..
                    })
                ) && files(&big_ev).len() == 4_100
            );

            // Cancellation after first batch stops further emission.
            let _lock = crate::test_support::ASYNC_MAIN_CONTEXT_DEFAULT
                .lock()
                .expect("lock");
            let ctx = glib::MainContext::default();
            let _owner = ctx.acquire().expect("owner");
            let handle = Rc::new(RefCell::new(None::<LoadHandle>));
            let cancel = handle.clone();
            let count = Rc::new(Cell::new(0));
            let em = count.clone();
            handle.replace(Some(enumerate(
                DirectoryRequest {
                    id: RequestId(902),
                    location: Location::uri(gio::File::for_path(tree.path()).uri()),
                    batch_size: 1,
                    include_metadata: false,
                    max_entries: usize::MAX,
                    time_budget: Duration::MAX,
                    background: false,
                },
                Rc::new(move |e| {
                    assert!(matches!(e, DirectoryEvent::Batch { .. }));
                    em.set(em.get() + 1);
                    cancel.borrow_mut().take();
                }),
            )));
            ctx.block_on(async {
                let deadline = Instant::now() + Duration::from_secs(4);
                while count.get() == 0 && Instant::now() < deadline {
                    glib::timeout_future(Duration::from_millis(1)).await;
                }
                glib::timeout_future(Duration::from_millis(20)).await;
            });
            assert_eq!(count.get(), 1);
        },
    );
}
