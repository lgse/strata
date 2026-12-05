// SPDX-License-Identifier: MIT

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::{ListenerGuard, Listeners};

type Callback = Rc<dyn Fn()>;

#[test]
fn listeners_notify_support_reentrant_unsubscribe_and_do_not_retain_registry() {
    let listeners: Rc<Listeners<Callback>> = Rc::new(Listeners::new());
    let calls = Rc::new(Cell::new(0));
    let inc = || -> Callback {
        let c = calls.clone();
        Rc::new(move || c.set(c.get() + 1))
    };
    let (g1, g2) = (listeners.add(inc()), listeners.add(inc()));
    listeners.notify(|cb| cb());
    assert_eq!(calls.get(), 2);
    drop(g1);
    listeners.notify(|cb| cb());
    assert_eq!(calls.get(), 3);
    drop(g2);
    assert!(listeners.is_empty());

    // Re-entrant unsubscribe during notification.
    let guard: Rc<RefCell<Option<ListenerGuard<Callback>>>> = Rc::new(RefCell::new(None));
    let slot = guard.clone();
    guard.borrow_mut().replace(listeners.add(Rc::new(move || {
        slot.borrow_mut().take();
    })));
    listeners.notify(|cb| cb());
    assert!(listeners.is_empty());

    // Guard does not keep registry alive.
    let kept = listeners.add(Rc::new(|| {}));
    let weak = Rc::downgrade(&listeners);
    drop(listeners);
    assert!(weak.upgrade().is_none());
    drop(kept);
}
