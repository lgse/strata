// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn stale_filtering_cancel_gating_observer_reentrancy_and_weak_drop() {
    // 1. Stale progress/terminals and delete entry counts cannot contaminate current op.
    let (browser, events, _) = scripted_browser(ScriptedSource::manual(vec![], vec![]));
    browser.navigate(loc("/fixture"));
    let stale_id = browser.begin_operation();
    let stale = browser.operation_callback(stale_id, false, HashSet::new());
    let req_id = browser.begin_operation();
    browser.transfer_operation.set(Some(false));
    browser
        .transfer_destination
        .replace(Some(loc("/fixture/destination")));
    let current = browser.operation_callback(req_id, false, HashSet::new());
    events.borrow_mut().clear();

    let stale_prog = op_progress(stale_id, 1, Some(loc("/fixture/destination/stale")));
    stale(stale_prog.clone());
    current(stale_prog);
    stale(op_pasted(stale_id, Vec::new()));
    stale(op_pasted(req_id, Vec::new()));
    stale(OperationEvent::DeleteEntriesRemoved {
        request_id: stale_id,
        removed: 10,
    });
    assert!(events.borrow().is_empty());

    let created = loc("/fixture/destination/current");
    current(OperationEvent::DeleteEntriesRemoved {
        request_id: req_id,
        removed: 25,
    });
    current(op_progress(req_id, 1, Some(created.clone())));
    current(op_pasted(req_id, Vec::new()));
    current(op_pasted(req_id, Vec::new()));
    assert!(
        has_ev!(events, BrowserEvent::TransferReveal { locations, .. } if *locations == [created.clone()])
    );
    assert!(has_ev!(
        events,
        BrowserEvent::DeletionEntriesRemoved { removed: 25 }
    ));
    assert_eq!(count_ev!(events, BrowserEvent::TransferCompleted), 1);

    // 2. Cancelling transfer blocks new mutations until terminal event.
    let (browser, events, _) = scripted_browser(ScriptedSource::manual(vec![], vec![]));
    let id = browser.begin_operation();
    browser.transfer_operation.set(Some(false));
    let cb = browser.operation_callback(id, false, HashSet::new());
    browser.cancel_file_operation();
    assert!(browser.transfer_cancel_pending.get() && browser.try_begin_operation().is_none());
    browser.set_operation_provider(Rc::new(ImmediateOperationProvider));
    browser.transfer(
        loc("/fixture/destination"),
        vec![paste_item(loc("/fixture/source"))],
        false,
        false,
    );
    assert!(browser.is_current_operation(id));
    assert!(!has_ev!(events, BrowserEvent::TransferStarted { .. }));
    assert!(has_ev!(events, BrowserEvent::TransferCancellationPending));
    cb(op_tfail(id, Vec::new(), "f"));
    assert!(!browser.transfer_cancel_pending.get() && browser.can_start_operation());

    type Occupy = fn(&Browser);
    let occupies: [(&str, Occupy); 4] = [
        ("move", |browser| browser.transfer_operation.set(Some(true))),
        ("restore", |browser| browser.restoration_operation.set(true)),
        ("extract", |browser| browser.archive_operation.set(true)),
        ("trash again", |browser| {
            browser.deletion_operation.set(true)
        }),
    ];
    for (name, occupy) in occupies {
        events.borrow_mut().clear();
        let running = browser.begin_operation();
        occupy(&browser);
        assert!(!browser.can_start_operation(), "{name}");
        assert_eq!(browser.is_restoring_from_trash(), name == "restore");
        assert!(browser.try_begin_operation().is_none(), "{name}");
        assert!(browser.is_current_operation(running), "{name}");
        assert!(has_ev!(events, BrowserEvent::OperationInProgress), "{name}");
        browser.operation_callback(running, false, HashSet::new())(op_failed(running, name));
        assert!(browser.can_start_operation(), "{name}");
    }

    // 3. Progress observer can supersede op; finish observer navigation suppresses reveal; held callback doesn't retain Browser.
    let (browser, events, _) = scripted_browser(ScriptedSource::manual(vec![], vec![]));
    let id = browser.begin_operation();
    let cb = browser.operation_callback(id, false, HashSet::new());
    let repl = Rc::new(Cell::new(None));
    let (obs, weak) = (repl.clone(), Rc::downgrade(&browser));
    browser.observe(move |e| {
        if matches!(e, BrowserEvent::DeletionProgress { .. }) {
            obs.set(Some(weak.upgrade().expect("ok").begin_operation()));
        }
    });
    cb(OperationEvent::DeleteProgress {
        request_id: id,
        completed: 1,
        total: 2,
        deleted_locations: Vec::new(),
    });
    cb(op_failed(id, "stale"));
    let repl_id = repl.get().expect("ok");
    browser.operation_callback(repl_id, false, HashSet::new())(op_failed(repl_id, "current"));
    assert!(has_ev!(events, BrowserEvent::OperationFailed { message, .. } if message == "current"));
    assert!(!has_ev!(events, BrowserEvent::OperationFailed { message, .. } if message == "stale"));

    let (browser, events, _) = scripted_browser(ScriptedSource::manual(vec![], vec![]));
    browser.navigate(loc("/fixture"));
    let id = browser.begin_operation();
    browser.transfer_operation.set(Some(false));
    browser
        .transfer_destination
        .replace(Some(loc("/fixture/destination")));
    browser
        .created_locations
        .replace(vec![loc("/fixture/destination/copied")]);
    let cb = browser.operation_callback(id, false, HashSet::new());
    let weak = Rc::downgrade(&browser);
    browser.observe(move |e| {
        if matches!(e, BrowserEvent::TransferFinished { .. }) {
            let b = weak.upgrade().expect("ok");
            assert!(!b.is_current_operation(id));
            b.navigate(loc("/elsewhere"));
        }
    });
    cb(op_pasted(id, Vec::new()));
    assert_eq!(browser.active_location(), Some(loc("/elsewhere")));
    assert!(!has_ev!(events, BrowserEvent::TransferReveal { .. }));
    assert!(matches!(
        events.borrow().last(),
        Some(BrowserEvent::TransferCompleted)
    ));

    let (browser, events, _) = scripted_browser(ScriptedSource::manual(vec![], vec![]));
    let id = browser.begin_operation();
    let cb = browser.operation_callback(id, false, HashSet::new());
    let weak = Rc::downgrade(&browser);
    drop(browser);
    assert!(weak.upgrade().is_none());
    cb(op_failed(id, "late"));
    assert!(events.borrow().is_empty());
}

#[test]
fn superseded_operations_still_report_each_location_they_changed() {
    #[derive(Clone, Copy)]
    enum Kind {
        Copy,
        Move,
        Del,
    }
    let (item, landed, over) = (
        loc("/fixture/docs"),
        loc("/fixture/archive/docs"),
        loc("/fixture/archive/docs/note.txt"),
    );
    let idv = folder_identity(2, 1);
    let moved = |id, m| op_moved(id, item.clone(), landed.clone(), m);
    let merged = |id| OperationEvent::Merged {
        request_id: id,
        source: item.clone(),
        created: Vec::new(),
        overwritten: vec![over.clone()],
        placed: HashMap::new(),
    };
    type Script<'a> = Box<dyn Fn(OperationRequestId) -> Vec<OperationEvent> + 'a>;
    let cases: Vec<(&str, Option<Kind>, Script, Vec<LocationChange>)> = vec![
        (
            "open move",
            Some(Kind::Move),
            Box::new(|id| vec![moved(id, false)]),
            vec![relocated(&item, &landed)],
        ),
        (
            "merged move",
            Some(Kind::Move),
            Box::new(|id| {
                vec![
                    merged(id),
                    moved(id, true),
                    op_pasted(id, vec![item.clone()]),
                ]
            }),
            vec![
                removed(&over),
                LocationChange::Relocated(item.clone(), landed.clone(), true),
            ],
        ),
        (
            "merged copy",
            Some(Kind::Copy),
            Box::new(|id| vec![merged(id), op_pasted(id, vec![item.clone()])]),
            Vec::new(),
        ),
        (
            "cancelled trash",
            Some(Kind::Del),
            Box::new(|id| {
                vec![
                    op_trashed(id, item.clone(), idv),
                    OperationEvent::DeleteProgress {
                        request_id: id,
                        completed: 1,
                        total: 2,
                        deleted_locations: vec![item.clone()],
                    },
                    OperationEvent::Cancelled {
                        request_id: id,
                        result: CancelledOperation {
                            completed: vec![item.clone()],
                            ..Default::default()
                        },
                    },
                ]
            }),
            vec![LocationChange::Removed(item.clone(), Some(idv))],
        ),
        (
            "deleted terminal",
            Some(Kind::Del),
            Box::new(|id| vec![op_deleted(id, vec![item.clone()])]),
            vec![removed(&item)],
        ),
        (
            "restore w/id",
            None,
            Box::new(|id| {
                vec![
                    OperationEvent::ItemRestored {
                        request_id: id,
                        location: item.clone(),
                        identity: idv,
                    },
                    op_restored(id, vec![uri("trash:///docs")], vec![item.clone()]),
                ]
            }),
            vec![LocationChange::Restored(item.clone(), Some(idv))],
        ),
    ];
    for (case, kind, script, expected) in cases {
        let (browser, events, _) = scripted_browser(ScriptedSource::manual(vec![], vec![]));
        let stale_id = browser.begin_operation();
        match kind {
            Some(Kind::Copy) => browser.transfer_operation.set(Some(false)),
            Some(Kind::Move) => browser.transfer_operation.set(Some(true)),
            Some(Kind::Del) => browser.deletion_operation.set(true),
            None => {}
        }
        let stale = browser.operation_callback(stale_id, false, HashSet::new());
        browser.begin_operation();
        events.borrow_mut().clear();
        for ev in script(stale_id) {
            stale(ev);
        }
        let e = events.borrow();
        assert_eq!(location_changes(&e), expected, "{case}");
        assert_eq!(e.len(), expected.len(), "{case}");
    }
}
