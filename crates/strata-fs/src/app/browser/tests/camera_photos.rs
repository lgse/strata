// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn camera_device_order_sorts_scan_budgets_deletions_and_refresh_scoping() {
    let _serial = lock_async();
    let camera = uri("gphoto2://camera/");
    let cam_entry = |n: &str, m: i64| FileEntry {
        size: MetadataValue::Known(1),
        modified_unix_seconds: MetadataValue::Known(m),
        ..entry_at(
            uri(&format!("gphoto2://camera/202609_a/{n}")),
            EntryKind::File,
        )
    };

    // 1. DeviceOrder appends in arrival order, preserves selection across batches & explicit sorts, and doesn't leak.
    let captured = CapturedLoad::default();
    let browser = Browser::new(Rc::new(BatchReplaySource {
        captured: captured.clone(),
    }));
    let events = observe_events(&browser);
    browser.navigate(camera.clone());
    let (id, emit) = captured.borrow().clone().expect("ok");
    emit(batch_event(
        id,
        vec![cam_entry("z.jpg", 20), cam_entry("m.jpg", 10)],
    ));
    browser.flush_coalesced_capped(None);
    browser.select(0, 1);
    emit(batch_event(
        id,
        vec![cam_entry("b.jpg", 5), cam_entry("a.jpg", 30)],
    ));
    emit(finish_event(id));
    browser.flush_coalesced_capped(None);
    assert_eq!(
        column_names(&browser, 0),
        ["z.jpg", "m.jpg", "b.jpg", "a.jpg"]
    );
    assert_eq!(
        (browser.selected_positions(0), replaced_count(&events)),
        (vec![1], 0)
    );

    browser.set_sort(0, SortKey::Modified, SortDirection::Ascending);
    pump_until(|| finish_count(&events) == 1);
    assert_eq!(
        column_names(&browser, 0),
        ["b.jpg", "m.jpg", "z.jpg", "a.jpg"]
    );
    assert_eq!(browser.selected_entries()[0].display_name, "m.jpg");

    browser.set_sort_key(0, SortKey::DeviceOrder);
    let (new_id, new_emit) = captured.borrow().clone().expect("ok");
    assert_ne!(new_id, id);
    emit(batch_event(id, vec![batch_entry("stale.jpg")]));
    new_emit(batch_event(
        new_id,
        vec![cam_entry("z.jpg", 20), cam_entry("a.jpg", 30)],
    ));
    browser.flush_coalesced_capped(None);
    assert_eq!(column_names(&browser, 0), ["z.jpg", "a.jpg"]);
    browser.navigate(loc("/fixture"));
    browser.set_sort_key(0, SortKey::DeviceOrder);
    assert_eq!(
        browser.column_preferences(0).expect("ok").sort_key,
        SortKey::Modified
    );

    // 2. Camera root uses unbounded scan; peeks & non-camera roots stay bounded.
    struct Spy(Rc<RefCell<Vec<DirectoryRequest>>>);
    impl FileSource for Spy {
        fn validate_location(&self, _: &Location) -> Result<(), LocationValidationError> {
            Ok(())
        }
        fn enumerate(&self, req: DirectoryRequest, _: DirectoryEmit) -> LoadHandle {
            self.0.borrow_mut().push(req);
            LoadHandle::new(|| {})
        }
    }
    let reqs = Rc::new(RefCell::new(Vec::new()));
    let browser = Browser::new(Rc::new(Spy(reqs.clone())));
    for l in [
        loc("/fixture"),
        uri("mtp://phone/"),
        uri("gphoto2://camera/DCIM/"),
    ] {
        browser.navigate(l);
        let r = reqs.borrow_mut().pop().expect("ok");
        assert!(r.max_entries < usize::MAX && r.time_budget < Duration::MAX);
    }
    browser.begin_peek(0, camera.clone());
    assert!(reqs.borrow_mut().pop().expect("ok").max_entries < usize::MAX);
    browser.navigate(camera.clone());
    browser.refresh_all();
    assert_eq!(reqs.borrow().len(), 2);
    assert!(
        reqs.borrow()
            .iter()
            .all(|r| r.max_entries == usize::MAX && r.time_budget == Duration::MAX)
    );

    // 3. Exact nested URI deletion; bulk & subfolder refresh scope to matching device once.
    let browser = Browser::new(Rc::new(FakeFileSource));
    let (e1, e2) = (
        entry_at(uri("gphoto2://camera/202401_a/IMG.JPG"), EntryKind::File),
        entry_at(uri("gphoto2://camera/202402_a/IMG.JPG"), EntryKind::File),
    );
    {
        let mut s = browser.state.borrow_mut();
        s.navigate(camera.clone(), RequestId(1));
        let _ = s.apply_batch(RequestId(1), vec![e1.clone(), e2.clone()]);
    }
    browser.remove_deleted_locations(&[e1.location], &[]);
    assert_eq!(browser.column_snapshot(0).expect("ok").count, 1);
    assert_eq!(
        browser.entry_at(0, 0).map(|e| e.location),
        Some(e2.location)
    );

    let count = Rc::new(Cell::new(0));
    let browser = Browser::new(Rc::new(RecordingFileSource {
        request_count: count.clone(),
    }));
    browser.state.borrow_mut().navigate(camera, RequestId(1));
    let del: Vec<_> = (0..=MAX_INCREMENTAL_OPERATION_UPDATES)
        .map(|i| uri(&format!("gphoto2://camera/f-{i}/i.jpg")))
        .collect();
    browser.remove_deleted_locations(&del, &[]);
    browser.refresh_columns_at_many(&del.iter().filter_map(Location::parent).collect::<Vec<_>>());
    browser.refresh_after_cancellation(&HashSet::from([uri("gphoto2://other/202401_a")]));
    assert_eq!(count.get(), 2);
    browser.refresh_after_cancellation(&HashSet::from([uri("gphoto2://camera/202401_a")]));
    assert_eq!(count.get(), 3);
}
