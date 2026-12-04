// SPDX-License-Identifier: MIT

use std::{
    os::unix::fs::PermissionsExt,
    sync::{Arc, Mutex},
};

use super::*;
use crate::{
    adapters::gio_close::tests::closed_on_the_ui_thread_once_answered_and_let_go,
    model::{Location, MetadataValue},
    services::PreviewRequestId,
};

fn uri_request(path: &Path, name: &str) -> PreviewRequest {
    let mut req = preview_request(Location::uri(gio::File::for_path(path).uri()), name);
    req.id = PreviewRequestId(91);
    req.entry.modified_unix_seconds = MetadataValue::Known(1);
    req
}

#[test]
fn remote_video_image_webp_and_rejection_staging_lifecycle() {
    crate::test_support::isolated_test(
        "adapters::local_preview::tests::remote_preview::remote_video_image_webp_and_rejection_staging_lifecycle",
        || {
            let fixture = tempfile::tempdir().expect("fixture");
            let ctx = glib::MainContext::default();
            let _owner = ctx.acquire().expect("ctx");
            let provider = software_provider();

            // URI video retains private 0o600 input across clones & worker exit, rejects oversized.
            let orig = fixture.path().join("clip.MOV");
            fs::write(&orig, b"remote video").expect("w");
            let mut req = uri_request(&orig, "clip.MOV");
            req.entry.size = MetadataValue::Known(100 * 1024 * 1024);
            let (events, emit) = event_recorder();
            let handle = provider.load(req, emit);
            wait_for_first_event(&ctx, &events);
            let PreviewEvent::Ready(Preview {
                content: PreviewContent::SandboxedMedia { media },
                ..
            }) = events.borrow_mut().pop().expect("ready")
            else {
                panic!("video");
            };
            let staged = media.path.clone();
            assert!(
                staged != orig
                    && media.input_owner.is_some()
                    && fs::metadata(&staged).expect("m").permissions().mode() & 0o777 == 0o600
            );
            let worker_src = media.clone();
            let (tx, rx) = std::sync::mpsc::channel();
            let worker = std::thread::spawn(move || {
                rx.recv_timeout(Duration::from_secs(5)).expect("rel");
                assert_eq!(fs::read(&worker_src.path).expect("r"), b"remote video");
                drop(worker_src);
            });
            drop((handle, media));
            assert!(staged.exists());
            tx.send(()).expect("rel");
            worker.join().expect("join");
            assert!(
                !staged.exists() && crate::adapters::thumbnail_cache::lookup(&staged, 1).is_none()
            );

            // URI image stages 0o600 input with extension, cleans up on ok/err, & retains staged input until cancelled decoder exits.
            for fail in [false, true] {
                let p = fixture.path().join("photo.heic");
                fs::write(&p, b"remote content").expect("w");
                let seen = Arc::new(Mutex::new(None));
                let s2 = seen.clone();
                let events = load_until_first_event(
                    &provider,
                    &ctx,
                    uri_request(&p, "photo.heic"),
                    move |path, op, _, _, _| {
                        assert!(
                            matches!(op, ParseOperation::PreviewImage)
                                && path.extension().and_then(|e| e.to_str()) == Some("heic")
                        );
                        assert_eq!(
                            fs::metadata(path).expect("m").permissions().mode() & 0o777,
                            0o600
                        );
                        *s2.lock().expect("l") = Some(path.to_owned());
                        if fail {
                            Err("decoder failure".into())
                        } else {
                            Ok(parse_output(b"rendered".to_vec(), 0, 2))
                        }
                    },
                );
                assert_eq!(matches!(events.as_slice(), [PreviewEvent::Ready(_)]), !fail);
                let sp = seen.lock().expect("l").clone().expect("ran");
                assert!(
                    !sp.exists()
                        && PREVIEW_CACHE.with(|c| c.borrow().entries.keys().all(|k| k.path != sp))
                );
            }

            let cp = fixture.path().join("cancel.jpg");
            fs::write(&cp, b"remote photo").expect("w");
            let (events, emit) = event_recorder();
            let (started, rx_started) = oneshot::channel();
            let (finish, rx_finish) = std::sync::mpsc::channel();
            let handle = provider.load_with_renderer(
                uri_request(&cp, "cancel.jpg"),
                emit,
                move |p, _, _, _, c| {
                    started.send(p.to_owned()).expect("s");
                    rx_finish.recv_timeout(Duration::from_secs(5)).expect("r");
                    assert!(c.is_cancelled() && p.exists());
                    Err("cancelled".into())
                },
            );
            ctx.block_on(async {
                let path = rx_started.await.expect("s");
                drop(handle);
                glib::timeout_future(Duration::from_millis(10)).await;
                assert!(path.exists());
                finish.send(()).expect("r");
                let deadline = std::time::Instant::now() + Duration::from_secs(5);
                while path.exists() && std::time::Instant::now() < deadline {
                    glib::timeout_future(Duration::from_millis(2)).await;
                }
                assert!(!path.exists());
            });
            assert!(events.borrow().is_empty());

            // Unsupported/oversized remote inputs fail before transfer; animated WebP stages as SandboxedMedia.
            for (name, size, needle) in [
                ("r.pdf", MetadataValue::Unknown, "Remote PDF"),
                ("r.stl", MetadataValue::Unknown, "Remote model"),
                ("p.jpg", MetadataValue::Known(65 * 1024 * 1024), "67.1 MB"),
                (
                    "big.mov",
                    MetadataValue::Known(257 * 1024 * 1024),
                    "268.4 MB",
                ),
            ] {
                let mut req = uri_request(&Path::new("/nonexistent").join(name), name);
                req.entry.size = size;
                let ev = load_until_first_event(&provider, &ctx, req, |_, _, _, _, _| {
                    panic!("rendered")
                });
                assert!(
                    matches!(ev.as_slice(), [PreviewEvent::Failed { message, .. }] if message.contains(needle)),
                    "{name}"
                );
            }
            let anim = fixture.path().join("loop.webp");
            fs::write(
                &anim,
                b"RIFF\x16\0\0\0WEBPVP8X\x0a\0\0\0\x12\0\0\0\x01\0\0\x01\0\0",
            )
            .expect("w");
            let ev = load_until_first_event(
                &provider,
                &ctx,
                uri_request(&anim, "loop.webp"),
                |_, _, _, _, _| panic!("rasterized"),
            );
            let PreviewEvent::Ready(Preview {
                content: PreviewContent::SandboxedMedia { media },
                ..
            }) = &ev[0]
            else {
                panic!("media")
            };
            let sp = media.path.clone();
            assert!(sp != anim && sp.exists());
            drop(ev);
            assert!(!sp.exists());
        },
    );
}

#[test]
fn a_remote_text_stream_answered_as_the_preview_lets_go_closes_on_a_worker() {
    assert!(!closed_on_the_ui_thread_once_answered_and_let_go(
        |file| async move {
            let _ = read_text(&file, None, 64).await;
        }
    ));
}
