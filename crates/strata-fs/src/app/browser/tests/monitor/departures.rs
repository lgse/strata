// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn open_folder_departures_multi_column_and_navigation_boundaries() {
    #[derive(Debug, Clone, Copy)]
    enum Change {
        Renamed,
        ParentRenamed,
        ParentRescan,
        MovedOut,
        Deleted,
        DeletedWithParent,
        UnlistableParent,
        InodeReused,
        Recreated,
        Unreachable,
        DeletedRescan,
    }
    use Change::*;

    let (parent, open, renamed) = (
        loc("/fixture/a"),
        loc("/fixture/a/b"),
        loc("/fixture/a/renamed"),
    );
    for ch in [
        Renamed,
        ParentRenamed,
        ParentRescan,
        MovedOut,
        Deleted,
        DeletedWithParent,
        UnlistableParent,
        InodeReused,
        Recreated,
        Unreachable,
        DeletedRescan,
    ] {
        let source = Rc::new(DepartingSource::default());
        source.identities.identify(&open);
        let browser = Browser::new(source.clone());
        browser.navigate(open.clone());
        let (back, mon0, events) = (
            browser.can_go_back(),
            source.watches.borrow().len(),
            observe_events(&browser),
        );
        let exp = match ch {
            Renamed => {
                source.rename(&open, &renamed);
                renamed.clone()
            }
            ParentRenamed | ParentRescan => {
                source.rename_tree(&parent, &loc("/fixture/a2"));
                loc("/fixture/a2/b")
            }
            MovedOut => {
                source.rename(&open, &loc("/fixture/elsewhere/b"));
                parent.clone()
            }
            Deleted | DeletedRescan => {
                source.missing.borrow_mut().insert(open.clone());
                parent.clone()
            }
            DeletedWithParent => {
                source
                    .missing
                    .borrow_mut()
                    .extend([open.clone(), parent.clone()]);
                loc("/fixture")
            }
            UnlistableParent => {
                source.rename(&open, &renamed);
                source.unlistable.borrow_mut().insert(parent.clone());
                parent.clone()
            }
            InodeReused => {
                source.identities.reuse_inode(&open, &loc("/fixture/a/out"));
                source.missing.borrow_mut().insert(open.clone());
                parent.clone()
            }
            Recreated => {
                source.identities.identify(&open);
                open.clone()
            }
            Unreachable => {
                source.unreachable.borrow_mut().insert(open.clone());
                open.clone()
            }
        };
        let report = if matches!(ch, DeletedRescan | ParentRescan) {
            DirectoryChange::Rescan
        } else {
            DirectoryChange::Remove(open.clone())
        };
        source.directory_monitor(&open)(report);
        let nav = (
            count_ev!(events, BrowserEvent::ColumnsRelocated { from_depth: 0 }),
            count_ev!(events, BrowserEvent::Reset),
            count_ev!(events, BrowserEvent::ColumnReloaded { .. }),
        );
        let exp_nav = match ch {
            Renamed | ParentRenamed => (1, 0, 0),
            ParentRescan => (1, 0, 1),
            Unreachable => (0, 0, 0),
            DeletedRescan => (0, 1, 1),
            _ => (0, 1, 0),
        };
        assert_eq!(open_path(&browser), [exp], "{ch:?}");
        assert_eq!(nav, exp_nav, "{ch:?}");
        assert_eq!(
            source.watches.borrow().len() > mon0,
            !matches!(ch, Unreachable),
            "{ch:?}"
        );
        assert_eq!(browser.can_go_back(), back, "{ch:?}");
    }

    // Multi-column departures: deferred finds in either order, child removal ignored by child, child follows renamed ancestor, boundary blocks departure.
    for root_first in [true, false] {
        let source = Rc::new(DepartingSource {
            defer_finds: true,
            ..Default::default()
        });
        source.identities.identify(&parent);
        let browser = Browser::new(source.clone());
        browser.navigate(parent.clone());
        browser.show_child(0, open.clone());
        source
            .missing
            .borrow_mut()
            .extend([parent.clone(), open.clone()]);
        let mon = source.directory_monitor(&parent);
        let order = if root_first {
            [&parent, &open]
        } else {
            [&open, &parent]
        };
        for l in order {
            mon(DirectoryChange::Remove(l.clone()));
        }
        source.answer_finds();
        assert_eq!(open_path(&browser), [loc("/fixture")]);
    }

    let source = Rc::new(DepartingSource::default());
    let browser = Browser::new(source.clone());
    browser.navigate(parent.clone());
    browser.show_child(0, open.clone());
    let events = observe_events(&browser);
    source.missing.borrow_mut().insert(open.clone());
    source.directory_monitor(&open)(DirectoryChange::Remove(open.clone()));
    assert!(open_path(&browser) == [parent.clone(), open.clone()] && events.borrow().is_empty());

    // Parent rescan truncates a removed open child column while keeping a surviving one.
    for missing in [false, true] {
        let source = Rc::new(DepartingSource::default());
        let browser = Browser::new(source.clone());
        browser.navigate(parent.clone());
        browser.show_child(0, open.clone());
        if missing {
            source.missing.borrow_mut().insert(open.clone());
        }
        source.directory_monitor(&parent)(DirectoryChange::Rescan);
        let expected = if missing {
            vec![parent.clone()]
        } else {
            vec![parent.clone(), open.clone()]
        };
        assert_eq!(open_path(&browser), expected, "missing={missing}");
    }

    let (r, c) = (open, loc("/fixture/a/b/c"));
    let source = Rc::new(DepartingSource::default());
    source.identities.identify(&r);
    let browser = Browser::new(source.clone());
    browser.navigate(r);
    browser.show_child(0, c.clone());
    source.rename_tree(&loc("/fixture/a"), &loc("/fixture/a2"));
    source.directory_monitor(&c)(DirectoryChange::Remove(c));
    assert_eq!(
        open_path(&browser),
        [loc("/fixture/a2/b"), loc("/fixture/a2/b/c")]
    );

    let boundary = loc("/fixture/device");
    for renamed_out in [true, false] {
        let target = if renamed_out {
            boundary.clone()
        } else {
            loc("/fixture/device/open")
        };
        let source = Rc::new(DepartingSource {
            boundary: Some(boundary.clone()),
            ..Default::default()
        });
        source.identities.identify(&target);
        let browser = Browser::new(source.clone());
        browser.navigate(target.clone());
        let events = observe_events(&browser);
        if renamed_out {
            source.rename(&target, &loc("/fixture/device-renamed"));
        } else {
            source
                .missing
                .borrow_mut()
                .extend([target.clone(), boundary.clone()]);
        }
        source.directory_monitor(&target)(DirectoryChange::Remove(target.clone()));
        assert_eq!(open_path(&browser), [target]);
        assert!(has_ev!(events, BrowserEvent::ColumnReloaded { depth: 0 }));
        assert!(!has_ev!(
            events,
            BrowserEvent::Reset | BrowserEvent::ColumnsRelocated { .. }
        ));
    }
}
