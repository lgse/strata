// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn streamed_limit_cancellation_and_write_failure() {
    for (len, limit, ok) in [
        (0, 0, true),
        (4, 4, true),
        (5, 4, false),
        (CHUNK_BYTES + 17, CHUNK_BYTES + 17, true),
        (CHUNK_BYTES + 17, CHUNK_BYTES + 16, false),
    ] {
        let input = vec![42; len];
        let stream = gio::MemoryInputStream::from_bytes(&glib::Bytes::from_owned(input.clone()));
        let mut out = Vec::new();
        let res = copy_bounded(&stream, &mut out, limit as u64, &gio::Cancellable::new());
        assert_eq!(res.is_ok(), ok);
        assert!(out.len() <= limit);
        if ok {
            assert_eq!(out, input);
        }
    }

    let stream = gio::MemoryInputStream::from_bytes(&glib::Bytes::from_static(b"photo"));
    let cancel = gio::Cancellable::new();
    drop(CancelOnDrop(cancel.clone()));
    let mut out = Vec::new();
    assert!(copy_bounded(&stream, &mut out, 100, &cancel).is_err() && out.is_empty());

    struct FullDisk;
    impl Write for FullDisk {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::ErrorKind::StorageFull.into())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    assert_eq!(
        copy_bounded(&stream, &mut FullDisk, 100, &gio::Cancellable::new()).expect_err("full"),
        "There is not enough space on the device"
    );
}

#[test]
fn staged_transfer_handles_timeout_abort_limits_and_slots() {
    let _lock = crate::test_support::ASYNC_MAIN_CONTEXT_DEFAULT
        .lock()
        .expect("lock");
    let context = glib::MainContext::default();
    let _owner = context.acquire().expect("owner");

    // Timeout and abort retain partial file until worker exits, then clean up slot and file.
    for timeout in [false, true] {
        let (started, rx_started) = futures_channel::oneshot::channel();
        let (finish, rx_finish) = std::sync::mpsc::channel();
        let (cancelled, rx_cancelled) = futures_channel::oneshot::channel();
        let (done, rx_done) = futures_channel::oneshot::channel();
        let dur = if timeout {
            Duration::from_millis(100)
        } else {
            Duration::from_secs(10)
        };
        let task = context.spawn_local(async move {
            let res = transfer(".jpg".into(), dur, move |file, cancel| {
                file.write_all(b"partial").expect("write");
                started.send(file.path().to_owned()).expect("started");
                let deadline = std::time::Instant::now() + Duration::from_secs(5);
                while !cancel.is_cancelled() && std::time::Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(2));
                }
                assert!(cancel.is_cancelled());
                cancelled.send(()).expect("cancelled");
                rx_finish
                    .recv_timeout(Duration::from_secs(5))
                    .expect("release");
                Ok(())
            })
            .await;
            let _ = done.send(res.err());
        });
        context.block_on(async {
            let path = rx_started.await.expect("started");
            assert!(path.exists());
            if timeout {
                assert!(
                    rx_done
                        .await
                        .expect("done")
                        .expect("err")
                        .contains("timed out")
                );
            } else {
                task.abort();
                drop(task);
            }
            rx_cancelled.await.expect("cancelled");
            assert!(path.exists() && STAGED_PREVIEWS.load(Ordering::Acquire) == 1);
            finish.send(()).expect("release");
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            while STAGED_PREVIEWS.load(Ordering::Acquire) != 0
                && std::time::Instant::now() < deadline
            {
                glib::timeout_future(Duration::from_millis(2)).await;
            }
            assert_eq!(STAGED_PREVIEWS.load(Ordering::Acquire), 0);
            assert!(!path.exists());
        });
    }

    // Stream size limit cleans up staged file; concurrency limit caps active slots.
    context.block_on(async {
        let (tx, rx) = futures_channel::oneshot::channel();
        let err = transfer(
            ".png".into(),
            Duration::from_secs(5),
            move |file, cancel| {
                tx.send(file.path().to_owned()).expect("path");
                let stream = gio::MemoryInputStream::from_bytes(&glib::Bytes::from_owned(vec![
                        1;
                        CHUNK_BYTES
                            + 1
                    ]));
                copy_bounded(&stream, file, CHUNK_BYTES as u64, cancel)
            },
        )
        .await
        .err()
        .expect("limit error");
        assert!(err.contains("download limit") && !rx.await.expect("path").exists());
        assert_eq!(STAGED_PREVIEWS.load(Ordering::Acquire), 0);

        let mut staged = Vec::new();
        for _ in 0..MAX_STAGED_PREVIEWS {
            staged.push(
                transfer(".jpg".into(), Duration::from_secs(5), |f, _| {
                    f.write_all(b"img").map_err(|e| e.to_string())
                })
                .await
                .expect("staged"),
            );
        }
        let err = transfer(String::new(), Duration::from_secs(5), |_, _| {
            panic!("must not start")
        })
        .await
        .err()
        .expect("slot error");
        assert!(err.contains("Too many"));
        let paths: Vec<_> = staged.iter().map(|f| f.path().to_owned()).collect();
        drop(staged);
        assert!(paths.iter().all(|p| !p.exists()) && StagingPermit::acquire().is_ok());
    });
}
