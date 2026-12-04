// SPDX-License-Identifier: MIT

use super::*;

const BURST: usize = 2_000;

struct Watched {
    browser: Rc<Browser>,
    events: Rc<RefCell<Vec<BrowserEvent>>>,
    notify: WatchCallback,
}

fn watched_browser() -> Watched {
    let notify = Rc::new(RefCell::new(None::<WatchCallback>));
    let browser = Browser::new(Rc::new(WatchingFileSource {
        notify: notify.clone(),
    }));
    let events = observe_events(&browser);
    browser.navigate(loc("/fixture"));
    events.borrow_mut().clear();
    let notify = notify.borrow().clone().expect("ok");
    Watched {
        browser,
        events,
        notify,
    }
}

fn report_entries(w: &Watched, prefix: &str) {
    for i in 0..BURST {
        (w.notify)(DirectoryChange::Upsert(batch_entry(&format!(
            "{prefix}-{i:04}"
        ))));
    }
}

fn report_burst(w: &Watched) {
    report_entries(w, "new");
    (w.notify)(DirectoryChange::Remove(batch_entry("new-0000").location));
}

fn cursor_reports(events: &RefCell<Vec<BrowserEvent>>) -> Vec<&'static str> {
    events
        .borrow()
        .iter()
        .filter_map(|e| match e {
            BrowserEvent::SelectionSetChanged { .. } => Some("selection"),
            BrowserEvent::FocusChanged {
                triggered_by_removal: true,
                ..
            } => Some("focus after removal"),
            BrowserEvent::FocusChanged { .. } => Some("focus"),
            _ => None,
        })
        .collect()
}

fn settle(browser: &Rc<Browser>) {
    pump_until(|| !browser.live_changes.batching.get());
}

#[test]
fn monitor_bursts_batch_flush_on_operation_track_cursor_rescan_and_drop_timer() {
    let _serial = lock_async();
    let expected: Vec<String> = std::iter::once("child".to_owned())
        .chain((1..BURST).map(|i| format!("new-{i:04}")))
        .collect();

    // Burst lands in order through fewer batches than changes, and cursor reports only on removal.
    let w = watched_browser();
    report_burst(&w);
    assert!(column_names(&w.browser, 0).len() < BURST);
    settle(&w.browser);
    assert_eq!(column_names(&w.browser, 0), expected);
    assert!(count_ev!(w.events, BrowserEvent::EntriesSpliced { .. }) < BURST / 2);

    let cursor = column_names(&w.browser, 0)
        .iter()
        .position(|n| n == "new-0001")
        .expect("ok");
    w.browser.select(0, cursor);
    w.events.borrow_mut().clear();
    report_entries(&w, "later");
    assert!(w.browser.live_changes.batching.get());
    settle(&w.browser);
    assert!(cursor_reports(&w.events).is_empty());

    report_entries(&w, "last");
    (w.notify)(DirectoryChange::Remove(batch_entry("new-0001").location));
    settle(&w.browser);
    assert_eq!(
        cursor_reports(&w.events),
        ["selection", "focus after removal"]
    );

    // Starting an operation flushes queued burst immediately; subsequent changes wait for terminal.
    let w = watched_browser();
    let root = loc("/fixture");
    report_burst(&w);
    assert!(column_names(&w.browser, 0).len() < BURST);
    let id = w.browser.begin_operation();
    w.browser.deletion_operation.set(true);
    assert_eq!(column_names(&w.browser, 0), expected);
    let cb = w.browser.operation_callback(id, false, HashSet::new());
    w.browser.handle_directory_change(
        0,
        &root,
        DirectoryChange::Remove(batch_entry("new-0001").location),
    );
    settle(&w.browser);
    assert_eq!(column_names(&w.browser, 0), expected);
    cb(op_deleted(id, Vec::new()));
    let mut remaining = expected;
    remaining.retain(|n| n != "new-0001");
    assert_eq!(column_names(&w.browser, 0), remaining);

    // Rescan during burst reloads folder; dropping browser destroys pending flush timer.
    let w = watched_browser();
    report_burst(&w);
    (w.notify)(DirectoryChange::Rescan);
    settle(&w.browser);
    assert_eq!(column_names(&w.browser, 0), ["child"]);

    let w = watched_browser();
    report_burst(&w);
    let flush = gio::glib::MainContext::default()
        .find_source_by_id(w.browser.live_changes.timer.borrow().as_ref().expect("ok"))
        .expect("ok");
    drop(w);
    assert!(flush.is_destroyed());
}
