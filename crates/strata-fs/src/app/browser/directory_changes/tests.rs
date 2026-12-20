// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn staged_overrides_rescan_live_drain_and_operation_departures() {
    let _serial = lock_async();
    let root = loc("/fixture");

    // 1. Staged move/remove/recreate overrides late enumeration rows.
    let (browser, events, source) = scripted_browser(ScriptedSource::manual(vec![], vec![]));
    browser.navigate(root.clone());
    let (id, emit) = source.enumerate_calls.borrow()[0].clone();
    let old = batch_entry("old");
    emit(batch_event(id, vec![old.clone()]));
    let recreated = staged_entry("new", EntryKind::File, MetadataValue::Known(42), 10);
    let mv = DirectoryChange::Move {
        from: old.location.clone(),
        entry: batch_entry("new"),
    };
    browser.handle_directory_change(0, &root, mv);
    browser.handle_directory_change(
        0,
        &root,
        DirectoryChange::Remove(recreated.location.clone()),
    );
    browser.handle_directory_change(0, &root, DirectoryChange::Upsert(recreated));
    emit(batch_event(id, vec![old, batch_entry("new")]));
    assert!(!has_ev!(events, BrowserEvent::EntriesSpliced { .. }));
    emit(finish_event(id));
    assert_eq!(column_names(&browser, 0), ["new"]);
    assert_eq!(
        browser.entry_at(0, 0).expect("ok").size,
        MetadataValue::Known(42)
    );

    // 2. Rescan restarts loading and rejects superseded enumeration.
    let (browser, _, source) = scripted_browser(ScriptedSource::manual(vec![], vec![]));
    browser.navigate(root.clone());
    let (old_id, old_emit) = source.enumerate_calls.borrow()[0].clone();
    old_emit(batch_event(old_id, vec![batch_entry("old")]));
    browser.handle_directory_change(0, &root, DirectoryChange::Rescan);
    let (cur_id, cur_emit) = source.enumerate_calls.borrow()[1].clone();
    old_emit(batch_event(old_id, vec![batch_entry("stale")]));
    old_emit(finish_event(old_id));
    assert!(browser.column_snapshot(0).expect("ok").loading);
    // A watch can report a replacement before the first batch of the rescan.
    browser.handle_monitored_change(
        0,
        &root,
        DirectoryChange::Upsert(entry_at(loc("/fixture/link"), EntryKind::FileSymbolicLink)),
    );
    cur_emit(batch_event(
        cur_id,
        vec![batch_entry("current"), batch_entry("link")],
    ));
    cur_emit(finish_event(cur_id));
    assert_eq!(column_names(&browser, 0), ["current", "link"]);
    assert!(
        browser
            .entry_at(0, 1)
            .is_some_and(|entry| entry.is_symbolic_link())
    );

    // 3. Live monitor delta drains publication tails before splicing.
    let (browser, events, source) = scripted_browser(ScriptedSource::manual(vec![], vec![]));
    browser.navigate(root.clone());
    let (id, emit) = source.enumerate_calls.borrow()[0].clone();
    let rows: Vec<_> = (0..700)
        .map(|i| batch_entry(&format!("file-{i:03}")))
        .collect();
    emit(batch_event(id, rows));
    emit(finish_event(id));
    assert!(!has_ev!(events, BrowserEvent::LoadFinished { .. }));
    browser.handle_directory_change(
        0,
        &root,
        DirectoryChange::Remove(batch_entry("file-699").location),
    );
    assert_eq!(browser.column_snapshot(0).expect("ok").count, 699);
    let ev = events.borrow();
    let fin = ev
        .iter()
        .position(|e| matches!(e, BrowserEvent::LoadFinished { .. }))
        .expect("ok");
    let spl = ev
        .iter()
        .position(|e| matches!(e, BrowserEvent::EntriesSpliced { .. }))
        .expect("ok");
    assert!(fin < spl);
    drop(ev);
    browser.cancel_publish(0);

    // 4. Stale watcher rescan during op ignored; deferred root departure applies on op end; unconfirmed keeps changes.
    let (browser, events, _) = scripted_browser(ScriptedSource::scripted(vec!["current"], vec![]));
    browser.navigate(root.clone());
    let id = browser.begin_operation();
    browser.deletion_operation.set(true);
    let done = browser.operation_callback(id, false, HashSet::new());
    events.borrow_mut().clear();
    browser.handle_directory_change(0, &loc("/old-location"), DirectoryChange::Rescan);
    done(op_deleted(id, Vec::new()));
    assert!(!has_ev!(events, BrowserEvent::ColumnReloaded { .. }));

    let renamed = loc("/fixture-renamed");
    for rename in [false, true] {
        let (browser, events, source) =
            scripted_browser(ScriptedSource::scripted(vec!["current"], vec![]));
        source.identities.identify(&root);
        browser.navigate(root.clone());
        let id = browser.begin_operation();
        if rename {
            browser.deletion_operation.set(true);
        } else {
            browser.transfer_operation.set(Some(true));
            browser.transfer_destination.replace(Some(loc("/else")));
            browser.transfer_reveal.set(false);
        }
        let done = browser.operation_callback(id, false, HashSet::new());
        source.missing.borrow_mut().insert(root.clone());
        if rename {
            source.identities.rename(&root, &renamed);
        }
        events.borrow_mut().clear();
        browser.handle_directory_change(0, &root, DirectoryChange::Remove(root.clone()));
        assert_eq!(browser.location_at(0), Some(root.clone()));
        done(if rename {
            op_deleted(id, Vec::new())
        } else {
            op_pasted(id, Vec::new())
        });
        assert_eq!(
            browser.location_at(0),
            Some(if rename { renamed.clone() } else { loc("/") })
        );
        assert_eq!(
            has_ev!(events, BrowserEvent::ColumnsRelocated { from_depth: 0 }),
            rename
        );
        assert_eq!(has_ev!(events, BrowserEvent::Reset), !rename);
    }

    let (browser, _, source) = scripted_browser(ScriptedSource::scripted(vec!["current"], vec![]));
    browser.navigate(root.clone());
    let id = browser.begin_operation();
    browser.deletion_operation.set(true);
    let done = browser.operation_callback(id, false, HashSet::new());
    source.unreachable.borrow_mut().insert(root.clone());
    browser.handle_directory_change(0, &root, DirectoryChange::Upsert(batch_entry("added")));
    browser.handle_directory_change(0, &root, DirectoryChange::Remove(root.clone()));
    done(op_deleted(id, Vec::new()));
    assert_eq!(column_names(&browser, 0), ["added", "current"]);
}

#[test]
fn moves_operation_changes_and_bursts_during_a_reload_keep_the_whole_listing() {
    let _serial = lock_async();
    let root = loc("/fixture");
    let reloading = || {
        let (browser, _, source) = scripted_browser(ScriptedSource::manual(vec![], vec![]));
        browser.navigate(root.clone());
        let (id, emit) = source.enumerate_calls.borrow()[0].clone();
        emit(batch_event(
            id,
            vec![batch_entry("current"), batch_entry("old")],
        ));
        emit(finish_event(id));
        (browser, source)
    };
    let finish_reload = |browser: &Rc<Browser>, source: &ScriptedSource| {
        let reload = browser.state.borrow().request_id_for_depth(0).expect("ok");
        let (id, emit) = source
            .enumerate_calls
            .borrow()
            .iter()
            .find(|(id, _)| *id == reload)
            .cloned()
            .expect("ok");
        emit(batch_event(
            id,
            vec![batch_entry("current"), batch_entry("old")],
        ));
        emit(finish_event(id));
    };

    let (browser, source) = reloading();
    browser.descend(0, batch_entry("old").location);
    browser.refresh_column(0);
    browser.handle_monitored_change(
        0,
        &root,
        DirectoryChange::Move {
            from: batch_entry("old").location,
            entry: batch_entry("new"),
        },
    );
    finish_reload(&browser, &source);
    assert_eq!(column_names(&browser, 0), ["current", "new"]);
    assert_eq!(browser.location_at(1), Some(batch_entry("new").location));

    let (browser, source) = reloading();
    let id = browser.begin_operation();
    browser.deletion_operation.set(true);
    let done = browser.operation_callback(id, false, HashSet::new());
    browser.refresh_column(0);
    browser.handle_monitored_change(0, &root, DirectoryChange::Upsert(batch_entry("new")));
    done(op_deleted(id, Vec::new()));
    finish_reload(&browser, &source);
    assert_eq!(column_names(&browser, 0), ["current", "new", "old"]);

    let (browser, source) = reloading();
    browser.live_changes.batching.set(true);
    browser.handle_monitored_change(0, &root, DirectoryChange::Upsert(batch_entry("new")));
    browser.refresh_column(0);
    browser.publish_queued_live_changes();
    finish_reload(&browser, &source);
    assert_eq!(column_names(&browser, 0), ["current", "new", "old"]);
}

#[test]
fn external_removal_of_open_folder_or_ancestor_lands_cursor_on_nearest_neighbor() {
    let root = loc("/fixture");
    let make = |names: &[&str], open: &str| {
        let rows = names
            .iter()
            .map(|n| FileEntry {
                is_hidden: n.starts_with('.'),
                ..staged_entry(n, EntryKind::Directory, MetadataValue::Unknown, 1)
            })
            .collect();
        Rc::new(MapSource {
            listings: RefCell::new(HashMap::from([
                (root.clone(), rows),
                (loc(&format!("/fixture/{open}")), Vec::new()),
            ])),
            unmounted: None,
            missing_if_absent: true,
        })
    };

    for (names, open, exp) in [
        (
            &["alpha", "bravo", "charlie"][..],
            "bravo",
            Some((1, "charlie")),
        ),
        (
            &[".hidden", "alpha", "charlie"],
            "charlie",
            Some((1, "alpha")),
        ),
        (&[".hidden", "only"], "only", None),
    ] {
        let source = make(names, open);
        let browser = Browser::new(source.clone());
        browser.navigate(root.clone());
        let open_loc = loc(&format!("/fixture/{open}"));
        browser.descend(0, open_loc.clone());
        source
            .listings
            .borrow_mut()
            .get_mut(&root)
            .expect("ok")
            .retain(|e| e.location != open_loc);
        source.listings.borrow_mut().remove(&open_loc);
        browser.handle_directory_change(0, &root, DirectoryChange::Remove(open_loc));
        assert_eq!(browser.location_at(1), None);
        assert_eq!(
            browser.focused_item().map(|(_, p, e)| (p, e.display_name)),
            exp.map(|(p, n)| (p, n.to_owned()))
        );
    }

    let (bravo, nested) = (loc("/fixture/bravo"), loc("/fixture/bravo/nested"));
    let source = make(&["alpha", "bravo", "charlie"], "bravo");
    source.listings.borrow_mut().insert(
        bravo.clone(),
        vec![entry_at(nested.clone(), EntryKind::Directory)],
    );
    source
        .listings
        .borrow_mut()
        .insert(nested.clone(), Vec::new());
    let browser = Browser::new(source.clone());
    browser.navigate(root.clone());
    browser.descend(0, bravo.clone());
    browser.descend(1, nested);
    source
        .listings
        .borrow_mut()
        .get_mut(&root)
        .expect("ok")
        .retain(|e| e.location != bravo);
    source.listings.borrow_mut().remove(&bravo);
    browser.handle_directory_change(0, &root, DirectoryChange::Remove(bravo));
    assert_eq!(browser.location_at(1), None);
    assert_eq!(
        browser
            .focused_item()
            .map(|(d, p, e)| (d, p, e.display_name)),
        Some((0, 1, "charlie".to_owned()))
    );
}

#[test]
fn external_removal_notifies_immediately_and_once_across_delivery_modes() {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Mode {
        Idle,
        DuringTransfer,
        LiveBatching,
    }
    let _serial = lock_async();
    for mode in [Mode::Idle, Mode::DuringTransfer, Mode::LiveBatching] {
        for is_move in [false, true] {
            let (browser, root, old, change, expected, relocated) = if is_move {
                let root = loc("/fixture");
                let old = loc("/fixture/old");
                let renamed = entry_at(loc("/fixture/renamed"), EntryKind::Directory);
                let source = Rc::new(MapSource {
                    listings: RefCell::new(HashMap::from([
                        (
                            root.clone(),
                            vec![entry_at(old.clone(), EntryKind::Directory)],
                        ),
                        (old.clone(), Vec::new()),
                        (renamed.location.clone(), Vec::new()),
                    ])),
                    unmounted: None,
                    missing_if_absent: true,
                });
                let browser = Browser::new(source.clone());
                browser.navigate(root.clone());
                browser.descend(0, old.clone());
                let target = renamed.location.clone();
                source
                    .listings
                    .borrow_mut()
                    .insert(root.clone(), vec![renamed.clone()]);
                source.listings.borrow_mut().remove(&old);
                let change = DirectoryChange::Move {
                    from: old.clone(),
                    entry: renamed,
                };
                (browser, root, old, change, vec!["renamed"], Some(target))
            } else {
                let (browser, _, _) =
                    scripted_browser(ScriptedSource::scripted(vec!["old"], vec![]));
                let root = loc("/fixture");
                browser.navigate(root.clone());
                let old = loc("/fixture/old");
                (
                    browser,
                    root,
                    old.clone(),
                    DirectoryChange::Remove(old),
                    Vec::new(),
                    None,
                )
            };
            let events = observe_events(&browser);
            let flush: Box<dyn FnOnce()> = match mode {
                Mode::Idle => Box::new(|| {}),
                Mode::DuringTransfer => {
                    let id = browser.begin_operation();
                    browser.transfer_operation.set(Some(false));
                    browser.transfer_destination.replace(Some(root.clone()));
                    let done = browser.operation_callback(id, false, HashSet::new());
                    Box::new(move || done(op_pasted(id, Vec::new())))
                }
                Mode::LiveBatching => {
                    browser.live_changes.batching.set(true);
                    let browser = browser.clone();
                    Box::new(move || browser.publish_queued_live_changes())
                }
            };
            events.borrow_mut().clear();
            browser.handle_monitored_change(0, &root, change);
            let count = || {
                count_ev!(
                    events,
                    BrowserEvent::ExternalItemRemoved { location } if location == &old
                )
            };
            assert_eq!(count(), 1);
            if mode != Mode::Idle {
                assert_eq!(column_names(&browser, 0), ["old"]);
            }
            flush();
            assert_eq!(count(), 1);
            assert_eq!(column_names(&browser, 0), expected);
            assert_eq!(browser.location_at(1), relocated);
        }
    }
}
