// SPDX-License-Identifier: MIT

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    ffi::OsString,
    rc::Rc,
};

use rune::{Key, Mods};
use strata_core::model::{EntryKind, FileEntry, Location, MetadataValue};
use strata_fs::services::{
    DirectoryEvent, DirectoryRequest, FileSource, LoadHandle, LocationValidationError,
};

use super::{MODULE, On, Outcome, act, press, run};
use crate::{
    host::offscreen::Offscreen,
    shell,
    test_support::{PATIENCE, hosted_with_source},
};

struct CountingTreeSource {
    depth0: Location,
    depth1: Location,
    depth2: Location,
    counts: Rc<RefCell<HashMap<Location, usize>>>,
    fail_depth2: Rc<Cell<bool>>,
}

impl CountingTreeSource {
    fn entry(parent: &Location, name: &str, kind: EntryKind) -> FileEntry {
        FileEntry {
            location: parent.child(std::ffi::OsStr::new(name)).expect("child"),
            thumbnail_path: None,
            native_name: OsString::from(name),
            display_name: name.to_owned(),
            kind,
            size: MetadataValue::Known(16),
            modified_unix_seconds: MetadataValue::Unavailable,
            created_unix_seconds: MetadataValue::Unavailable,
            recent_unix_seconds: MetadataValue::Unavailable,
            recent_uri: None,
            mode: MetadataValue::Unavailable,
            image_dimensions: MetadataValue::Unavailable,
            child_count: MetadataValue::Unavailable,
            duration_seconds: MetadataValue::Unavailable,
            listable: MetadataValue::Unavailable,
            is_hidden: false,
        }
    }
}

impl FileSource for CountingTreeSource {
    fn validate_location(&self, _: &Location) -> Result<(), LocationValidationError> {
        Ok(())
    }

    fn enumerate(&self, request: DirectoryRequest, emit: Rc<dyn Fn(DirectoryEvent)>) -> LoadHandle {
        *self
            .counts
            .borrow_mut()
            .entry(request.location.clone())
            .or_insert(0) += 1;

        if request.location == self.depth2 && self.fail_depth2.get() {
            emit(DirectoryEvent::Failed {
                request_id: request.id,
                message: "simulated transient error".to_owned(),
                refused: false,
                denied: false,
            });
            return LoadHandle::new(|| {});
        }

        let entries = if request.location == self.depth0 {
            vec![Self::entry(&self.depth0, "level1", EntryKind::Directory)]
        } else if request.location == self.depth1 {
            vec![Self::entry(&self.depth1, "level2", EntryKind::Directory)]
        } else {
            vec![Self::entry(&self.depth2, "leaf.txt", EntryKind::File)]
        };

        emit(DirectoryEvent::Batch {
            request_id: request.id,
            entries,
        });
        emit(DirectoryEvent::Finished {
            request_id: request.id,
            truncated: false,
            can_trash: Some(true),
            can_delete: Some(true),
        });
        LoadHandle::new(|| {})
    }
}

struct ThreeLevelTree {
    _dir: tempfile::TempDir,
    depths: [Location; 3],
    counts: Rc<RefCell<HashMap<Location, usize>>>,
    fail_depth2: Rc<Cell<bool>>,
}

impl ThreeLevelTree {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let level1 = dir.path().join("level1");
        let level2 = level1.join("level2");
        std::fs::create_dir_all(&level2).expect("nested directories");
        Self {
            depths: [
                Location::local(dir.path()),
                Location::local(&level1),
                Location::local(&level2),
            ],
            _dir: dir,
            counts: Rc::new(RefCell::new(HashMap::new())),
            fail_depth2: Rc::new(Cell::new(false)),
        }
    }

    fn source(&self) -> Rc<dyn FileSource> {
        Rc::new(CountingTreeSource {
            depth0: self.depths[0].clone(),
            depth1: self.depths[1].clone(),
            depth2: self.depths[2].clone(),
            counts: Rc::clone(&self.counts),
            fail_depth2: Rc::clone(&self.fail_depth2),
        })
    }

    fn reset_counts(&self) {
        self.counts.borrow_mut().clear();
    }

    fn reload_counts(&self) -> [usize; 3] {
        let counts = self.counts.borrow();
        std::array::from_fn(|i| counts.get(&self.depths[i]).copied().unwrap_or(0))
    }
}

fn ctrl() -> Mods {
    Mods {
        ctrl: true,
        ..Mods::default()
    }
}

fn wait_for_depth(host: &mut Offscreen, depth: usize, expected: &Location) {
    let ready = host.run_until(PATIENCE, |h| {
        let browser = h.app().browser();
        browser.location_at(depth).as_ref() == Some(expected)
            && browser
                .column_snapshot(depth)
                .is_some_and(|column| !column.loading)
    });
    assert!(ready, "depth {depth} failed to settle at {expected:?}");
    while host.turn() {}
}

fn descend_three_levels(host: &mut Offscreen, tree: &ThreeLevelTree) {
    host.app().open(tree.depths[0].clone());
    wait_for_depth(host, 0, &tree.depths[0]);

    host.app().browser().activate(0, 0);
    wait_for_depth(host, 1, &tree.depths[1]);

    host.app().browser().activate(1, 0);
    wait_for_depth(host, 2, &tree.depths[2]);

    assert_eq!(host.app().browser().active_depth(), Some(2));
    act(host, |app, tx| {
        let view = shell::view_focus(app).expect("shown view");
        tx.focus(view, true);
    });
}

fn switch_view(host: &mut Offscreen, digit: char, expected_mode: &str) {
    press(host, Key::Command(digit), ctrl());
    assert!(
        shell::shown_view(host.app()).is_some_and(|view| (view.shows)(expected_mode)),
        "expected {expected_mode} view after Ctrl+{digit}"
    );
    assert_eq!(
        host.app().browser().active_depth(),
        Some(2),
        "switching to {expected_mode} preserves active depth"
    );
    while host.turn() {}
}

#[test]
fn f5_refreshes_all_columns_in_columns_and_only_active_pane_in_icons_and_list() {
    let tree = ThreeLevelTree::new();
    let source = tree.source();

    hosted_with_source(
        MODULE,
        "refresh_scope::f5_refreshes_all_columns_in_columns_and_only_active_pane_in_icons_and_list",
        move || source,
        |mut host| {
            descend_three_levels(&mut host, &tree);

            // In Columns view, F5 reloads all three open columns.
            tree.reset_counts();
            press(&mut host, Key::Function(5), Mods::default());
            assert!(
                host.run_until(PATIENCE, |_| tree.reload_counts() == [1, 1, 1]),
                "Columns F5 should reload all 3 open depths, got {:?}",
                tree.reload_counts()
            );
            while host.turn() {}
            assert_eq!(tree.reload_counts(), [1, 1, 1]);

            // In Icons view (Ctrl+2), F5 reloads only the active pane (depth 2).
            switch_view(&mut host, '2', "icons");
            tree.reset_counts();
            press(&mut host, Key::Function(5), Mods::default());
            assert!(
                host.run_until(PATIENCE, |_| tree.reload_counts()[2] == 1),
                "Icons F5 should reload active depth 2, got {:?}",
                tree.reload_counts()
            );
            while host.turn() {}
            assert_eq!(
                tree.reload_counts(),
                [0, 0, 1],
                "Icons F5 must not reload hidden ancestor columns"
            );

            // In List view (Ctrl+3), F5 reloads only the active pane (depth 2).
            switch_view(&mut host, '3', "list");
            tree.reset_counts();
            press(&mut host, Key::Function(5), Mods::default());
            assert!(
                host.run_until(PATIENCE, |_| tree.reload_counts()[2] == 1),
                "List F5 should reload active depth 2, got {:?}",
                tree.reload_counts()
            );
            while host.turn() {}
            assert_eq!(
                tree.reload_counts(),
                [0, 0, 1],
                "List F5 must not reload hidden ancestor columns"
            );

            // Returning to Columns (Ctrl+1) restores multi-column refresh on F5.
            switch_view(&mut host, '1', "columns");
            tree.reset_counts();
            press(&mut host, Key::Function(5), Mods::default());
            assert!(
                host.run_until(PATIENCE, |_| tree.reload_counts() == [1, 1, 1]),
                "Columns F5 after returning should reload all 3 depths, got {:?}",
                tree.reload_counts()
            );
            while host.turn() {}
            assert_eq!(tree.reload_counts(), [1, 1, 1]);
        },
    );
}

#[test]
fn f5_retries_failed_active_pane_without_reloading_ancestors_in_icons_and_list() {
    let tree = ThreeLevelTree::new();
    tree.fail_depth2.set(true);
    let source = tree.source();

    hosted_with_source(
        MODULE,
        "refresh_scope::f5_retries_failed_active_pane_without_reloading_ancestors_in_icons_and_list",
        move || source,
        |mut host| {
            descend_three_levels(&mut host, &tree);

            for (digit, mode) in [('2', "icons"), ('3', "list")] {
                // Ensure depth 2 is currently in a failed state before testing F5 recovery.
                tree.fail_depth2.set(true);
                let ran = act(&mut host, |app, tx| run(app, "refresh", On::Column(2), tx));
                assert_eq!(ran, Outcome::Ran);
                let failed = host.run_until(PATIENCE, |h| {
                    h.app()
                        .browser()
                        .column_snapshot(2)
                        .is_some_and(|col| col.error.is_some())
                });
                assert!(failed, "{mode}: depth 2 should enter failed state");

                switch_view(&mut host, digit, mode);
                tree.fail_depth2.set(false);
                tree.reset_counts();

                press(&mut host, Key::Function(5), Mods::default());
                let recovered = host.run_until(PATIENCE, |h| {
                    h.app()
                        .browser()
                        .column_snapshot(2)
                        .is_some_and(|col| !col.loading && col.error.is_none() && col.count == 1)
                });
                assert!(recovered, "{mode}: F5 must recover the failed active pane");
                while host.turn() {}
                assert_eq!(
                    tree.reload_counts(),
                    [0, 0, 1],
                    "{mode}: F5 recovery must only reload the active depth"
                );
            }
        },
    );
}
