// SPDX-License-Identifier: MIT

use super::*;

fn rec(name: &str, kind: EntryKind, recent: i64, modified: i64) -> FileEntry {
    FileEntry {
        kind,
        recent_unix_seconds: MetadataValue::Known(recent),
        modified_unix_seconds: MetadataValue::Known(modified),
        ..batch_entry(name)
    }
}

fn load_recent(
    entries: Vec<FileEntry>,
) -> (Rc<Browser>, Rc<RefCell<Vec<BrowserEvent>>>, CapturedLoad) {
    let captured = CapturedLoad::default();
    let browser = Browser::new(Rc::new(BatchReplaySource {
        captured: captured.clone(),
    }));
    let events = observe_events(&browser);
    browser.navigate(uri("recent:///"));
    let (id, emit) = captured.borrow().clone().expect("ok");
    emit(batch_event(id, entries));
    emit(finish_event(id));
    browser.flush_coalesced_capped(None);
    (browser, events, captured)
}

#[test]
fn recent_sorting_locality_rescan_live_retirements_and_bulk_reload() {
    let _serial = lock_async();

    // 1. Default order is Recency Descending without folders_first; direction survives reload; sort stays local.
    let (browser, events, captured) = load_recent(vec![
        rec("old-file", EntryKind::File, 10, 300),
        rec("new-file", EntryKind::File, 20, 1),
        rec("old-dir", EntryKind::Directory, 5, 400),
    ]);
    assert_eq!(
        browser.column_preferences(0),
        Some(ViewPreferences {
            sort_key: SortKey::Recency,
            sort_direction: SortDirection::Descending,
            folders_first: false,
            ..Default::default()
        })
    );
    assert_eq!(
        column_names(&browser, 0),
        ["new-file", "old-file", "old-dir"]
    );
    assert!(!browser.toggle_folders_first(0));
    browser.toggle_hidden_last(0);
    assert!(!browser.preferences().hidden_last);

    browser.set_sort(0, SortKey::Recency, SortDirection::Ascending);
    pump_until(|| finish_count(&events) == 1);
    assert_eq!(
        column_names(&browser, 0),
        ["old-dir", "old-file", "new-file"]
    );
    browser.retry_column(0);
    let (id, emit) = captured.borrow().clone().expect("ok");
    emit(batch_event(
        id,
        vec![
            rec("new", EntryKind::File, 20, 1),
            rec("old", EntryKind::File, 10, 300),
        ],
    ));
    emit(finish_event(id));
    browser.flush_coalesced_capped(None);
    assert_eq!(column_names(&browser, 0), ["old", "new"]);

    let defaults = ViewPreferences::default();
    browser.navigate(loc("/fixture"));
    browser.set_sort(0, SortKey::Recency, SortDirection::Descending);
    assert_eq!(browser.column_preferences(0), Some(defaults));

    // 2. Monitor rescan reloads targets and preserves local sort.
    struct ReloadRecent(
        Rc<RefCell<Vec<FileEntry>>>,
        Rc<RefCell<Option<WatchCallback>>>,
    );
    impl FileSource for ReloadRecent {
        fn validate_location(&self, _: &Location) -> Result<(), LocationValidationError> {
            Ok(())
        }
        fn enumerate(&self, req: DirectoryRequest, emit: DirectoryEmit) -> LoadHandle {
            emit(batch_event(req.id, self.0.borrow().clone()));
            emit(finish_event(req.id));
            LoadHandle::new(|| {})
        }
        fn watch(&self, _: Location, _: bool, n: WatchCallback) -> Option<LoadHandle> {
            self.1.replace(Some(n));
            Some(LoadHandle::new(|| {}))
        }
    }
    let entries = Rc::new(RefCell::new(vec![
        rec("a", EntryKind::File, 20, 1),
        rec("b", EntryKind::File, 10, 2),
    ]));
    let notify = Rc::new(RefCell::new(None));
    let browser = Browser::new(Rc::new(ReloadRecent(entries.clone(), notify.clone())));
    let events = observe_events(&browser);
    browser.navigate(uri("recent:///"));
    browser.set_sort(0, SortKey::Name, SortDirection::Ascending);
    pump_until(|| browser.column_preferences(0).expect("ok").sort_key == SortKey::Name);
    events.borrow_mut().clear();
    entries.replace(vec![
        rec("b", EntryKind::File, 10, 2),
        rec("c", EntryKind::File, 30, 3),
    ]);
    notify.borrow().clone().expect("ok")(DirectoryChange::Rescan);
    assert_eq!(column_names(&browser, 0), ["b", "c"]);
    assert_eq!(
        browser
            .column_preferences(0)
            .map(|p| (p.sort_key, p.folders_first)),
        Some((SortKey::Name, false))
    );
    assert!(has_ev!(events, BrowserEvent::ColumnReloaded { depth: 0 }));

    // 3. Deletion, rename, completed move, and other-column remove/move retire stale items & rebase descendants.
    let (browser, events, _) = load_recent(vec![
        rec("del", EntryKind::File, 50, 1),
        rec("rm", EntryKind::File, 40, 1),
        rec("mv", EntryKind::File, 30, 1),
        rec("ren", EntryKind::File, 20, 1),
        rec("opmv", EntryKind::File, 15, 1),
        rec("proj", EntryKind::Directory, 12, 1),
        rec("kept", EntryKind::File, 10, 2),
    ]);
    events.borrow_mut().clear();
    browser.remove_deleted_locations(&[loc("/fixture/del")], &[]);
    assert!(has_ev!(
        events,
        BrowserEvent::EntriesSpliced { depth: 0, .. }
    ));
    assert!(!has_ev!(events, BrowserEvent::ColumnReloaded { .. }));
    browser.publish_rename(&loc("/fixture/ren"), rec("ren2", EntryKind::File, 20, 1));
    let id = browser.begin_operation();
    browser.transfer_operation.set(Some(true));
    browser
        .transfer_destination
        .replace(Some(loc("/elsewhere")));
    browser.operation_callback(id, false, HashSet::new())(op_pasted(
        id,
        vec![loc("/fixture/opmv")],
    ));
    browser.descend(0, loc("/fixture"));
    browser.descend(1, loc("/fixture/proj"));
    let fx = loc("/fixture");
    browser.handle_directory_change(1, &fx, DirectoryChange::Remove(loc("/fixture/rm")));
    let mv = |from, e| DirectoryChange::Move {
        from: loc(from),
        entry: e,
    };
    browser.handle_directory_change(
        1,
        &fx,
        mv("/fixture/mv", rec("mv2", EntryKind::File, 30, 3)),
    );
    browser.handle_directory_change(
        1,
        &fx,
        mv("/fixture/proj", rec("proj2", EntryKind::Directory, 20, 1)),
    );
    assert_eq!(column_names(&browser, 0), ["kept"]);
    assert_eq!(browser.location_at(2), Some(loc("/fixture/proj2")));

    // 4. Bulk removals reload recent once, or request deferred refresh if rescanned.
    for rescanned in [false, true] {
        let (browser, events, _) = load_recent(vec![rec("stale", EntryKind::File, 20, 1)]);
        let id = browser.begin_operation();
        browser.deletion_operation.set(true);
        let emit = browser.operation_callback(id, false, HashSet::new());
        if rescanned {
            browser.handle_directory_change(0, &uri("recent:///"), DirectoryChange::Rescan);
        }
        events.borrow_mut().clear();
        let bulk: Vec<_> = (0..=MAX_INCREMENTAL_OPERATION_UPDATES)
            .map(|i| loc(&format!("/bulk/{i}")))
            .collect();
        emit(op_deleted(id, bulk));
        assert_eq!(
            count_ev!(events, BrowserEvent::ColumnReloaded { depth: 0 }),
            usize::from(!rescanned)
        );
        assert_eq!(
            count_ev!(events, BrowserEvent::OperationRefreshRequired { depths } if depths == &[0]),
            usize::from(rescanned)
        );
    }
}
