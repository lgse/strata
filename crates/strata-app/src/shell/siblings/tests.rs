// SPDX-License-Identifier: MIT

use std::rc::Rc;

use strata_fs::{adapters::LocalFileSource, app::Browser};

use super::{OPEN, all_browsers, next_id, register, register_tab_browser, unregister};
use crate::{App, slots::Inbox};

fn browser() -> Rc<Browser> {
    Browser::new(Rc::new(LocalFileSource))
}

fn registered_browser_count(id: u64) -> Option<usize> {
    OPEN.with(|open| {
        open.borrow()
            .iter()
            .find(|window| window.id == id)
            .map(|window| window.browsers.len())
    })
}

#[test]
fn all_browsers_collects_across_windows_deduplicates_and_prunes_dead_entries() {
    let id_a = next_id();
    let id_b = next_id();
    let inbox_a = Inbox::<App>::new();
    let inbox_b = Inbox::<App>::new();
    let browser_a1 = browser();
    let browser_a2 = browser();
    let browser_b1 = browser();

    register(id_a, &inbox_a.later(), &browser_a1);
    register_tab_browser(id_a, &browser_a2);
    register_tab_browser(id_a, &browser_a2);
    register(id_b, &inbox_b.later(), &browser_b1);
    assert_eq!(registered_browser_count(id_a), Some(3));
    assert_eq!(registered_browser_count(id_b), Some(1));

    let live = all_browsers();
    assert!(live.iter().any(|b| Rc::ptr_eq(b, &browser_a1)));
    assert!(live.iter().any(|b| Rc::ptr_eq(b, &browser_a2)));
    assert!(live.iter().any(|b| Rc::ptr_eq(b, &browser_b1)));
    assert_eq!(
        live.iter().filter(|b| Rc::ptr_eq(b, &browser_a2)).count(),
        1,
        "duplicate tab registrations must be deduplicated"
    );

    // Closing a tab drops its Browser; all_browsers prunes the dead weak entries from OPEN.
    let dropped_a2 = Rc::downgrade(&browser_a2);
    drop(browser_a2);
    drop(live);
    assert_eq!(dropped_a2.strong_count(), 0);
    let after_tab_close = all_browsers();
    assert!(after_tab_close.iter().any(|b| Rc::ptr_eq(b, &browser_a1)));
    assert!(after_tab_close.iter().any(|b| Rc::ptr_eq(b, &browser_b1)));
    assert_eq!(
        registered_browser_count(id_a),
        Some(1),
        "all_browsers must prune dropped tab Weak<Browser> entries from OPEN"
    );
    drop(after_tab_close);

    // Dropping a window's inbox without explicit unregister prunes the dead window from OPEN.
    drop(inbox_b);
    let after_window_drop = all_browsers();
    assert!(after_window_drop.iter().any(|b| Rc::ptr_eq(b, &browser_a1)));
    assert!(!after_window_drop.iter().any(|b| Rc::ptr_eq(b, &browser_b1)));
    assert_eq!(
        registered_browser_count(id_b),
        None,
        "all_browsers must prune dead windows from OPEN"
    );
    drop(after_window_drop);

    unregister(id_a);
    let after_unregister = all_browsers();
    assert!(!after_unregister.iter().any(|b| Rc::ptr_eq(b, &browser_a1)));
    assert_eq!(registered_browser_count(id_a), None);
}
