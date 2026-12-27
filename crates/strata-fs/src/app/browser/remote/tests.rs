// SPDX-License-Identifier: MIT

use std::sync::Arc;

use std::{cell::RefCell, rc::Rc};

use super::*;
use crate::app::browser::tests::support::{
    PendingSource, batch_event, count_ev, entry_at, finish_event, has_ev, loc, lock_async,
    observe_events, uri,
};
use crate::model::EntryKind;
use crate::services::DirectoryEvent;

fn entry(i: usize) -> FileEntry {
    entry_at(
        uri(&format!("sftp://example.test/entry-{i}")),
        EntryKind::File,
    )
}

fn fixture() -> (Rc<Browser>, Rc<RefCell<Vec<BrowserEvent>>>, RequestId) {
    let browser = Browser::new(Rc::new(PendingSource));
    browser.navigate(uri("sftp://example.test/root"));
    let req = browser.state.borrow().request_id_for_depth(0).expect("ok");
    let events = observe_events(&browser);
    (browser, events, req)
}

fn batch(b: &Rc<Browser>, id: RequestId, idx: impl IntoIterator<Item = usize>) {
    b.handle_directory_event(batch_event(id, idx.into_iter().map(entry).collect()));
}

fn rows(b: &Browser, d: usize) -> usize {
    b.column_snapshot(d).expect("ok").count
}

fn idle(b: &Browser) -> bool {
    let r = b.remote.borrow();
    !r.timer_armed() && r.has_no_work()
}

#[test]
fn camera_priority_shared_timer_capped_drains_supersession_and_reentrancy() {
    let _g = lock_async();
    let ctx = gio::glib::MainContext::default();
    let _owner = ctx.acquire().expect("main context");

    // 1. Camera backlogs yield to input priority and publish small capped chunks.
    let browser = Browser::new(Rc::new(PendingSource));
    browser.navigate(uri("gphoto2://camera/"));
    let req = browser.state.borrow().request_id_for_depth(0).expect("ok");
    let cam = |i| {
        entry_at(
            uri(&format!("gphoto2://camera/202606/photo-{i}.jpg")),
            EntryKind::File,
        )
    };
    let cams: Vec<_> = (0..128 + super::super::COALESCE_ENTRIES).map(cam).collect();
    browser.handle_directory_event(batch_event(req, cams));
    assert_eq!(rows(&browser, 0), super::super::CAMERA_FLUSH_CAP);
    let input = Rc::new(std::cell::Cell::new(false));
    let fired = input.clone();
    gio::glib::idle_add_local_full(gio::glib::Priority::DEFAULT, move || {
        fired.set(true);
        gio::glib::ControlFlow::Break
    });
    std::thread::sleep(super::super::REMOTE_FLUSH_DELAY + std::time::Duration::from_millis(5));
    ctx.iteration(false);
    assert!(input.get() && rows(&browser, 0) == super::super::CAMERA_FLUSH_CAP);
    browser.flush_coalesced_capped(Some(0));
    assert_eq!(rows(&browser, 0), 2 * super::super::CAMERA_FLUSH_CAP);
    browser.cancel_remote_timer();

    // 2. Shared timer across depths & replacing child preserves parent backlog.
    let (browser, events, req) = fixture();
    batch(&browser, req, [0]);
    browser.descend(0, uri("sftp://example.test/root/child"));
    let removed = browser.state.borrow().request_id_for_depth(1).expect("ok");
    batch(&browser, removed, [10]);
    batch(&browser, removed, 11..=523);
    batch(&browser, req, 1..=513);
    let timer = browser
        .remote
        .borrow()
        .flush_timer
        .as_ref()
        .expect("ok")
        .as_raw();
    browser.descend(0, uri("sftp://example.test/root/other"));
    assert_eq!(
        browser
            .remote
            .borrow()
            .flush_timer
            .as_ref()
            .expect("ok")
            .as_raw(),
        timer
    );
    events.borrow_mut().clear();
    browser.flush_coalesced_capped(None);
    assert!(rows(&browser, 0) == 513 && browser.remote.borrow().has_pending(0));
    browser.flush_coalesced_capped(None);
    assert!(rows(&browser, 0) == 514 && idle(&browser));
    assert!(!has_ev!(
        events,
        BrowserEvent::EntriesInserted { depth: 1, .. }
            | BrowserEvent::EntriesReplaced { depth: 1, .. }
    ));

    // 3. Capped drains defer Finished and Failed until empty; superseding discards queued work.
    for failed in [false, true] {
        let (browser, events, req) = fixture();
        batch(&browser, req, [0]);
        events.borrow_mut().clear();
        let total = if failed { 1025 } else { 1536 };
        batch(&browser, req, 1..=total);
        browser.handle_directory_event(if failed {
            DirectoryEvent::Failed {
                request_id: req,
                message: "deferred".into(),
                refused: false,
                denied: false,
                not_mounted: false,
            }
        } else {
            DirectoryEvent::Finished {
                request_id: req,
                truncated: true,
                can_trash: Some(false),
                can_delete: Some(true),
            }
        });
        for _ in 0..2 {
            assert!(browser.column_snapshot(0).expect("ok").loading);
            assert_eq!(
                count_ev!(
                    events,
                    BrowserEvent::LoadFinished { .. } | BrowserEvent::LoadFailed { .. }
                ),
                0
            );
            browser.flush_coalesced_capped(Some(0));
        }
        assert_eq!(rows(&browser, 0), total + 1);
        assert!(!browser.column_snapshot(0).expect("ok").loading && idle(&browser));
        assert_eq!(
            count_ev!(
                events,
                BrowserEvent::LoadFinished { .. } | BrowserEvent::LoadFailed { .. }
            ),
            1
        );
    }

    let (browser, events, req) = fixture();
    batch(&browser, req, [0]);
    batch(&browser, req, 1..=1025);
    browser.handle_directory_event(finish_event(req));
    browser.navigate(loc("/replacement"));
    events.borrow_mut().clear();
    batch(&browser, req, [2]);
    browser.flush_coalesced_capped(None);
    assert!(idle(&browser) && events.borrow().is_empty());

    // 4. Observer reentering queue and clearing remote state does not RefCell-panic.
    let (browser, _, req) = fixture();
    batch(&browser, req, [0]);
    let hit = Rc::new(std::cell::Cell::new(false));
    let (seen, weak) = (hit.clone(), Rc::downgrade(&browser));
    browser.observe(move |e| {
        if matches!(
            e,
            BrowserEvent::EntriesInserted { .. } | BrowserEvent::EntriesReplaced { .. }
        ) && let Some(b) = weak.upgrade()
        {
            seen.set(true);
            b.accumulate_batch(req, 0, vec![Arc::new(entry(9_999))]);
            b.remote.borrow_mut().clear();
        }
    });
    batch(&browser, req, [1]);
    browser.flush_coalesced_capped(Some(0));
    assert!(hit.get() && idle(&browser));
}
