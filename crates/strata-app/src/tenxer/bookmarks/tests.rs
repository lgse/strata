// SPDX-License-Identifier: MIT

use rune::Mods;
use strata_core::model::Location;
use strata_fs::adapters::{FsOp, FsQuirks, Quirks};

use crate::{
    shell,
    tenxer::tests::{
        focus_listing, k, open_and_focus, pill, save_bookmark, tap, wait_for_probe_completion,
        wait_loc,
    },
    test_support::{PATIENCE, folder_of, hosted},
};

const MODULE: &str = "tenxer::bookmarks::tests";

#[test]
fn pending_bookmark_jump_survives_same_dir_reloads_and_cancels_on_selection_or_navigation() {
    hosted(
        MODULE,
        "pending_bookmark_jump_survives_same_dir_reloads_and_cancels_on_selection_or_navigation",
        |mut h| {
            h.runtime()
                .update(|a, _| shell::saved(a).change(|s| s.tenxer_mode = true));
            let origin = open_and_focus(&mut h);
            let other = folder_of(&["other.txt"]);
            let tree = tempfile::tempdir().unwrap();
            let target = tree.path().join("target");
            std::fs::create_dir(&target).unwrap();
            save_bookmark('a', &target);

            let (origin_loc, other_loc, target_loc) = (
                Location::local(origin.path()),
                Location::local(other.path()),
                Location::local(&target),
            );
            let mut ctrl = Mods::default();
            (ctrl.ctrl, ctrl.cmd) = (true, true);
            let arm = |h: &mut crate::host::offscreen::Offscreen| {
                let gate = strata_test_support::Gate::default();
                let quirks = FsQuirks::install(
                    tree.path(),
                    Quirks {
                        before: vec![(FsOp::FolderStamp, "target", 0, gate.racer())],
                        ..Quirks::default()
                    },
                );
                k(h, "'");
                k(h, "a");
                assert!(h.run_until(PATIENCE, |_| gate.reached()));
                while h.turn() {}
                assert!(h.app().tenxer.bookmark_pending && pill(h).as_deref() == Some("'-"));
                (gate, quirks)
            };
            let wait_ready = |h: &mut crate::host::offscreen::Offscreen| {
                assert!(h.run_until(PATIENCE, |h| {
                    h.app()
                        .browser()
                        .column_snapshot(0)
                        .is_some_and(|s| !s.loading && s.count == 3)
                }));
                while h.turn() {}
            };

            // 1. Same-directory full & preserving reloads keep pending jump armed in Columns & List.
            for (mode, mk, preserving) in [
                ("columns", '1', false),
                ("columns", '1', true),
                ("list", '3', true),
            ] {
                h.app().open(origin_loc.clone());
                wait_loc(&mut h, &origin_loc);
                wait_ready(&mut h);
                focus_listing(&mut h);
                tap(&mut h, rune::Key::Command(mk), ctrl);
                assert_eq!(shell::preferences(h.app()).browser_mode, mode);
                h.app().browser().select(0, 1);
                while h.turn() {}
                focus_listing(&mut h);

                let (gate, _q) = arm(&mut h);
                if preserving {
                    h.app().browser().refresh_operation_columns(&[0]);
                } else {
                    h.app().browser().reload_active();
                }
                assert!(
                    h.app()
                        .browser()
                        .column_snapshot(0)
                        .is_some_and(|s| s.loading)
                );
                wait_ready(&mut h);
                assert!(h.app().tenxer.bookmark_pending && pill(&h).as_deref() == Some("'-"));
                assert_eq!(
                    h.app().browser().active_location(),
                    Some(origin_loc.clone())
                );
                gate.release();
                wait_loc(&mut h, &target_loc);
                assert!(!h.app().tenxer.bookmark_pending && pill(&h).is_none());
            }

            // 2. Selection change & navigating to another folder cancel immediately without stale navigation.
            h.app().open(origin_loc.clone());
            wait_loc(&mut h, &origin_loc);
            wait_ready(&mut h);
            focus_listing(&mut h);
            let (gate, _q) = arm(&mut h);
            let generation = h.app().browser().navigation_generation();
            h.app().browser().select(0, 2);
            while h.turn() {}
            assert!(!h.app().tenxer.bookmark_pending && pill(&h).is_none());
            wait_for_probe_completion(&mut h, &target, &gate);
            assert_eq!(
                (
                    h.app().browser().active_location(),
                    h.app().browser().navigation_generation()
                ),
                (Some(origin_loc), generation)
            );

            focus_listing(&mut h);
            let (gate, _q) = arm(&mut h);
            h.app().browser().navigate_location(other_loc.clone(), true);
            wait_loc(&mut h, &other_loc);
            assert!(!h.app().tenxer.bookmark_pending && pill(&h).is_none());
            wait_for_probe_completion(&mut h, &target, &gate);
            assert_eq!(h.app().browser().active_location(), Some(other_loc));
        },
    );
}
