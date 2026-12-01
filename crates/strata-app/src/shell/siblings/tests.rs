// SPDX-License-Identifier: MIT

use std::rc::Rc;

use strata_fs::{adapters::LocalFileSource, app::Browser};

use super::{OPEN, all_browsers, next_id, register, register_tab_browser, unregister};
use crate::{App, slots::Inbox};

fn registered_count(id: u64) -> Option<usize> {
    OPEN.with(|open| {
        open.borrow()
            .iter()
            .find(|w| w.id == id)
            .map(|w| w.browsers.len())
    })
}

#[test]
fn all_browsers_collects_deduplicates_and_prunes_dead_entries() {
    let (id_a, id_b) = (next_id(), next_id());
    let (inbox_a, inbox_b) = (Inbox::<App>::new(), Inbox::<App>::new());
    let mk = || Browser::new(Rc::new(LocalFileSource));
    let (a1, a2, b1) = (mk(), mk(), mk());

    register(id_a, &inbox_a.later(), &a1);
    register_tab_browser(id_a, &a2);
    register_tab_browser(id_a, &a2);
    register(id_b, &inbox_b.later(), &b1);
    assert_eq!(
        (registered_count(id_a), registered_count(id_b)),
        (Some(3), Some(1))
    );

    let live = all_browsers();
    assert!(
        [&a1, &a2, &b1]
            .iter()
            .all(|t| live.iter().any(|b| Rc::ptr_eq(b, t)))
    );
    assert_eq!(live.iter().filter(|b| Rc::ptr_eq(b, &a2)).count(), 1);

    let weak_a2 = Rc::downgrade(&a2);
    drop((a2, live));
    assert_eq!(weak_a2.strong_count(), 0);
    let after_tab = all_browsers();
    assert!(
        [&a1, &b1]
            .iter()
            .all(|t| after_tab.iter().any(|b| Rc::ptr_eq(b, t)))
    );
    assert_eq!(registered_count(id_a), Some(1));
    drop(after_tab);

    drop(inbox_b);
    let after_win = all_browsers();
    assert!(after_win.iter().any(|b| Rc::ptr_eq(b, &a1)));
    assert!(!after_win.iter().any(|b| Rc::ptr_eq(b, &b1)));
    assert_eq!(registered_count(id_b), None);
    drop(after_win);

    unregister(id_a);
    assert!(!all_browsers().iter().any(|b| Rc::ptr_eq(b, &a1)));
    assert_eq!(registered_count(id_a), None);
}
