// SPDX-License-Identifier: MIT

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use super::*;

#[test]
fn writer_is_lazy_runs_once_concurrently_and_handles_panic() {
    let runs = Arc::new(AtomicUsize::new(0));
    let c = runs.clone();
    let w = Writer::lazy(move || {
        c.fetch_add(1, Ordering::SeqCst);
        b"data".to_vec()
    });
    let spec = SourceSpec::new().with("text/plain", w.clone());
    assert_eq!((runs.load(Ordering::SeqCst), w.ready()), (0, None));
    assert_eq!(
        spec.writer("text/plain").and_then(Writer::get).as_deref(),
        Some(&b"data"[..])
    );
    assert_eq!(w.get().as_deref(), Some(&b"data"[..]));
    assert_eq!(runs.load(Ordering::SeqCst), 1);

    let runs = Arc::new(AtomicUsize::new(0));
    let c = runs.clone();
    let w = Writer::lazy(move || {
        c.fetch_add(1, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(50));
        vec![7; 1000]
    });
    let readers: Vec<_> = (0..8)
        .map(|_| {
            let w = w.clone();
            std::thread::spawn(move || w.get().map(|b| b.len()))
        })
        .collect();
    for r in readers {
        assert_eq!(r.join().ok().flatten(), Some(1000));
    }
    assert_eq!(runs.load(Ordering::SeqCst), 1);

    let panic_w = Writer::lazy(|| panic!("writer failed"));
    let other = panic_w.clone();
    assert_eq!(
        std::thread::spawn(move || other.get()).join().ok(),
        Some(None)
    );
    assert_eq!(panic_w.get(), None);
}

#[test]
fn repeated_requests_can_withdraw_a_representation() {
    let offered = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let flag = offered.clone();
    let writer = super::Writer::fresh(move || {
        if flag.load(std::sync::atomic::Ordering::Acquire) {
            b"file:///example".to_vec()
        } else {
            Vec::new()
        }
    });
    assert_eq!(
        &*writer.get().expect("requested representation"),
        b"file:///example"
    );
    offered.store(false, std::sync::atomic::Ordering::Release);
    assert!(writer.ready().is_none());
    assert!(
        writer
            .clone()
            .get()
            .expect("requested representation")
            .is_empty()
    );
}
