// SPDX-License-Identifier: MIT

use std::path::Path;

use rune::{Key, KeyEvent, Mods};
use strata_core::model::Location;
use strata_fs::services::VolumeRelation;

use super::{cross_volume_drop_description, is_open, prompt, shown_destination};
use crate::{
    host::offscreen::Offscreen,
    test_support::{PATIENCE, fixture, hosted, send_key, view::idle},
};

const MODULE: &str = "drop_dialog::tests";

fn press(host: &mut Offscreen, key: Key, shift: bool) {
    send_key(
        host,
        KeyEvent {
            key,
            mods: Mods {
                shift,
                ..Mods::default()
            },
        },
    );
    host.turn();
    while host.turn() {}
}

fn wait_exists(host: &mut Offscreen, path: &Path, exists: bool) {
    let settled = host.run_until(PATIENCE, |_| path.exists() == exists);
    assert!(settled, "expected {} exists={exists}", path.display());
    idle(host);
}

#[test]
fn only_a_confirmed_other_device_is_described_as_one() {
    let unknown = cross_volume_drop_description(VolumeRelation::Unknown);
    assert_eq!(cross_volume_drop_description(VolumeRelation::Same), unknown);
    assert_ne!(
        cross_volume_drop_description(VolumeRelation::Different),
        unknown
    );
}

#[test]
fn enter_activates_copy_move_or_cancel_in_shift_tab_order() {
    hosted(
        MODULE,
        "enter_activates_copy_move_or_cancel_in_shift_tab_order",
        |mut host| {
            for (shift_tabs, copies, moves) in
                [(0, true, false), (1, false, true), (2, false, false)]
            {
                let folder = fixture();
                let root = folder.path();
                let src = root.join("todo.txt");
                let dest = root.join("archive");
                host.app().open(Location::local(root));
                assert!(host.run_until(PATIENCE, |h| {
                    h.app().browser().column_entry_counts(0).is_some()
                }));
                idle(&mut host);

                host.runtime().update(|app, _| {
                    prompt(
                        app,
                        Location::local(&dest),
                        vec![Location::local(&src)],
                        VolumeRelation::Different,
                    );
                });
                host.turn();
                idle(&mut host);
                assert!(is_open(host.app()));

                for _ in 0..shift_tabs {
                    press(&mut host, Key::Tab, true);
                }
                press(&mut host, Key::Enter, false);
                assert!(!is_open(host.app()));

                if copies || moves {
                    wait_exists(&mut host, &dest.join("todo.txt"), true);
                    assert_eq!(src.exists(), copies);
                } else {
                    assert!(!dest.join("todo.txt").exists());
                    assert!(src.exists());
                }
            }
        },
    );
}

#[test]
fn queued_drop_prompts_do_not_overwrite_and_advance_on_dismiss_and_choose() {
    hosted(
        MODULE,
        "queued_drop_prompts_do_not_overwrite_and_advance_on_dismiss_and_choose",
        |mut host| {
            let temp = tempfile::tempdir().expect("tempdir");
            let root = temp.path();
            let src1 = root.join("one.txt");
            let src2 = root.join("two.txt");
            let dest1 = root.join("dest1");
            let dest2 = root.join("dest2");
            std::fs::write(&src1, "1\n").expect("src1");
            std::fs::write(&src2, "2\n").expect("src2");
            std::fs::create_dir(&dest1).expect("dest1");
            std::fs::create_dir(&dest2).expect("dest2");

            host.app().open(Location::local(root));
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().column_entry_counts(0).is_some()
            }));
            idle(&mut host);

            let src1_loc = Location::local(&src1);
            let src2_loc = Location::local(&src2);
            let dest1_loc = Location::local(&dest1);
            let dest2_loc = Location::local(&dest2);
            let dest1_arg = dest1_loc.clone();
            let dest2_arg = dest2_loc.clone();
            host.runtime().update(move |app, _| {
                prompt(app, dest1_arg, vec![src1_loc], VolumeRelation::Different);
                prompt(app, dest2_arg, vec![src2_loc], VolumeRelation::Different);
            });
            host.turn();
            idle(&mut host);
            assert_eq!(shown_destination(host.app()), Some(&dest1_loc));

            // Dismissing the first prompt leaves dest1 untouched and opens the queued dest2 prompt.
            press(&mut host, Key::Escape, false);
            assert!(host.run_until(PATIENCE, |h| {
                shown_destination(h.app()) == Some(&dest2_loc)
            }));
            idle(&mut host);
            assert!(!dest1.join("one.txt").exists());

            // Confirming Copy on the second prompt copies two.txt into dest2 and closes the dialog.
            press(&mut host, Key::Enter, false);
            assert!(!is_open(host.app()));
            wait_exists(&mut host, &dest2.join("two.txt"), true);
            assert!(src2.exists());
            assert!(!dest1.join("one.txt").exists());
        },
    );
}
