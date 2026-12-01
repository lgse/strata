// SPDX-License-Identifier: MIT

use rune::Mods;
use strata_core::model::Location;
use strata_fs::adapters::{FsOp, FsQuirks, Quirks};

use crate::{
    shell,
    tenxer::tests::{
        char_key, focus_listing, has_key, node_name, open_and_focus, save_bookmark, tap,
        wait_for_probe_completion,
    },
    test_support::{PATIENCE, folder_of, hosted},
};

const MODULE: &str = "tenxer::bookmarks::tests";

#[derive(Clone, Copy, Debug)]
enum ReloadKind {
    Full,
    Preserving,
}

#[test]
fn same_directory_reload_and_preserving_refresh_keep_pending_bookmark_jump() {
    hosted(
        MODULE,
        "same_directory_reload_and_preserving_refresh_keep_pending_bookmark_jump",
        |mut host| {
            host.runtime().update(|app, _| {
                shell::saved(app).change(|s| s.tenxer_mode = true);
            });
            let origin = open_and_focus(&mut host);

            let tree = tempfile::tempdir().expect("target tree");
            let target = tree.path().join("target");
            std::fs::create_dir(&target).expect("target folder");
            save_bookmark('a', &target);

            let ctrl = Mods {
                ctrl: true,
                cmd: true,
                ..Mods::default()
            };

            for (mode, mode_key) in [("columns", '1'), ("list", '3')] {
                for kind in [ReloadKind::Full, ReloadKind::Preserving] {
                    host.app().open(Location::local(origin.path()));
                    assert!(host.run_until(PATIENCE, |h| {
                        h.app().browser().active_location() == Some(Location::local(origin.path()))
                            && h.app()
                                .browser()
                                .column_snapshot(0)
                                .is_some_and(|snapshot| !snapshot.loading && snapshot.count == 3)
                    }));
                    while host.turn() {}

                    focus_listing(&mut host);
                    tap(&mut host, rune::Key::Command(mode_key), ctrl);
                    assert_eq!(shell::preferences(host.app()).browser_mode, mode);
                    // Pick a non-default row so view restore hands back a selection on reload.
                    host.app().browser().select(0, 1);
                    while host.turn() {}
                    focus_listing(&mut host);

                    let gate = strata_test_support::Gate::default();
                    let _quirks = FsQuirks::install(
                        tree.path(),
                        Quirks {
                            before: vec![(FsOp::FolderStamp, "target", 0, gate.racer())],
                            ..Quirks::default()
                        },
                    );

                    tap(&mut host, char_key("'"), Mods::default());
                    tap(&mut host, char_key("a"), Mods::default());
                    assert!(
                        host.run_until(PATIENCE, |_| gate.reached()),
                        "{mode}/{kind:?}: probe should reach folder check"
                    );
                    while host.turn() {}
                    assert!(host.app().tenxer.bookmark_pending);
                    assert_eq!(node_name(&host, "footer-chord-pill").as_deref(), Some("'-"));

                    match kind {
                        ReloadKind::Full => host.app().browser().reload_active(),
                        ReloadKind::Preserving => {
                            host.app().browser().refresh_operation_columns(&[0]);
                        }
                    }
                    assert!(
                        host.app()
                            .browser()
                            .column_snapshot(0)
                            .is_some_and(|snapshot| snapshot.loading),
                        "{mode}/{kind:?}: reload should enter Loading state"
                    );
                    assert!(
                        host.run_until(PATIENCE, |h| {
                            h.app()
                                .browser()
                                .column_snapshot(0)
                                .is_some_and(|snapshot| !snapshot.loading && snapshot.count == 3)
                        }),
                        "{mode}/{kind:?}: reload should finish while bookmark probe is pending"
                    );
                    while host.turn() {}

                    assert!(
                        host.app().tenxer.bookmark_pending,
                        "{mode}/{kind:?}: same-directory reload must not cancel pending jump"
                    );
                    assert_eq!(
                        node_name(&host, "footer-chord-pill").as_deref(),
                        Some("'-"),
                        "{mode}/{kind:?}: chord pill must remain armed during reload"
                    );
                    assert_eq!(
                        host.app().browser().active_location(),
                        Some(Location::local(origin.path()))
                    );

                    gate.release();
                    assert!(
                        host.run_until(PATIENCE, |h| {
                            h.app().browser().active_location() == Some(Location::local(&target))
                        }),
                        "{mode}/{kind:?}: pending jump must still navigate after reload"
                    );
                    while host.turn() {}
                    assert!(!host.app().tenxer.bookmark_pending);
                    assert!(!has_key(&host, "footer-chord-pill"));
                }
            }
        },
    );
}

#[test]
fn navigating_to_different_folder_or_changing_selection_cancels_pending_bookmark_jump() {
    hosted(
        MODULE,
        "navigating_to_different_folder_or_changing_selection_cancels_pending_bookmark_jump",
        |mut host| {
            host.runtime().update(|app, _| {
                shell::saved(app).change(|s| s.tenxer_mode = true);
            });
            let origin = open_and_focus(&mut host);
            let other = folder_of(&["other.txt"]);

            let tree = tempfile::tempdir().expect("target tree");
            let target = tree.path().join("target");
            std::fs::create_dir(&target).expect("target folder");
            save_bookmark('a', &target);

            // 1. User selection change cancels immediately and prevents stale navigation.
            {
                let gate = strata_test_support::Gate::default();
                let _quirks = FsQuirks::install(
                    tree.path(),
                    Quirks {
                        before: vec![(FsOp::FolderStamp, "target", 0, gate.racer())],
                        ..Quirks::default()
                    },
                );
                let generation = host.app().browser().navigation_generation();
                tap(&mut host, char_key("'"), Mods::default());
                tap(&mut host, char_key("a"), Mods::default());
                assert!(host.run_until(PATIENCE, |_| gate.reached()));
                assert!(host.app().tenxer.bookmark_pending);

                host.app().browser().select(0, 2);
                while host.turn() {}
                assert!(!host.app().tenxer.bookmark_pending);
                assert!(!has_key(&host, "footer-chord-pill"));

                wait_for_probe_completion(&mut host, &target, &gate);
                assert_eq!(
                    host.app().browser().active_location(),
                    Some(Location::local(origin.path()))
                );
                assert_eq!(host.app().browser().navigation_generation(), generation);
            }

            // 2. Navigating to a different folder cancels immediately and stays at the new folder.
            {
                focus_listing(&mut host);
                let gate = strata_test_support::Gate::default();
                let _quirks = FsQuirks::install(
                    tree.path(),
                    Quirks {
                        before: vec![(FsOp::FolderStamp, "target", 0, gate.racer())],
                        ..Quirks::default()
                    },
                );
                tap(&mut host, char_key("'"), Mods::default());
                tap(&mut host, char_key("a"), Mods::default());
                assert!(host.run_until(PATIENCE, |_| gate.reached()));
                assert!(host.app().tenxer.bookmark_pending);

                host.app()
                    .browser()
                    .navigate_location(Location::local(other.path()), true);
                assert!(host.run_until(PATIENCE, |h| {
                    h.app().browser().active_location() == Some(Location::local(other.path()))
                }));
                while host.turn() {}
                assert!(!host.app().tenxer.bookmark_pending);
                assert!(!has_key(&host, "footer-chord-pill"));

                wait_for_probe_completion(&mut host, &target, &gate);
                assert_eq!(
                    host.app().browser().active_location(),
                    Some(Location::local(other.path()))
                );
            }
        },
    );
}
