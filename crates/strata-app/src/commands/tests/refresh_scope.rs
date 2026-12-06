// SPDX-License-Identifier: MIT

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};

use rune::{Key, Mods};
use strata_core::model::{EntryKind, FileEntry, Location};
use strata_fs::services::{
    DirectoryEvent, DirectoryRequest, FileSource, LoadHandle, LocationValidationError,
};

use super::{MODULE, On, Outcome, act, focus_listing, press, run};
use crate::{
    host::offscreen::Offscreen,
    shell,
    test_support::{PATIENCE, hosted_with_source, remote::remote_file_entry},
};

struct CountingTreeSource {
    depths: [Location; 3],
    counts: Rc<RefCell<HashMap<Location, usize>>>,
    fail_depth2: Rc<Cell<bool>>,
}

impl CountingTreeSource {
    fn entry(parent: &Location, name: &str, kind: EntryKind) -> FileEntry {
        FileEntry {
            kind,
            ..remote_file_entry(parent.child(std::ffi::OsStr::new(name)).unwrap(), name)
        }
    }
}

impl FileSource for CountingTreeSource {
    fn validate_location(&self, _: &Location) -> Result<(), LocationValidationError> {
        Ok(())
    }
    fn enumerate(&self, req: DirectoryRequest, emit: Rc<dyn Fn(DirectoryEvent)>) -> LoadHandle {
        *self
            .counts
            .borrow_mut()
            .entry(req.location.clone())
            .or_insert(0) += 1;
        if req.location == self.depths[2] && self.fail_depth2.get() {
            emit(DirectoryEvent::Failed {
                request_id: req.id,
                message: "simulated transient error".into(),
                refused: false,
                denied: false,
                not_mounted: false,
            });
            return LoadHandle::new(|| {});
        }
        let entries = if req.location == self.depths[0] {
            vec![Self::entry(&self.depths[0], "level1", EntryKind::Directory)]
        } else if req.location == self.depths[1] {
            vec![Self::entry(&self.depths[1], "level2", EntryKind::Directory)]
        } else {
            vec![Self::entry(&self.depths[2], "leaf.txt", EntryKind::File)]
        };
        emit(DirectoryEvent::Batch {
            request_id: req.id,
            entries,
        });
        emit(DirectoryEvent::Finished {
            request_id: req.id,
            truncated: false,
            can_trash: Some(true),
            can_delete: Some(true),
        });
        LoadHandle::new(|| {})
    }
}

fn switch_view(h: &mut Offscreen, digit: char, mode: &str) {
    let ctrl = Mods {
        ctrl: true,
        ..Default::default()
    };
    press(h, Key::Command(digit), ctrl);
    assert!(shell::shown_view(h.app()).is_some_and(|v| (v.shows)(mode)));
    assert_eq!(h.app().browser().active_depth(), Some(2));
    while h.turn() {}
}

#[test]
fn f5_refreshes_and_recovers_only_visible_depths_per_view_mode() {
    let dir = tempfile::tempdir().unwrap();
    let (l1, l2) = (dir.path().join("level1"), dir.path().join("level1/level2"));
    std::fs::create_dir_all(&l2).unwrap();
    let depths = [
        Location::local(dir.path()),
        Location::local(&l1),
        Location::local(&l2),
    ];
    let counts: Rc<RefCell<HashMap<Location, usize>>> = Rc::default();
    let fail_depth2 = Rc::new(Cell::new(false));
    let source = Rc::new(CountingTreeSource {
        depths: depths.clone(),
        counts: Rc::clone(&counts),
        fail_depth2: Rc::clone(&fail_depth2),
    });
    let reload_counts = || -> [usize; 3] {
        let c = counts.borrow();
        std::array::from_fn(|i| c.get(&depths[i]).copied().unwrap_or(0))
    };

    hosted_with_source(
        MODULE,
        "refresh_scope::f5_refreshes_and_recovers_only_visible_depths_per_view_mode",
        move || source,
        |mut h| {
            h.app().open(depths[0].clone());
            for (d, depth) in depths.iter().enumerate() {
                if d > 0 {
                    h.app().browser().activate(d - 1, 0);
                }
                assert!(h.run_until(PATIENCE, |h| {
                    let b = h.app().browser();
                    b.location_at(d).as_ref() == Some(depth)
                        && b.column_snapshot(d).is_some_and(|c| !c.loading)
                }));
                while h.turn() {}
            }
            focus_listing(&mut h);

            // Columns refreshes all 3 depths; Icons & List refresh only depth 2; Columns restores all 3.
            for (switch, want) in [
                (None, [1, 1, 1]),
                (Some(('2', "icons")), [0, 0, 1]),
                (Some(('3', "list")), [0, 0, 1]),
                (Some(('1', "columns")), [1, 1, 1]),
            ] {
                if let Some((digit, mode)) = switch {
                    switch_view(&mut h, digit, mode);
                }
                counts.borrow_mut().clear();
                press(&mut h, Key::Function(5), Mods::default());
                assert!(h.run_until(PATIENCE, |_| reload_counts() == want));
                while h.turn() {}
                assert_eq!(reload_counts(), want);
            }

            // Failed depth 2 in Icons & List recovers via F5 without reloading ancestors.
            for (digit, mode) in [('2', "icons"), ('3', "list")] {
                fail_depth2.set(true);
                assert_eq!(
                    act(&mut h, |a, tx| run(a, "refresh", On::Column(2), tx)),
                    Outcome::Ran
                );
                assert!(h.run_until(PATIENCE, |h| {
                    h.app()
                        .browser()
                        .column_snapshot(2)
                        .is_some_and(|c| c.error.is_some())
                }));
                switch_view(&mut h, digit, mode);
                fail_depth2.set(false);
                counts.borrow_mut().clear();
                press(&mut h, Key::Function(5), Mods::default());
                assert!(h.run_until(PATIENCE, |h| {
                    h.app()
                        .browser()
                        .column_snapshot(2)
                        .is_some_and(|c| !c.loading && c.error.is_none() && c.count == 1)
                }));
                while h.turn() {}
                assert_eq!(reload_counts(), [0, 0, 1], "{mode}");
            }
        },
    );
}
