// SPDX-License-Identifier: MIT

use std::{
    fs,
    future::Future,
    pin::pin,
    sync::mpsc,
    task::{Context, Poll, Waker},
    thread,
    time::Duration,
};

use strata_test_support::{PrivateContext, TestMutex};

use super::{OperationScope, begin, has_active_activity, in_use_within, is_refusal, list};

// Serialize tests that assert `!has_active_activity()` before opening a Listing.
static IDLE_GUARD: TestMutex = TestMutex::new();

fn is_ready(future: impl Future<Output = ()>) -> bool {
    let mut future = pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    matches!(future.as_mut().poll(&mut context), Poll::Ready(()))
}

#[test]
fn listing_opened_while_idle_blocks_fence_drain_until_dropped() {
    let _guard = IDLE_GUARD.lock();
    let root = tempfile::tempdir().expect("root folder");
    let sub = root.path().join("sub");
    fs::create_dir(&sub).expect("sub dir");
    fs::write(sub.join("a.txt"), b"a").expect("a");
    fs::write(sub.join("b.txt"), b"b").expect("b");

    assert!(!has_active_activity(), "no operation or fence active yet");
    let mut listing = list(&sub).expect("idle listing");
    assert!(
        in_use_within(root.path()),
        "an idle listing must register as an active reader"
    );

    let activity = begin(OperationScope::default());
    let real = sub.canonicalize().expect("canonical sub");
    let fence = activity.fence([real]);
    fence.stop_reads();

    assert!(
        listing.stopped(),
        "stop_reads must mark an idle listing stopped even before next()"
    );
    assert!(
        !is_ready(fence.drained()),
        "Fence::drained must wait while an idle listing is still open"
    );

    let drained = fence.drained();
    let (done_tx, done_rx) = mpsc::channel();
    let waiter = thread::spawn(move || {
        PrivateContext::new().block_on(drained);
        let _ = done_tx.send(());
    });

    assert!(
        done_rx.recv_timeout(Duration::from_millis(40)).is_err(),
        "drained waiter must stay blocked while Listing is held"
    );

    let refused = listing.next().expect("refusal item");
    assert!(refused.is_err_and(|error| is_refusal(&error)));
    assert!(listing.next().is_none(), "a stopped listing ends");
    assert!(
        !is_ready(fence.drained()),
        "Fence::drained must wait until the Listing itself is dropped"
    );

    drop(listing);

    done_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("Fence::drained resolves once Listing drops");
    waiter.join().expect("waiter thread");
    assert!(!in_use_within(root.path()));
}

#[test]
fn listing_through_symlink_while_idle_blocks_canonical_fence_until_dropped() {
    let _guard = IDLE_GUARD.lock();
    let root = tempfile::tempdir().expect("root folder");
    let real = root.path().canonicalize().expect("root path").join("real");
    fs::create_dir(&real).expect("real dir");
    fs::write(real.join("item.txt"), b"item").expect("item");
    let link = root.path().join("link");
    std::os::unix::fs::symlink(&real, &link).expect("symlink");

    assert!(!has_active_activity(), "no operation or fence active yet");
    let listing = list(&link).expect("idle symlink listing");

    let activity = begin(OperationScope::default());
    let fence = activity.fence([real]);
    fence.stop_reads();

    assert!(listing.stopped());
    assert!(
        !is_ready(fence.drained()),
        "canonical fence must wait for an idle listing opened through a symlink"
    );

    drop(listing);
    assert!(is_ready(fence.drained()));
}
