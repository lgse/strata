// SPDX-License-Identifier: MIT

use std::path::Path;

use rune::{Key, Mods};
use strata_core::model::Location;
use strata_fs::services::VolumeRelation;

use super::{cross_volume_drop_description, is_open, prompt, shown_destination};
use crate::{
    host::offscreen::Offscreen,
    test_support::{
        PATIENCE, hosted,
        view::{idle, press, shift},
    },
};

fn wait_exists(host: &mut Offscreen, path: &Path, exists: bool) {
    assert!(host.run_until(PATIENCE, |_| path.exists() == exists));
    idle(host);
}

#[test]
fn drop_description_shift_tab_actions_and_fifo_queue() {
    let unknown = cross_volume_drop_description(VolumeRelation::Unknown);
    assert!(
        cross_volume_drop_description(VolumeRelation::Same) == unknown
            && cross_volume_drop_description(VolumeRelation::Different) != unknown
    );
    hosted(
        "drop_dialog::tests",
        "drop_description_shift_tab_actions_and_fifo_queue",
        test_drop_dialog,
    );
}

fn test_drop_dialog(mut host: Offscreen) {
    let plain = Mods::default();
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let (d1, d2) = (root.join("d1"), root.join("d2"));
    std::fs::create_dir(&d1).unwrap();
    std::fs::create_dir(&d2).unwrap();
    host.app().open(Location::local(root));
    assert!(host.run_until(PATIENCE, |h| {
        h.app().browser().column_entry_counts(0).is_some()
    }));
    idle(&mut host);

    // 0 Shift+Tabs = Copy, 1 = Move, 2 = Cancel.
    for (shift_tabs, name, copies, moves) in [
        (0, "copy.txt", true, false),
        (1, "move.txt", false, true),
        (2, "cancel.txt", false, false),
    ] {
        let src = root.join(name);
        std::fs::write(&src, "x").unwrap();
        let (dest_loc, src_loc) = (Location::local(&d1), Location::local(&src));
        host.runtime()
            .update(move |app, _| prompt(app, dest_loc, vec![src_loc], VolumeRelation::Different));
        host.turn();
        idle(&mut host);
        for _ in 0..shift_tabs {
            press(&mut host, Key::Tab, shift());
        }
        press(&mut host, Key::Enter, plain);
        assert!(!is_open(host.app()));
        if copies || moves {
            wait_exists(&mut host, &d1.join(name), true);
            assert_eq!(src.exists(), copies);
        } else {
            assert!(!d1.join(name).exists() && src.exists());
        }
    }

    // FIFO queue: Escape dismisses first prompt and reveals second; Enter copies second.
    let (s1, s2) = (root.join("one.txt"), root.join("two.txt"));
    std::fs::write(&s1, "1").unwrap();
    std::fs::write(&s2, "2").unwrap();
    let (l1, l2) = (Location::local(&d1), Location::local(&d2));
    let (l1a, l2a, s1l, s2l) = (
        l1.clone(),
        l2.clone(),
        Location::local(&s1),
        Location::local(&s2),
    );
    host.runtime().update(move |app, _| {
        prompt(app, l1a, vec![s1l], VolumeRelation::Different);
        prompt(app, l2a, vec![s2l], VolumeRelation::Different);
    });
    host.turn();
    idle(&mut host);
    assert_eq!(shown_destination(host.app()), Some(&l1));

    press(&mut host, Key::Escape, plain);
    assert!(host.run_until(PATIENCE, |h| shown_destination(h.app()) == Some(&l2)));
    idle(&mut host);
    press(&mut host, Key::Enter, plain);
    assert!(!is_open(host.app()));
    wait_exists(&mut host, &d2.join("two.txt"), true);
    assert!(s2.exists() && !d1.join("one.txt").exists());
}
