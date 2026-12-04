// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn stamp_checks_serialization_backoff_stale_nav_and_eligibility() {
    // 1. Unchanged stamp never relists; changed stamp relists; same-mount relists serialize.
    let (source, share, browser, clock) = open_net("/net/share", network(1));
    let sub = source.add("/net/share/sub", network(2), Some(Watching::Live));
    browser.show_child(0, sub.clone());
    source.change(&sub, &["listed", "added"]);
    clock.tick_at(15);
    assert_eq!((source.checks_of(&share), source.checks_of(&sub)), (1, 1));
    assert_eq!((source.loads_of(&share), source.loads_of(&sub)), (1, 2));
    assert_eq!(names_at(&browser, 1), ["added", "listed"]);

    source.change(&share, &["listed", "added"]);
    source.change(&sub, &["listed", "added", "second"]);
    source.hold_loads.set(true);
    clock.tick_at(30);
    assert_eq!((source.loads_of(&share), source.loads_of(&sub)), (2, 2));
    source.finish_held_loads();
    source.finish_held_loads();
    assert_eq!(names_at(&browser, 0), ["added", "listed"]);
    assert_eq!(names_at(&browser, 1), ["added", "listed", "second"]);

    // 2. Backoff after 20 unchanged checks, resetting on change.
    let (source, share, _browser, clock) = open_net_as("/net/share", network(1), true);
    for s in (3..=60).step_by(3) {
        clock.tick_at(s);
    }
    clock.tick_at(63);
    assert_eq!(source.checks_of(&share), 20);
    clock.tick_at(66);
    assert_eq!(source.checks_of(&share), 21);
    source.change(&share, &["listed", "added"]);
    clock.tick_at(72);
    clock.tick_at(75);
    assert_eq!((source.loads_of(&share), source.checks_of(&share)), (2, 23));

    // 3. Stale answer after navigating away is ignored while remaining column applies.
    let (source, share, browser, clock) = open_net("/net/share", network(1));
    let sub = source.add("/net/share/sub", network(2), Some(Watching::Live));
    let other = source.add("/net/share/other", network(3), Some(Watching::Live));
    browser.show_child(0, sub.clone());
    source.hold_checks.set(true);
    clock.tick_at(15);
    browser.show_child(0, other.clone());
    source.change(&share, &["listed", "added"]);
    source.change(&sub, &["listed", "added"]);
    source.answer_held_checks();
    assert_eq!(
        (
            source.loads_of(&share),
            source.loads_of(&sub),
            source.loads_of(&other)
        ),
        (2, 1, 1)
    );
    assert_eq!(names_at(&browser, 0), ["added", "listed"]);

    // 4. Monitored local skipped; unmonitored local checked; watch_network_folders gates network checks.
    let source = Rc::new(Folders::default());
    let home = source.add("/home/me", local(1), Some(Watching::Live));
    let nas = source.add("/home/me/nas", network(2), Some(Watching::Live));
    let (browser, clock) = browser_on(&source);
    browser.navigate(home.clone());
    assert_eq!(clock.armed(), None);
    browser.show_child(0, nas.clone());
    assert_eq!(clock.armed(), Some(Duration::from_secs(15)));
    clock.tick_at(15);
    assert_eq!((source.checks_of(&home), source.checks_of(&nas)), (0, 1));

    let source = Rc::new(Folders::default());
    let docs = source.add("/home/me/docs", local(1), None);
    let nas = source.add("/home/me/docs/nas", network(2), None);
    let (browser, clock) = browser_on(&source);
    let watch = |on| {
        browser.set_freshness(FreshnessInput {
            presence: Presence::Focused,
            watch_network_folders: on,
            ..browser.freshness_input()
        })
    };
    watch(false);
    browser.navigate(docs.clone());
    browser.show_child(0, nas.clone());
    source.change(&nas, &["listed", "added"]);
    clock.tick_at(3);
    assert_eq!((source.checks_of(&docs), source.checks_of(&nas)), (1, 0));
    watch(true);
    clock.tick_at(6);
    assert_eq!((source.checks_of(&docs), source.checks_of(&nas)), (2, 1));
    assert_eq!(names_at(&browser, 1), ["added", "listed"]);

    // 5. Active operations skip checks until dropped.
    let (source, share, _browser, clock) = open_net("/freshness/written", network(1));
    source.change(&share, &["listed", "added"]);
    let act = writing_into(&share);
    clock.tick_at(15);
    assert_eq!((source.checks_of(&share), source.loads_of(&share)), (0, 1));
    drop(act);
    clock.tick_at(30);
    assert_eq!((source.checks_of(&share), source.loads_of(&share)), (1, 2));
}
