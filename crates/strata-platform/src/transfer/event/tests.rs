// SPDX-License-Identifier: MIT

use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;

#[test]
fn dropped_subscription_stops_receiving_and_is_pruned() {
    let subs = Subscribers::default();
    let (kept_n, dropped_n) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let cnt = |n: &Arc<AtomicUsize>| {
        let n = n.clone();
        Arc::new(move || {
            n.fetch_add(1, Ordering::SeqCst);
        })
    };
    let kept = subs.add(cnt(&kept_n));
    let dropped = subs.add(cnt(&dropped_n));
    subs.emit(vec![Event::DragLeave]);
    assert_eq!(
        (
            kept_n.load(Ordering::SeqCst),
            dropped_n.load(Ordering::SeqCst)
        ),
        (1, 1)
    );
    drop(dropped);
    subs.emit(vec![Event::DragLeave, Event::Drop]);
    assert_eq!(
        (
            kept_n.load(Ordering::SeqCst),
            dropped_n.load(Ordering::SeqCst)
        ),
        (2, 1)
    );
    assert_eq!((kept.drain().len(), subs.0.lock().unwrap().len()), (3, 1));
}
