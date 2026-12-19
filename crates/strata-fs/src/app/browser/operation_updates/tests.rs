// SPDX-License-Identifier: MIT

use super::*;

fn queue_until_terminal(browser: &Rc<Browser>, restoring: bool) -> impl FnOnce() {
    let id = browser.begin_operation();
    browser.deletion_operation.set(!restoring);
    browser.restoration_operation.set(restoring);
    let cb = browser.operation_callback(id, false, HashSet::new());
    move || {
        cb(if restoring {
            op_restored(id, Vec::new(), Vec::new())
        } else {
            op_deleted(id, Vec::new())
        })
    }
}

#[test]
fn reconciliation_bulk_transfer_trash_restore_and_deferred_rescan() {
    let _serial = lock_async();
    // Operation reconciliation replaces stale rows without empty publication (local & trash).
    for uri_base in [None, Some("trash://")] {
        let (browser, events, source) = scripted_browser(ScriptedSource {
            uri_base,
            ..ScriptedSource::manual(vec![], vec![])
        });
        browser.navigate(uri_base.map_or_else(|| loc("/fixture"), |_| uri("trash:///")));
        let (id, emit) = source.enumerate_calls.borrow()[0].clone();
        emit(batch_event(id, vec![source.listed_entry("stale", false)]));
        emit(finish_event(id));
        browser.select_all(0);
        events.borrow_mut().clear();

        browser.refresh_operation_columns(&[0]);
        assert_eq!(column_names(&browser, 0), ["stale"]);
        let (id, emit) = source.enumerate_calls.borrow()[1].clone();
        emit(batch_event(id, vec![source.listed_entry("current", false)]));
        assert_eq!(column_names(&browser, 0), ["stale"]);
        emit(finish_event(id));
        assert_eq!(column_names(&browser, 0), ["current"]);
        assert_eq!(browser.selected_count(), 0);
        assert!(!has_ev!(
            events,
            BrowserEvent::ColumnReloaded { .. } | BrowserEvent::EntriesReplaced { count: 0, .. }
        ));
    }

    let root = loc("/fixture");
    let entries: Vec<_> = (0..OPERATION_PUBLICATION_BATCH)
        .map(|i| batch_entry(&format!("file-{i:03}")))
        .collect();
    let locations: Vec<_> = entries.iter().map(|e| e.location.clone()).collect();

    // Bulk transfer progress keeps completed files visible; rescan defers reconciliation until terminal.
    for with_rescan in [false, true] {
        let (browser, events, _) = scripted_browser(ScriptedSource::scripted(vec![], vec![]));
        browser.navigate(root.clone());
        let id = browser.begin_operation();
        browser.transfer_operation.set(Some(false));
        browser.transfer_destination.replace(Some(root.clone()));
        let cb = browser.operation_callback(id, false, HashSet::new());
        events.borrow_mut().clear();
        for e in &entries {
            browser.handle_directory_change(0, &root, DirectoryChange::Upsert(e.clone()));
        }
        if with_rescan {
            browser.handle_directory_change(0, &root, DirectoryChange::Rescan);
        }
        cb(op_progress(id, entries.len(), None));
        assert_eq!(browser.column_snapshot(0).expect("ok").count, entries.len());
        cb(OperationEvent::Cancelled {
            request_id: id,
            result: CancelledOperation {
                affected_locations: HashSet::from([root.clone()]),
                ..Default::default()
            },
        });
        assert_eq!(browser.column_snapshot(0).expect("ok").count, entries.len());
        assert!(!has_ev!(events, BrowserEvent::ColumnReloaded { .. }));
        assert_eq!(
            has_ev!(events, BrowserEvent::OperationRefreshRequired { depths } if depths == &[0]),
            with_rescan
        );
    }

    // Bulk trash + restore update listing without loading gaps; incremental change applies before rescan refresh.
    let (browser, events, _) = scripted_browser(ScriptedSource {
        watched: true,
        ..ScriptedSource::scripted(vec![], vec![])
    });
    browser.navigate(root.clone());
    let upsert_all = || {
        for e in &entries {
            browser.handle_directory_change(0, &root, DirectoryChange::Upsert(e.clone()));
        }
    };
    upsert_all();
    let del_id = browser.begin_operation();
    browser.deletion_operation.set(true);
    let del = browser.operation_callback(del_id, false, HashSet::new());
    events.borrow_mut().clear();
    for l in &locations {
        browser.handle_directory_change(0, &root, DirectoryChange::Remove(l.clone()));
    }
    del(OperationEvent::DeleteProgress {
        request_id: del_id,
        completed: locations.len(),
        total: locations.len(),
        deleted_locations: locations.clone(),
    });
    assert_eq!(browser.column_snapshot(0).expect("ok").count, 0);
    del(op_deleted(del_id, locations.clone()));
    let res_id = browser.begin_operation();
    browser.restoration_operation.set(true);
    let res = browser.operation_callback(res_id, false, HashSet::new());
    upsert_all();
    res(OperationEvent::RestoreProgress {
        request_id: res_id,
        completed: entries.len(),
        total: entries.len(),
        restored_location: locations.last().cloned(),
    });
    assert_eq!(browser.column_snapshot(0).expect("ok").count, entries.len());
    res(op_restored(res_id, locations.clone(), locations));
    assert!(!has_ev!(events, BrowserEvent::ColumnReloaded { depth: 0 }));

    let (browser, events, _) =
        scripted_browser(ScriptedSource::scripted(vec!["alpha", "beta"], vec![]));
    browser.navigate(root.clone());
    let complete = queue_until_terminal(&browser, false);
    events.borrow_mut().clear();
    browser.handle_directory_change(
        0,
        &root,
        DirectoryChange::Remove(batch_entry("alpha").location),
    );
    browser.handle_directory_change(0, &root, DirectoryChange::Rescan);
    complete();
    assert_eq!(column_names(&browser, 0), ["beta"]);
    assert!(has_ev!(events, BrowserEvent::OperationRefreshRequired { depths } if depths == &[0]));
}

#[test]
fn unwatched_rescan_queued_tree_relocations_and_reentrant_batch_selection() {
    struct Unwatched(Location);
    impl FileSource for Unwatched {
        fn validate_location(&self, _: &Location) -> Result<(), LocationValidationError> {
            Ok(())
        }
        fn enumerate(&self, req: DirectoryRequest, emit: DirectoryEmit) -> LoadHandle {
            let rows = vec![
                named(&req.location, "gone.txt", false),
                named(&req.location, "watched", true),
            ];
            emit(batch_event(req.id, rows));
            emit(finish_event(req.id));
            LoadHandle::new(|| {})
        }
        fn watch(&self, l: Location, _: bool, _: WatchCallback) -> Option<LoadHandle> {
            (l != self.0).then(|| LoadHandle::new(|| {}))
        }
    }
    for restoring in [false, true] {
        let folder = if restoring {
            uri("trash:///")
        } else {
            loc("/fixture")
        };
        let watched = child(&folder, "watched");
        let browser = Browser::new(Rc::new(Unwatched(folder.clone())));
        let events = observe_events(&browser);
        browser.navigate(folder.clone());
        browser.descend(0, watched.clone());
        let id = browser.begin_operation();
        browser.deletion_operation.set(!restoring);
        browser.restoration_operation.set(restoring);
        let emit = browser.operation_callback(id, false, HashSet::new());
        browser.handle_directory_change(1, &watched, DirectoryChange::Rescan);
        let gone = child(&folder, "gone.txt");
        emit(if restoring {
            OperationEvent::RestoreCompletedWithErrors {
                request_id: id,
                restored_locations: vec![gone],
                restored: Vec::new(),
                message: "e".into(),
            }
        } else {
            op_deleted(id, vec![gone])
        });
        assert_eq!(column_names(&browser, 0), ["watched"]);
        assert!(
            has_ev!(events, BrowserEvent::OperationRefreshRequired { depths } if depths == &[1])
        );
    }

    // Queued parent move rebases descendants; queued ancestor removal restores surviving path.
    let (browser, source) = tree(false);
    let complete = queue_until_terminal(&browser, false);
    let old_parent = child(&source.root, "old");
    let old_nested = child(&old_parent, "nested");
    let rm = DirectoryChange::Remove(child(&old_nested, "leaf.txt"));
    browser.handle_directory_change(2, &old_nested, rm);
    let moved = named(&source.root, "renamed", true);
    let mv = DirectoryChange::Move {
        from: old_parent,
        entry: moved.clone(),
    };
    browser.handle_directory_change(0, &source.root, mv);
    source.renamed.set(true);
    complete();
    let new_nested = child(&moved.location, "nested");
    assert_eq!(browser.location_at(2), Some(new_nested.clone()));
    assert_eq!(
        browser.selected_entries()[0].location,
        child(&new_nested, "leaf.txt")
    );
    assert!(source.watches.borrow().contains(&new_nested));
    assert!(source.cancelled_watches.borrow().contains(&old_nested));

    let (browser, source) = tree(false);
    let complete = queue_until_terminal(&browser, true);
    let old = child(&source.root, "old");
    browser.handle_directory_change(1, &old, DirectoryChange::Remove(child(&old, "nested")));
    browser.handle_directory_change(0, &source.root, DirectoryChange::Remove(old));
    complete();
    assert_eq!(
        (browser.location_at(0), browser.location_at(1)),
        (Some(source.root.clone()), None)
    );

    // Incremental batch publishes final selection without holding state borrows.
    let (browser, events, _) = scripted_browser(ScriptedSource::scripted(
        vec!["alpha", "beta", "gamma"],
        vec![],
    ));
    let root = loc("/fixture");
    browser.navigate(root.clone());
    browser.select(0, 1);
    let complete = queue_until_terminal(&browser, true);
    let (weak, outside) = (Rc::downgrade(&browser), Rc::new(Cell::new(None)));
    let seen = outside.clone();
    browser.observe(move |e| {
        let b = weak.upgrade().expect("ok");
        match e {
            BrowserEvent::EntriesSpliced { .. } => assert_eq!(b.selected_positions(0), [0]),
            BrowserEvent::FocusChanged { .. } => seen.set(Some(b.focus_follows_external_change())),
            _ => {}
        }
    });
    events.borrow_mut().clear();
    for n in ["alpha", "gamma"] {
        browser.handle_directory_change(0, &root, DirectoryChange::Remove(batch_entry(n).location));
    }
    complete();
    assert_eq!(outside.get(), Some(true));
    assert!(has_ev!(
        events,
        BrowserEvent::RestorationFinished {
            succeeded: true,
            ..
        }
    ));
}

#[test]
fn monitor_departure_is_published_once_even_when_listing_updates_are_deferred() {
    let _serial = lock_async();
    let root = loc("/fixture");
    for busy in [false, true] {
        let (browser, events, _) = scripted_browser(ScriptedSource {
            watched: true,
            ..ScriptedSource::scripted(vec!["alpha", "beta"], vec![])
        });
        browser.navigate(root.clone());
        assert_eq!(column_names(&browser, 0).len(), 2);
        let operation = busy.then(|| {
            let id = browser.begin_operation();
            browser.transfer_operation.set(Some(false));
            browser.transfer_destination.replace(Some(root.clone()));
            (id, browser.operation_callback(id, false, HashSet::new()))
        });
        events.borrow_mut().clear();
        let removed = browser.entry_at(0, 0).expect("listed entry").location;
        browser.handle_directory_change(0, &root, DirectoryChange::Remove(removed.clone()));
        if let Some((id, cb)) = operation {
            cb(op_pasted(id, Vec::new()));
        }
        assert_eq!(column_names(&browser, 0).len(), 1);
        let departures=events.borrow().iter().filter(|event| {
            matches!(event,BrowserEvent::ExternalItemRemoved{location} if *location == removed)
        }).count();
        assert_eq!(departures, 1);
    }
}
