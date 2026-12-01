// SPDX-License-Identifier: MIT

use super::*;

fn coarse(
    modified: (i64, u32),
    read_ms: u64,
    window: Option<u64>,
    cache: Option<u64>,
) -> DirectoryStamp {
    DirectoryStamp {
        modified,
        changed: Some(modified),
        coarse_window: window.map(Duration::from_secs),
        daemon_cache: cache.map(Duration::from_secs),
        read_at: UNIX_EPOCH + Duration::from_millis(read_ms),
        ..network(1)
    }
}

#[test]
fn coarse_baselines_and_equal_stamp_relisting_with_backoff() {
    for (row, stamp, fails_once, confirmed_at) in [
        (
            "whole seconds",
            coarse((1_000, 0), 1_000_500, Some(2), None),
            false,
            Some(2),
        ),
        (
            "fails once",
            coarse((1_000, 0), 1_000_500, Some(2), None),
            true,
            Some(2),
        ),
        (
            "daemon cache",
            coarse((1_000, 0), 1_000_500, Some(3), Some(21)),
            false,
            Some(21),
        ),
        (
            "after window",
            coarse((1_000, 0), 1_005_000, Some(2), None),
            false,
            None,
        ),
        (
            "fractions",
            coarse((1_000, 10_000_000), 1_000_500, Some(2), None),
            false,
            None,
        ),
    ] {
        let (source, share, _browser, clock) = open_net("/net/share", stamp);
        source.fail_loads.set(fails_once);
        let loads: Vec<usize> = (1..=40)
            .map(|s| {
                clock.tick_at(s);
                if source.loads_of(&share) > 1 {
                    source.fail_loads.set(false);
                }
                source.loads_of(&share)
            })
            .collect();
        let first = loads.iter().position(|l| *l > 1).map(|i| i as u64 + 1);
        let total = 1 + usize::from(confirmed_at.is_some()) + usize::from(fails_once);
        assert_eq!(
            (first, loads.last().copied()),
            (confirmed_at, Some(total)),
            "{row}"
        );
    }

    // Confirmation and regular check due together on one mount both run.
    let (source, share, browser, clock) = open_net(
        "/net/share",
        coarse((1_000, 0), 1_000_500, Some(3), Some(15)),
    );
    let sub = source.add("/net/share/sub", network(2), Some(Watching::Live));
    browser.show_child(0, sub.clone());
    source.change(&sub, &["listed", "added"]);
    source.hold_checks.set(true);
    source.hold_loads.set(true);
    clock.tick_at(15);
    source.answer_held_checks();
    source.finish_held_loads();
    source.finish_held_loads();
    assert_eq!(source.loads_of(&share), 2);
    assert_eq!(names_at(&browser, 1), ["added", "listed"]);

    // Equal-stamp name changes switch mount to relisting; stamp movement or coarse window keeps stamp checks.
    for (mount, row, baseline, move_stamp, expected) in [
        (
            50u64,
            "equal stamp",
            network(1),
            false,
            (0usize, 0usize, 0usize, 1usize, true),
        ),
        (51, "stamp moved", network(1), true, (1, 0, 2, 0, false)),
        (
            52,
            "coarse window",
            coarse((1_000, 0), 1_000_500, Some(2), None),
            false,
            (1, 1, 2, 1, true),
        ),
        (
            54,
            "daemon cache",
            coarse((1_000, 0), 1_030_000, Some(1), Some(21)),
            false,
            (1, 0, 2, 0, false),
        ),
    ] {
        let s = DirectoryStamp {
            mount: Some(MountToken::Native(mount)),
            ..baseline
        };
        let (source, share, browser, clock) = open_net_as("/net/blind", s, true);
        let other = source.add("/net/blind/other", stamp(NFS + 1, 2, true), None);
        browser.show_child(0, other.clone());
        if move_stamp {
            source.change(&share, &["listed"]);
        } else {
            source.change_names_only(&share, &["listed", "added"]);
        }
        browser.refresh_all();
        let loads = source.loads_of(&share);
        source.change_names_only(&share, &["listed", "added", "later"]);
        clock.tick_at(3);
        let at_3 = (source.checks_of(&share), source.loads_of(&share) - loads);
        clock.tick_at(15);
        let has_later = names_at(&browser, 0).contains(&"later".into());
        assert_eq!(
            (
                at_3.0,
                at_3.1,
                source.checks_of(&share),
                source.loads_of(&share) - loads,
                has_later
            ),
            expected,
            "{row}"
        );
        assert_eq!(source.checks_of(&other), 2, "{row}");
    }

    // Relisted mount backs off after 20 unchanged relists and resets on change.
    let s = DirectoryStamp {
        mount: Some(MountToken::Native(60)),
        ..network(1)
    };
    let (source, share, browser, clock) = open_net("/net/blind", s);
    source.change_names_only(&share, &["listed", "added"]);
    browser.refresh_all();
    let learned = source.loads_of(&share);
    let relists = || source.loads_of(&share) - learned;
    for s in (15..=300).step_by(15) {
        clock.tick_at(s);
    }
    let at_20 = relists();
    clock.tick_at(315);
    let at_usual = relists();
    clock.tick_at(330);
    let at_double = relists();
    source.change_names_only(&share, &["listed", "added", "more"]);
    clock.tick_at(360);
    clock.tick_at(375);
    assert_eq!(
        (
            at_20,
            at_usual,
            at_double,
            relists(),
            source.checks_of(&share)
        ),
        (20, 20, 21, 23, 0)
    );
}
