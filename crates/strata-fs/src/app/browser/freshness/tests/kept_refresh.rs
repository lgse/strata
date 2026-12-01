// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn a_refresh_kept_while_its_mount_was_not_answering_runs_again_once_it_answers() {
    #[derive(Clone, Copy)]
    enum Kind {
        Rescan,
        Reload,
        RefusedAsAnswering,
        BgRelist,
        HeldEdit,
        HeldOp,
    }
    use Kind::*;

    for (row, kind) in [
        ("rescan", Rescan),
        ("F5", Reload),
        ("refused answering", RefusedAsAnswering),
        ("bg relist", BgRelist),
        ("held edit", HeldEdit),
        ("held op", HeldOp),
    ] {
        let on_net = matches!(kind, BgRelist);
        let held = matches!(kind, HeldEdit | HeldOp);
        let source = Rc::new(Folders::default());
        let folder = if on_net {
            source.add("/net/share", network(1), Some(Watching::Live))
        } else {
            source.add("/run/media/me/stick", local(1), Some(Watching::Live))
        };
        let (browser, clock) = browser_on(&source);
        let editing = hold_freshness(&browser, false);
        browser.navigate(folder.clone());
        let events = recorded(&browser);
        source.change(&folder, &["listed", "added"]);

        match kind {
            Rescan => {
                source.responsiveness.set(Responsiveness::Stalled);
                source.notify(&folder, DirectoryChange::Rescan);
            }
            Reload | HeldEdit | HeldOp => {
                source.responsiveness.set(Responsiveness::Stalled);
                browser.reload_active();
            }
            RefusedAsAnswering => {
                source.queue_loads.set(true);
                source.responsiveness.set(Responsiveness::Stalled);
                browser.reload_active();
                source.queue_loads.set(false);
            }
            BgRelist => {
                source.hold_checks.set(true);
                clock.tick_at(15);
                source.responsiveness.set(Responsiveness::Stalled);
                source.hold_checks.set(false);
                source.answer_held_checks();
            }
        }
        assert_eq!(
            (names_at(&browser, 0), source.loads_of(&folder)),
            (owned(&["listed"]), 2),
            "{row}"
        );

        let activity = matches!(kind, HeldOp).then(|| writing_into(&folder));
        editing.set(matches!(kind, HeldEdit));
        source.responsiveness.set(Responsiveness::Answering);
        if matches!(kind, RefusedAsAnswering) {
            source.refuse_queued_loads();
        } else {
            browser.follow_responsiveness();
        }
        assert_eq!(
            source.loads_of(&folder),
            if held || on_net { 2 } else { 3 },
            "{row}"
        );
        assert_eq!(browser.freshness.following.get(), held, "{row}");

        editing.set(false);
        drop(activity);
        browser.follow_responsiveness();
        clock.tick_at(30);
        assert_eq!(names_at(&browser, 0), ["added", "listed"], "{row}");
        assert_eq!(
            count_ev!(
                events,
                BrowserEvent::LoadFailed { .. } | BrowserEvent::ColumnReloaded { .. }
            ),
            0,
            "{row}"
        );
    }
}
