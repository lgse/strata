// SPDX-License-Identifier: MIT

use super::*;

fn notices(events: &RefCell<Vec<BrowserEvent>>) -> Vec<(usize, bool)> {
    events
        .borrow()
        .iter()
        .filter_map(|e| match e {
            BrowserEvent::ColumnNotResponding {
                depth,
                not_responding,
            } => Some((*depth, *not_responding)),
            _ => None,
        })
        .collect()
}

fn shown(browser: &Browser, depth: usize) -> bool {
    browser
        .column_snapshot(depth)
        .is_some_and(|c| c.not_responding)
}

#[test]
fn not_responding_notices_follow_stalls_outside_requests_load_failures_and_visibility() {
    // 1. Mount stops answering -> shows notice until answering again; visibility gates following.
    let (source, share, browser, clock) = open_net("/net/share", network(1));
    let events = recorded(&browser);
    assert!(!browser.freshness.following.get());
    source.hold_checks.set(true);
    clock.tick_at(15);
    assert!(browser.freshness.following.get());
    source.answer_held_checks();
    assert!(!browser.freshness.following.get());

    source.responsiveness.set(Responsiveness::Stalled);
    clock.tick_at(30);
    assert!(notices(&events).is_empty() && browser.freshness.following.get());
    let input = browser.freshness_input();
    set_presence(&browser, Presence::Hidden);
    assert!(!browser.freshness.following.get());
    browser.set_freshness(input);
    assert!(browser.freshness.following.get());

    source.responsiveness.set(Responsiveness::NotResponding);
    browser.follow_responsiveness();
    assert_eq!(notices(&events), [(0, true)]);
    assert!(
        shown(&browser, 0) && names_at(&browser, 0) == ["listed"] && source.loads_of(&share) == 1
    );
    source.responsiveness.set(Responsiveness::Answering);
    browser.follow_responsiveness();
    assert_eq!(notices(&events), [(0, true), (0, false)]);
    assert!(!shown(&browser, 0) && !browser.freshness.following.get());

    // 2. Request from elsewhere notifies follower even with network watching disabled; notice stays off failed column.
    let (source, _, browser, _) = open_net("/net/share", network(1));
    let sub = source.add("/net/share/sub", network(2), Some(Watching::Live));
    browser.set_freshness(FreshnessInput {
        presence: Presence::Focused,
        watch_network_folders: false,
        ..browser.freshness_input()
    });
    source.fail_loads.set(true);
    browser.show_child(0, sub);
    let events = recorded(&browser);
    source.responsiveness.set(Responsiveness::NotResponding);
    for notify in source.followers.borrow().clone() {
        notify();
    }
    assert_eq!(notices(&events), [(0, true)]);
    assert!(shown(&browser, 0) && !shown(&browser, 1));
}
