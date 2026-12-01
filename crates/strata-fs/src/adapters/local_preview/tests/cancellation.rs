// SPDX-License-Identifier: MIT

use super::*;
use crate::test_support::PrivateContext;

fn gated_renderer(
    started: oneshot::Sender<()>,
    finish: std::sync::mpsc::Receiver<()>,
    output: Result<crate::sandbox::ParseOutput, String>,
) -> impl FnOnce(
    &Path,
    ParseOperation,
    i32,
    MediaPreviewBackend,
    &Cancellation,
) -> Result<crate::sandbox::ParseOutput, String>
+ Send
+ 'static {
    move |_, _, _, _, cancellation| {
        started.send(()).expect("started");
        finish
            .recv_timeout(Duration::from_secs(10))
            .expect("release");
        assert!(cancellation.is_cancelled());
        output
    }
}

#[test]
fn heavy_queue_serializes_in_order_and_drops_cancelled_waiters() {
    let context = PrivateContext::new();
    context.block_on(async {
        let first = request_heavy_preview_permit()
            .acquire()
            .await
            .expect("first");
        let mut second = request_heavy_preview_permit();
        let mut third = request_heavy_preview_permit();
        let dropped = request_heavy_preview_permit();
        assert!(heavy_preview_is_waiting(&mut second) && heavy_preview_is_waiting(&mut third));
        drop(dropped);
        drop(first);
        let second = second.acquire().await.expect("second");
        assert!(heavy_preview_is_waiting(&mut third));
        drop(second);
        drop(third.acquire().await.expect("third"));
    });
    HEAVY_PREVIEW_QUEUE.with(|q| {
        let q = q.borrow();
        assert_eq!(q.running, 0);
        assert!(q.queued.is_empty());
    });
}

#[test]
fn cancelled_in_flight_renders_and_archive_listings_keep_permit_and_emit_nothing() {
    with_default_main_context(|provider, context| {
        for (filename, succeeds) in [
            ("cancelled.pdf", false),
            ("cancelled.pdf", true),
            ("cancelled.xlsx", false),
            ("cancelled.xlsx", true),
            ("cancelled.stl", false),
            ("cancelled.stl", true),
            ("cancelled.zip", true),
        ] {
            let (events, emit) = event_recorder();
            let (started, rx_started) = oneshot::channel();
            let (finish, rx_finish) = std::sync::mpsc::channel();
            let output = if filename.ends_with(".zip") {
                Ok(parse_output(
                    br#"{"status":"open","entries":[],"message":null}"#.to_vec(),
                    0,
                    0,
                ))
            } else if succeeds {
                Ok(parse_output(
                    br#"{"rows":[["a"],["1"]],"truncated":false}"#.to_vec(),
                    1,
                    2,
                ))
            } else {
                Err("late renderer error".into())
            };
            let req = PreviewRequest {
                pdf_page: 1,
                ..preview_request(crate::model::Location::local(filename), filename)
            };
            let handle =
                provider.load_with_renderer(req, emit, gated_renderer(started, rx_finish, output));
            context.block_on(async {
                rx_started.await.expect("started");
                drop(handle);
                if filename.ends_with(".zip") {
                    finish.send(()).expect("finish");
                    glib::timeout_future(Duration::from_millis(50)).await;
                } else {
                    let mut next = request_heavy_preview_permit();
                    assert!(heavy_preview_is_waiting(&mut next));
                    finish.send(()).expect("finish");
                    drop(next.acquire().await.expect("next"));
                }
            });
            assert!(events.borrow().is_empty(), "{filename} emitted stale event");
        }
    });
}
