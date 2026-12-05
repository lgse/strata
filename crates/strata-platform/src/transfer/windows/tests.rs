// SPDX-License-Identifier: MIT

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use super::*;

#[derive(Clone)]
struct Fake {
    key: String,
    rev: u32,
    open: Arc<AtomicBool>,
}

impl Fake {
    fn new(key: &str, rev: u32) -> Self {
        Fake {
            key: key.into(),
            rev,
            open: Arc::new(AtomicBool::new(true)),
        }
    }
}

impl Window for Fake {
    fn key(&self) -> &str {
        &self.key
    }
    fn is_open(&self) -> bool {
        self.open.load(Ordering::SeqCst)
    }
}

#[test]
fn window_registry_prune_replace_detach_and_multi_owner_refcounting() {
    let w = Windows::default();
    let closed = Fake::new("closed", 0);
    w.attach(closed.clone());
    w.attach(Fake::new("main", 1));
    w.attach(Fake::new("main", 2));
    assert_eq!(
        (
            w.len(),
            w.find(|f| f.rev == 2).as_deref(),
            w.find(|f| f.rev == 1)
        ),
        (2, Some("main"), None)
    );

    closed.open.store(false, Ordering::SeqCst);
    w.prune();
    assert_eq!((w.len(), w.find(|_| true).as_deref()), (1, Some("main")));
    assert!(w.detach("main") && !w.detach("main") && w.len() == 0);

    const A: u8 = 1 << 1;
    const B: u8 = 1 << 2;
    w.attach_owner(Fake::new("win", 1), A);
    w.attach_owner(Fake::new("win", 2), B);
    w.attach_owner(Fake::new("win", 3), A);
    assert_eq!(
        (w.len(), w.find(|f| f.rev == 3).as_deref()),
        (1, Some("win"))
    );
    assert!(w.detach_owner("win", A) && !w.detach_owner("win", A) && w.len() == 1);
    assert!(w.detach_owner("win", B) && w.len() == 0);
}
