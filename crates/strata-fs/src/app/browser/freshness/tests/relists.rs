// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn relists_duty_cycle_failure_preservation_truncation_and_staged_publishing() {
    let _serial = lock_async();

    // 1. Relist waits 10x its duration whether shown, truncated, or failed.
    for (row, trunc, fail, shown) in [
        ("shown", false, false, &["added", "listed"][..]),
        ("truncated", true, false, &["listed"]),
        ("failed", false, true, &["listed"]),
    ] {
        let (source, share, browser, clock) = open_net("/net/share", network(1));
        source.hold_loads.set(true);
        source.truncate_loads.set(trunc);
        source.fail_loads.set(fail);
        source.change(&share, &["listed", "added"]);
        clock.tick_at(15);
        clock.at(20);
        source.finish_held_loads();
        assert_eq!(
            (source.loads_of(&share), names_at(&browser, 0)),
            (2, owned(shown)),
            "{row}"
        );
        clock.tick_at(69);
        assert_eq!(source.checks_of(&share), 1, "{row}");
        clock.tick_at(70);
        assert_eq!(source.checks_of(&share), 2, "{row}");
    }

    // Time spent waiting for a slow mount does not count as the listing's duration.
    let (source, share, browser, clock) = open_net("/net/share", network(1));
    source.queue_loads.set(true);
    browser.refresh_all();
    clock.at(8);
    source.run_queued_loads();
    clock.tick_at(22);
    assert_eq!(source.checks_of(&share), 0);
    clock.tick_at(23);
    assert_eq!(source.checks_of(&share), 1);

    // 2. Failed background relist keeps listing & live upserts, then succeeds on retry.
    let (source, share, browser, clock) = open_net("/net/share", network(1));
    let events = recorded(&browser);
    source.change(&share, &["listed", "added"]);
    source.hold_loads.set(true);
    source.fail_loads.set(true);
    clock.tick_at(15);
    source.notify(&share, DirectoryChange::Upsert(entry(&share, "made here")));
    source.finish_held_loads();
    assert_eq!(names_at(&browser, 0), ["listed", "made here"]);
    assert_eq!(
        browser.state.borrow().columns[0].load_state,
        LoadState::Ready
    );
    source.hold_loads.set(false);
    source.fail_loads.set(false);
    clock.tick_at(30);
    assert_eq!(count_ev!(events, BrowserEvent::LoadFailed { .. }), 0);
    assert_eq!(names_at(&browser, 0), ["added", "listed"]);

    // 3. Stalled refresh keeps rows without LoadFailed or ColumnReloaded.
    for oot in [false, true] {
        let (source, _share, browser, _) = open_net("/net/share", network(1));
        source.probes_run_out_of_time.set(oot);
        let events = recorded(&browser);
        source.responsiveness.set(Responsiveness::Stalled);
        browser.refresh_all();
        assert_eq!(names_at(&browser, 0), ["listed"]);
        assert_eq!(
            count_ev!(
                events,
                BrowserEvent::ColumnReloaded { .. } | BrowserEvent::LoadFailed { .. }
            ),
            0
        );
    }

    // 4. Truncated relist keeps complete listing unless already truncated or at entry cap.
    let at_cap: Vec<String> = (0..crate::app::browser::MAX_DIRECTORY_ENTRIES)
        .map(|i| format!("e {i}"))
        .collect();
    for (row, trunc_before, listed, kept) in [
        ("complete", false, 2, true),
        ("trunc before", true, 2, false),
        ("at cap", false, at_cap.len(), false),
    ] {
        let source = Rc::new(Folders::default());
        let share = source.add("/net/share", network(1), Some(Watching::Live));
        let (browser, clock) = browser_on(&source);
        source.truncate_loads.set(trunc_before);
        browser.navigate(share.clone());
        let names: Vec<&str> = if listed == 2 {
            vec!["listed", "added"]
        } else {
            at_cap.iter().map(String::as_str).collect()
        };
        source.change(&share, &names);
        source.truncate_loads.set(true);
        clock.tick_at(15);
        let dl = Instant::now() + Duration::from_secs(10);
        while !browser.settled(0) && Instant::now() < dl {
            glib::MainContext::default().iteration(false);
        }
        let exp = if kept { (1, false) } else { (listed, true) };
        assert_eq!(
            (
                names_at(&browser, 0).len(),
                browser.state.borrow().columns[0].truncated
            ),
            exp,
            "{row}"
        );
    }

    // 5. Refresh kept while 1000 rows are publishing delivers every row.
    let big: Vec<String> = (0..1000).map(|i| format!("entry {i:04}")).collect();
    let big_refs: Vec<&str> = big.iter().map(String::as_str).collect();
    for case in ["refused", "failed_relist"] {
        let source = Rc::new(Folders::default());
        let share = source.add("/net/share", network(1), Some(Watching::Live));
        let (browser, clock) = browser_on(&source);
        let events = recorded(&browser);
        if case == "failed_relist" {
            browser.navigate(share.clone());
            source.change(&share, &big_refs);
            source.queue_loads.set(true);
            browser.reload_active();
            source.queue_loads.set(false);
            source.run_queued_loads();
            source.fail_loads.set(true);
            clock.tick_at(15);
        } else {
            source.change_names_only(&share, &big_refs);
            browser.navigate(share.clone());
            source.responsiveness.set(Responsiveness::Stalled);
            browser.reload_active();
        }
        let dl = Instant::now() + Duration::from_secs(10);
        while !browser.staged_publishes.borrow().is_empty() && Instant::now() < dl {
            glib::MainContext::default().iteration(false);
        }
        let shown = events.borrow().iter().fold(0, |n, e| match e {
            BrowserEvent::EntriesReplaced { depth: 0, count } => *count,
            BrowserEvent::EntriesPublished {
                depth: 0, count, ..
            } => n + count,
            BrowserEvent::ColumnReloaded { depth: 0 } => 0,
            _ => n,
        });
        assert_eq!(
            (shown, browser.state.borrow().columns[0].entries.len()),
            (big.len(), big.len()),
            "{case}"
        );
    }
}
