// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn freshness_departures_inaccessible_replaced_unreachable_and_nested_removals() {
    // 1. Inaccessible folder shows failure and stops checking.
    let source = Rc::new(Folders::default());
    let home = source.add("/home/me", local(1), Some(Watching::Live));
    let private = source.add("/home/me/nas", network(2), Some(Watching::Live));
    let (browser, clock) = browser_on(&source);
    browser.navigate(home);
    browser.show_child(0, private.clone());
    let events = recorded(&browser);
    source.answer(&private, StampAnswer::Inaccessible);
    clock.tick_at(15);
    assert_eq!(clock.armed(), None);
    clock.tick_at(30);
    assert_eq!(
        count_ev!(events, BrowserEvent::LoadFailed { depth: 1, .. }),
        1
    );
    assert_eq!(source.checks_of(&private), 1);

    // 2. Gone child triggers departure check via stamp check or relist (watched or unmonitored parent).
    for (parent, via_relist) in [(Some(Watching::Live), false), (None, true)] {
        let source = Rc::new(Folders::default());
        let share = source.add("/net/share", network(1), parent);
        let sub = source.add("/net/share/sub", network(2), Some(Watching::Live));
        let (browser, clock) = browser_on(&source);
        browser.navigate(share.clone());
        browser.show_child(0, sub.clone());
        source.hold_checks.set(true);
        clock.tick_at(15);
        let moved = match source.answer_of(&sub) {
            StampAnswer::Stamp(mut s) => {
                s.modified.0 += 1;
                StampAnswer::Stamp(s)
            }
            other => other,
        };
        source.remove(&sub);
        if via_relist {
            source.answer_held_checks_for(&sub, &moved);
        } else {
            source.answer_held_checks();
        }
        assert_eq!(
            (browser.location_at(0), browser.location_at(1)),
            (Some(share), None)
        );
    }

    // 3. Removed outer+inner leaves for ancestor above both; failed parent relist leaves in-flight departure check alone.
    let (source, share, browser, clock) = open_net("/net/share", network(1));
    let outer = source.add("/net/share/outer", network(2), Some(Watching::Live));
    let inner = source.add("/net/share/outer/inner", network(3), Some(Watching::Live));
    browser.show_child(0, outer.clone());
    browser.show_child(1, inner.clone());
    source.remove(&outer);
    source.remove(&inner);
    source.hold_validations.set(true);
    clock.tick_at(15);
    source.hold_validations.set(false);
    source.answer_held_validations();
    assert_eq!(
        (browser.location_at(0), browser.location_at(1)),
        (Some(share), None)
    );

    let (source, share, browser, clock) = open_net("/net/share", network(1));
    let sub = source.add(
        "/net/share/sub",
        stamp(NFS + 1, 2, true),
        Some(Watching::Live),
    );
    browser.show_child(0, sub.clone());
    source.change(&share, &["listed", "added"]);
    source.hold_checks.set(true);
    source.hold_validations.set(true);
    source.fail_loads.set(true);
    clock.tick_at(15);
    source.remove(&sub);
    source.answer_held_check(&sub);
    source.answer_held_check(&share);
    source.hold_validations.set(false);
    source.answer_held_validations();
    assert_eq!(
        (browser.location_at(0), browser.location_at(1)),
        (Some(share), None)
    );

    // 4. Replaced folder reloads & re-monitors; unreachable keeps listing and backs off retry.
    let (source, share, browser, clock) = open_net("/net/share", network(1));
    source.replace(&share, 9, &["made anew"]);
    clock.tick_at(15);
    assert_eq!(names_at(&browser, 0), ["made anew"]);
    assert_eq!(
        (source.loads_of(&share), source.monitors_requested(&share)),
        (2, 2)
    );

    let (source, share, browser, clock) = open_net("/net/share", network(1));
    source.hold_checks.set(true);
    clock.tick_at(15);
    source.answer_held_checks_for(&share, &StampAnswer::Unreachable);
    clock.tick_at(30);
    assert_eq!(source.checks_of(&share), 1);
    clock.tick_at(45);
    assert_eq!(source.checks_of(&share), 2);
    assert_eq!(names_at(&browser, 0), ["listed"]);
    assert_eq!(
        browser.state.borrow().columns[0].load_state,
        LoadState::Ready
    );
}
