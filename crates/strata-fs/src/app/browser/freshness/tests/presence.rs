// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn presence_power_saver_inline_edits_focus_return_and_duty_cycle() {
    // Hidden stops checks; focus resumes immediately then uses 3s cadence.
    let (source, share, browser, clock) = open_net("/net/share", network(1));
    set_presence(&browser, Presence::Hidden);
    assert_eq!(clock.armed(), None);
    clock.tick_at(15);
    assert_eq!(source.checks_of(&share), 0);
    set_presence(&browser, Presence::Focused);
    assert_eq!(source.checks_of(&share), 1);
    clock.tick_at(17);
    assert_eq!(source.checks_of(&share), 1);
    clock.tick_at(18);
    assert_eq!(source.checks_of(&share), 2);

    // Power saver slows focused checks to 12s and stops unfocused checks until cleared.
    let source = Rc::new(Folders::default());
    let share = source.add("/net/share", network(1), Some(Watching::Live));
    let (browser, clock) = browser_on(&source);
    browser.set_freshness(FreshnessInput {
        presence: Presence::Focused,
        power_saver: true,
        ..browser.freshness_input()
    });
    browser.navigate(share.clone());
    assert_eq!(clock.armed(), Some(Duration::from_secs(12)));
    clock.tick_at(11);
    assert_eq!(source.checks_of(&share), 0);
    clock.tick_at(12);
    assert_eq!(source.checks_of(&share), 1);
    set_presence(&browser, Presence::Visible);
    assert_eq!(clock.armed(), None);
    browser.set_freshness(FreshnessInput {
        power_saver: false,
        ..browser.freshness_input()
    });
    clock.tick_at(61);
    assert_eq!(source.checks_of(&share), 2);

    // Focus after >=30s away (or sleep) relists checked network folders, deferring for inline edit or active op.
    for (row, away, asleep, blocker, expected) in [
        ("away 29s", 29u64, 0u64, None, (1, 1, 1)),
        ("away 30s", 30, 0, None, (0, 2, 2)),
        ("sleep 8h", 20, 8 * 3_600, None, (0, 2, 2)),
        ("inline edit", 40, 0, Some(true), (1, 1, 2)),
        ("operation", 40, 0, Some(false), (0, 1, 2)),
    ] {
        let source = Rc::new(Folders::default());
        let home = source.add("/freshness/focus", local(1), Some(Watching::Live));
        let nas = source.add("/freshness/focus/nas", network(2), Some(Watching::Live));
        let (browser, clock) = browser_on(&source);
        let editing = hold_freshness(&browser, false);
        set_presence(&browser, Presence::Focused);
        browser.navigate(home.clone());
        browser.show_child(0, nas.clone());
        clock.at(1);
        set_presence(&browser, Presence::Visible);
        clock.sleep(asleep);
        clock.at(1 + away);
        editing.set(blocker == Some(true));
        let act = (blocker == Some(false)).then(|| writing_into(&nas));
        set_presence(&browser, Presence::Focused);
        let at_focus = (source.checks_of(&nas), source.loads_of(&nas));
        editing.set(false);
        drop(act);
        for s in 2 + away..=61 + away {
            clock.tick_at(s);
        }
        assert_eq!(
            (at_focus.0, at_focus.1, source.loads_of(&nas)),
            expected,
            "{row}"
        );
        assert_eq!(source.loads_of(&home), 1, "{row}");
    }

    // Focus relist waits for the 10x relist duty-cycle floor.
    for (row, finished, left, back, floor, checks) in [
        ("back 30s", 13u64, 14u64, 44u64, 113u64, 2usize),
        ("mid-relist", 36, 4, 34, 366, 1),
    ] {
        let (source, share, browser, clock) = open_net_as("/freshness/duty", network(1), true);
        source.change(&share, &["listed", "a"]);
        source.hold_loads.set(true);
        clock.tick_at(3);
        let finish = |sec| {
            clock.at(sec);
            source.finish_held_loads();
            source.hold_loads.set(false);
        };
        if finished < left {
            finish(finished);
        }
        clock.at(left);
        set_presence(&browser, Presence::Visible);
        clock.at(back);
        set_presence(&browser, Presence::Focused);
        let on_return = source.loads_of(&share);
        if finished > back {
            finish(finished);
        }
        for s in back.max(finished) + 1..floor {
            clock.tick_at(s);
        }
        let before = (source.loads_of(&share), source.checks_of(&share));
        clock.tick_at(floor);
        assert_eq!(
            (on_return, before.0, source.loads_of(&share), before.1),
            (2, 2, 3, checks),
            "{row}"
        );
    }
}
