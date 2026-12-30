// SPDX-License-Identifier: MIT

use super::*;

struct WatchedCountingSource {
    watched: bool,
    loads: Rc<Cell<usize>>,
}

impl WatchedCountingSource {
    fn new(watched: bool) -> (Rc<Self>, Rc<Cell<usize>>) {
        let loads = Rc::new(Cell::new(0));
        (
            Rc::new(Self {
                watched,
                loads: loads.clone(),
            }),
            loads,
        )
    }
}

impl FileSource for WatchedCountingSource {
    fn validate_location(&self, _: &Location) -> Result<(), LocationValidationError> {
        Ok(())
    }
    fn enumerate(&self, req: DirectoryRequest, emit: DirectoryEmit) -> LoadHandle {
        self.loads.set(self.loads.get() + 1);
        emit(finish_event(req.id));
        LoadHandle::new(|| {})
    }
    fn watch(&self, _: Location, _: bool, _: WatchCallback) -> Option<LoadHandle> {
        self.watched.then(|| LoadHandle::new(|| {}))
    }
}

fn watched_browser(watched: bool, location: Location) -> (Rc<Browser>, Rc<Cell<usize>>) {
    let (source, loads) = WatchedCountingSource::new(watched);
    let browser = Browser::new(source);
    browser.navigate(location);
    (browser, loads)
}

#[test]
fn a_created_item_is_listed_while_the_monitor_stays_silent() {
    let _serial = lock_async();
    type CreateFn = fn(&Rc<Browser>, Location);
    let creations: [(&str, CreateFn); 2] = [
        ("new folder", Browser::create_new_folder),
        ("new file", Browser::create_new_file),
    ];
    for (name, create) in creations {
        let fixture = tempfile::tempdir().expect("ok");
        let folder = Location::local(fixture.path());
        let (browser, loads) = watched_browser(true, folder.clone());
        browser.set_operation_provider(Rc::new(crate::adapters::LocalOperationProvider));
        let events = observe_events(&browser);
        create(&browser, folder.clone());
        pump_until(|| has_ev!(events, BrowserEvent::EntryCreated { .. }));
        assert_eq!(column_names(&browser, 0), [name]);

        // The monitor's own report, when it does come, adds no second row.
        let entry = browser.entry_at(0, 0).expect("ok");
        browser.handle_monitored_change(0, &folder, DirectoryChange::Upsert(entry));
        assert_eq!(column_names(&browser, 0), [name]);
        assert_eq!(loads.get(), 1, "{name}");
    }
}

#[test]
fn creation_validation_direct_remove_cancellation_and_unmonitored_refresh() {
    assert_eq!(
        deletion_parent_location(&uri("trash:///photo.jpg")),
        Some(uri("trash:///"))
    );

    // Direct remove splices without reload; invalid names & recent:// mutations rejected.
    let browser = Browser::new(Rc::new(FakeFileSource));
    browser.navigate(loc("/fixture"));
    let events = observe_events(&browser);
    browser.remove_deleted_locations(&[loc("/fixture/child")], &[]);
    assert!(browser.entry_at(0, 0).is_none());
    assert!(has_ev!(
        events,
        BrowserEvent::EntriesSpliced { splices, .. } if splices.iter().any(|s| s.removed == 1)
    ));
    assert!(!has_ev!(events, BrowserEvent::ColumnReloaded { .. }));

    for name in ["../escaped", "", "..", "nul\0name"] {
        assert_invalid_creation_is_rejected(name, |b| {
            b.create_directory_with_naming(loc("/fixture"), name.into(), false)
        });
    }
    assert_invalid_creation_is_rejected("../escaped", |b| {
        b.create_file_with_naming(loc("/fixture"), "../escaped".into(), false)
    });

    browser.set_operation_provider(Rc::new(ImmediateOperationProvider));
    events.borrow_mut().clear();
    browser.create_new_folder(loc("/fixture"));
    browser.create_new_file(loc("/fixture"));
    assert!(
        has_ev!(events, BrowserEvent::EntryCreated { location } if *location == loc("/fixture/new folder"))
    );
    assert!(
        has_ev!(events, BrowserEvent::EntryCreated { location } if *location == loc("/fixture/new file"))
    );
    events.borrow_mut().clear();
    for u in ["recent:///", "recent:///entry-id"] {
        let r = uri(u);
        browser.create_new_folder(r.clone());
        browser.create_new_file(r.clone());
        browser.transfer(r, vec![paste_item(loc("/fixture/source.txt"))], false, true);
        assert!(
            events.borrow().is_empty() && browser.current_operation.get().is_none(),
            "{u}"
        );
    }

    // Cancellation refreshes affected remote descendants once.
    let (browser, loads) = watched_browser(false, uri("smb://host/share"));
    let affected = uri("smb://host/share/child");
    browser.descend(0, affected.clone());
    browser.descend(1, uri("smb://host/share/child/grandchild"));
    let events = observe_events(&browser);
    let cancels = Rc::new(Cell::new(0));
    let c = cancels.clone();
    let id = browser.begin_operation();
    browser.deletion_operation.set(true);
    browser
        .operation_load
        .replace(Some(LoadHandle::new(move || c.set(c.get() + 1))));
    let emit = browser.operation_callback(id, false, HashSet::new());
    browser.cancel_file_operation();
    assert_eq!(cancels.get(), 1);
    assert!(!has_ev!(events, BrowserEvent::DeletionFinished { .. }));
    let res = CancelledOperation {
        completed: vec![uri("smb://host/share/a")],
        failed: vec![uri("smb://host/share/b")],
        not_attempted: vec![uri("smb://host/share/c")],
        affected_locations: HashSet::from([affected]),
    };
    emit(OperationEvent::Cancelled {
        request_id: id,
        result: res,
    });
    let locs = events
        .borrow()
        .iter()
        .find_map(|e| match e {
            BrowserEvent::OperationCancelled {
                completed: 1,
                failed: 1,
                not_attempted: 1,
                affected_locations,
                ..
            } => Some(affected_locations.clone()),
            _ => None,
        })
        .expect("ok");
    browser.refresh_after_cancellation(&locs);
    assert_eq!(loads.get(), 5);
    assert!(has_ev!(
        events,
        BrowserEvent::DeletionFinished { succeeded: false }
    ));

    // Stopped transfer reloads destination once depending on watch/rescan/background state.
    let dest = uri("sftp://host/destination");
    type End = fn(OperationRequestId) -> OperationEvent;
    let cancel: End = |id| OperationEvent::Cancelled {
        request_id: id,
        result: CancelledOperation {
            affected_locations: HashSet::from([uri("sftp://host/destination")]),
            ..Default::default()
        },
    };
    let tfail: End = |id| op_tfail(id, Vec::new(), "f");
    for (row, bg, watched, rescanned, ending, reloads) in [
        ("cancel", false, false, false, cancel, 1),
        ("tfail watched", false, true, false, tfail, 0),
        ("tfail rescanned", false, true, true, tfail, 1),
        ("tfail bg", true, false, false, tfail, 1),
    ] {
        let (browser, loads) = watched_browser(watched, dest.clone());
        let ops = Rc::new(crate::test_support::operations::HeldOperations::default());
        browser.set_operation_provider(ops.clone());
        browser.transfer(
            dest.clone(),
            vec![paste_item(uri("sftp://host/source/item.txt"))],
            false,
            false,
        );
        let id = browser.last_started_operation().expect("ok");
        if bg {
            assert!(browser.background_file_operation(id), "{row}");
        }
        if rescanned {
            browser.handle_directory_change(0, &dest, DirectoryChange::Rescan);
        }
        let events = observe_events(&browser);
        let before = loads.get();
        ops.emit(id, ending(id));
        for ev in events.take() {
            match crate::test_support::operations::operation_event(&ev) {
                BrowserEvent::OperationCancelled {
                    affected_locations, ..
                } => browser.refresh_after_cancellation(affected_locations),
                BrowserEvent::OperationRefreshRequired { depths } => {
                    browser.refresh_operation_columns(depths)
                }
                _ => {}
            }
        }
        assert_eq!(loads.get() - before, reloads, "{row}");
    }

    // Restores & completed operations refresh only unmonitored open folders.
    let folder = uri("smb://host/share/folder");
    for (watched, reloaded) in [(false, 2), (true, 0)] {
        let (browser, loads) = watched_browser(watched, uri("smb://host/share"));
        browser.descend(0, folder.clone());
        let id = browser.begin_operation();
        browser.restoration_operation.set(true);
        browser.operation_callback(id, false, HashSet::new())(op_restored(
            id,
            vec![uri("trash:///r")],
            vec![folder.clone()],
        ));
        assert_eq!(loads.get(), 2 + reloaded);
    }
    for (location, elsewhere, watched, create) in [
        (
            uri("smb://host/share"),
            uri("smb://host/other"),
            false,
            true,
        ),
        (loc("/fixture"), loc("/other"), true, false),
    ] {
        let (browser, loads) = watched_browser(watched, location.clone());
        browser.set_operation_provider(Rc::new(ImmediateOperationProvider));
        if create {
            browser.create_directory_with_naming(location.clone(), "New".into(), false);
        } else {
            let item = paste_item(location.child(OsStr::new("old.txt")).expect("ok"));
            browser.transfer(elsewhere, vec![item], true, false);
        }
        assert_eq!(loads.get(), 1 + usize::from(!watched));
    }
}

#[test]
fn rename_abandon_failures_extract_cancel_reveal_rules_and_fallback_targets() {
    // Superseding & cancelled rename emit RenameAbandoned.
    for supersede in [true, false] {
        let browser = Browser::new(Rc::new(FakeFileSource));
        let events = observe_events(&browser);
        let cancelled = Rc::new(Cell::new(false));
        let c = cancelled.clone();
        let id = browser.begin_operation();
        browser.rename_operation.set(Some(id));
        if supersede {
            browser
                .operation_load
                .replace(Some(LoadHandle::new(move || c.set(true))));
            let next = browser.begin_operation();
            assert!(cancelled.get() && browser.current_operation.get() == Some(next));
        } else {
            browser.operation_callback(id, true, HashSet::new())(op_cancelled(id));
            assert_eq!(browser.current_operation.get(), None);
        }
        assert!(has_ev!(events, BrowserEvent::RenameAbandoned { request_id } if *request_id == id));
    }

    // TransferFailed reports partial moves; extract cancel waits for worker.
    let browser = Browser::new(Rc::new(FakeFileSource));
    let events = observe_events(&browser);
    let id = browser.begin_operation();
    browser.transfer_operation.set(Some(true));
    let done = loc("/fixture/completed");
    browser.operation_callback(id, false, HashSet::new())(op_tfail(
        id,
        vec![done.clone()],
        "injected",
    ));
    assert!(
        has_ev!(events, BrowserEvent::TransferFinished { moved_locations } if moved_locations == std::slice::from_ref(&done))
    );
    assert!(
        has_ev!(events, BrowserEvent::OperationFailed { message, .. } if message == "injected")
    );
    for pf in [PasswordFailure::Required, PasswordFailure::Incorrect] {
        let id = browser.begin_operation();
        browser.operation_callback(id, false, HashSet::new())(OperationEvent::Failed {
            request_id: id,
            message: "pw".into(),
            password_failure: Some(pf),
        });
        assert!(
            has_ev!(events, BrowserEvent::OperationFailed { password_failure, .. } if *password_failure == Some(pf))
        );
    }

    let ops = Rc::new(crate::test_support::operations::HeldOperations::default());
    let browser = Browser::new(Rc::new(FakeFileSource));
    browser.set_operation_provider(ops.clone());
    let events = observe_events(&browser);
    browser.extract(
        fixture_entry("/fixture/archive.zip"),
        loc("/fixture"),
        false,
        None,
    );
    let id = browser.last_started_operation().expect("ok");
    browser.cancel_file_operation();
    assert!(ops.cancelled(id) && browser.current_operation.get() == Some(id));
    assert!(!has_ev!(events, BrowserEvent::ArchiveCompleted { .. }));
    ops.emit(
        id,
        OperationEvent::Cancelled {
            request_id: id,
            result: CancelledOperation {
                not_attempted: vec![loc("/fixture/archive.zip")],
                affected_locations: HashSet::from([loc("/fixture")]),
                ..Default::default()
            },
        },
    );
    assert_eq!(browser.current_operation.get(), None);
    assert!(has_ev!(
        events,
        BrowserEvent::ArchiveCompleted { select_name, complete: false, cancelled: true } if select_name.is_empty()
    ));

    // Transfer reveal rules across copy, move, and suppressed/navigated-away cases.
    for (moving, away, failed) in [
        (false, false, false),
        (true, false, false),
        (false, true, false),
        (false, false, true),
    ] {
        let browser = Browser::new(Rc::new(FakeFileSource));
        let (root, dest) = (loc("/fixture"), loc("/fixture/archive"));
        browser.navigate(root.clone());
        let events = observe_events(&browser);
        let id = browser.begin_operation();
        browser.transfer_operation.set(Some(moving));
        browser.transfer_destination.replace(Some(dest.clone()));
        browser.transfer_reveal.set(true);
        if !moving && !failed {
            browser
                .created_locations
                .replace(vec![loc("/fixture/archive/report (copy).txt")]);
        }
        let cb = browser.operation_callback(id, false, HashSet::new());
        if away {
            browser.navigate(loc("/elsewhere"));
            browser.navigate(root);
        }
        if failed {
            cb(op_tfail(id, Vec::new(), "denied"));
        } else {
            if moving {
                cb(op_moved(
                    id,
                    loc("/fixture/report.txt"),
                    loc("/fixture/archive/report (1).txt"),
                    false,
                ));
            }
            cb(op_pasted(id, vec![loc("/fixture/report.txt")]));
        }
        let reveals: Vec<_> = events
            .borrow()
            .iter()
            .filter_map(|e| match e {
                BrowserEvent::TransferReveal {
                    destination,
                    locations,
                } => Some((destination.clone(), locations.clone())),
                _ => None,
            })
            .collect();
        let expected = if away || failed {
            Vec::new()
        } else {
            let name = if moving {
                "report (1).txt"
            } else {
                "report (copy).txt"
            };
            vec![(dest, vec![loc(&format!("/fixture/archive/{name}"))])]
        };
        assert_eq!(reveals, expected);
    }

    // Entered folder fallback for deletion & transfer when child has no selection.
    let browser = Browser::new(Rc::new(FakeFileSource));
    browser.navigate(loc("/fixture"));
    browser.select(0, 0);
    browser.descend(0, loc("/fixture/child"));
    assert_eq!(
        browser.deletion_entries()[0].location,
        loc("/fixture/child")
    );
    assert_eq!(
        browser.transfer_entries()[0].location,
        loc("/fixture/child")
    );
}
