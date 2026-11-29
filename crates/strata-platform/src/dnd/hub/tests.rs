// SPDX-License-Identifier: MIT

use std::cell::Cell;
use std::sync::Arc;

use super::{Job, Posters, Release};

thread_local! {
    pub(crate) static FAKE_START: Cell<Option<Release>> = const { Cell::new(None) };
    static NEXT: Cell<u64> = const { Cell::new(0) };
}

pub(super) fn next_id() -> u64 {
    NEXT.with(|n| {
        n.set(n.get() + 1);
        n.get()
    })
}

#[test]
fn a_window_attached_again_keeps_one_poster() {
    let posters = Posters::default();
    let noop = || -> super::Poster { Arc::new(|_: Job| {}) };
    posters.set("main", noop());
    posters.set("second", noop());
    for _ in 0..10 {
        posters.set("main", noop());
    }
    assert_eq!(posters.len(), 2);
}

#[test]
fn removing_a_window_drops_only_its_poster() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let posters = Posters::default();
    let main_wakes = Arc::new(AtomicUsize::new(0));
    let second_wakes = Arc::new(AtomicUsize::new(0));
    let m = main_wakes.clone();
    posters.set(
        "main",
        Arc::new(move |_: Job| {
            m.fetch_add(1, Ordering::Relaxed);
        }),
    );
    let s = second_wakes.clone();
    posters.set(
        "second",
        Arc::new(move |_: Job| {
            s.fetch_add(1, Ordering::Relaxed);
        }),
    );
    assert!(posters.remove("second"));
    assert!(!posters.remove("second"));
    assert_eq!(posters.len(), 1);
    posters.wake_all();
    assert_eq!(main_wakes.load(Ordering::Relaxed), 1);
    assert_eq!(second_wakes.load(Ordering::Relaxed), 0);
}
