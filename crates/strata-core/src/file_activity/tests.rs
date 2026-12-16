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

use crate::model::Location;

use super::{
    OperationScope, begin, has_active_activity, in_use_within, is_active_in, is_changing,
    is_refusal, list,
};

static IDLE_GUARD: TestMutex = TestMutex::new();

fn is_ready(future: impl Future<Output = ()>) -> bool {
    let mut future = pin!(future);
    let mut cx = Context::from_waker(Waker::noop());
    matches!(future.as_mut().poll(&mut cx), Poll::Ready(()))
}

#[test]
fn idle_and_symlink_listings_block_canonical_fence_drain_until_dropped() {
    let _guard = IDLE_GUARD.lock();
    let root = tempfile::tempdir().expect("ok");
    let sub = root.path().join("sub");
    fs::create_dir(&sub).expect("ok");
    fs::write(sub.join("a.txt"), b"a").expect("ok");

    assert!(!has_active_activity());
    let mut listing = list(&sub).expect("ok");
    assert!(in_use_within(root.path()));

    let activity = begin(OperationScope::default());
    let fence = activity.fence([sub.canonicalize().expect("ok")]);
    fence.stop_reads();
    assert!(listing.stopped() && !is_ready(fence.drained()));

    let drained = fence.drained();
    let (tx, rx) = mpsc::channel();
    let waiter = thread::spawn(move || {
        PrivateContext::new().block_on(drained);
        let _ = tx.send(());
    });
    assert!(rx.recv_timeout(Duration::from_millis(40)).is_err());
    assert!(listing.next().expect("ok").is_err_and(|e| is_refusal(&e)));
    assert!(listing.next().is_none() && !is_ready(fence.drained()));

    drop(listing);
    rx.recv_timeout(Duration::from_secs(5)).expect("ok");
    waiter.join().expect("ok");
    assert!(!in_use_within(root.path()));
    drop((fence, activity));

    // Symlink listing blocks canonical target fence until dropped.
    let real = root.path().canonicalize().expect("ok").join("real");
    fs::create_dir(&real).expect("ok");
    let link = root.path().join("link");
    std::os::unix::fs::symlink(&real, &link).expect("ok");
    assert!(!has_active_activity());
    let listing = list(&link).expect("ok");
    let activity = begin(OperationScope::default());
    let fence = activity.fence([real]);
    fence.stop_reads();
    assert!(listing.stopped() && !is_ready(fence.drained()));
    drop(listing);
    assert!(is_ready(fence.drained()));
}

#[test]
fn include_and_include_trees_after_end_do_not_leak_registry_refcounts() {
    let _guard = IDLE_GUARD.lock();
    let root = tempfile::tempdir().expect("root");
    let folder = root.path().join("folder");
    let tree = root.path().join("tree");
    let ended = begin(OperationScope::default());
    let _live = begin(OperationScope::default());
    ended.end();
    ended.include(OperationScope {
        roots: vec![root.path().to_owned()],
        folders: vec![folder.clone()],
    });
    ended.include_trees([Location::local(&tree)]);
    assert!(!is_changing(root.path()));
    assert!(!is_active_in(&folder));
    assert!(!is_active_in(&tree.join("child")));
}
