// SPDX-License-Identifier: MIT

use std::sync::Arc;

use super::*;

#[test]
fn staging_remote_flush_refresh_close_deltas_large_stream_and_sort_keys() {
    let _serial = lock_async();

    // 1. Queued remote rows flush within latency bound while load remains open.
    let (browser, events, source) = scripted_browser(ScriptedSource::manual(vec![], vec![]));
    browser.navigate(uri("sftp://host/share"));
    let (id, emit) = source.enumerate_calls.borrow()[0].clone();
    emit(batch_event(id, vec![batch_entry("alpha")]));
    emit(batch_event(id, vec![batch_entry("beta")]));
    assert_eq!(column_names(&browser, 0), ["alpha"]);
    pump_until(|| column_names(&browser, 0) == ["alpha", "beta"]);
    assert!(!has_ev!(events, BrowserEvent::LoadFinished { .. }));
    emit(finish_event(id));
    assert!(has_ev!(events, BrowserEvent::LoadFinished { .. }));

    // 2. Refresh drops staged batches & awaiting sort; close_column clears sort & deeper staging.
    let ab = || vec![batch_entry("alpha"), batch_entry("beta")];
    let (browser, events, source) = scripted_browser(ScriptedSource::manual(
        vec!["alpha", "beta"],
        vec![FillAnswer::Never; 2],
    ));
    browser.navigate(loc("/fixture"));
    let (id, emit) = source.enumerate_calls.borrow()[0].clone();
    emit(batch_event(id, ab()));
    assert_eq!(replaced_count(&events), 0);
    browser.refresh_column(0);
    assert!(!browser.staging.borrow().contains_key(&0));
    let (id, emit) = source.enumerate_calls.borrow()[1].clone();
    emit(batch_event(id, ab()));
    emit(finish_event(id));
    browser.set_sort(0, SortKey::Size, SortDirection::Ascending);
    pump_until(|| !source.fill_calls.borrow().is_empty());
    browser.refresh_column(0);
    assert!(browser.sort_awaiting_fill.borrow().is_empty() && finish_count(&events) == 1);
    let (id, emit) = source.enumerate_calls.borrow()[2].clone();
    emit(batch_event(id, ab()));
    emit(finish_event(id));
    browser.descend(0, loc("/fixture/sub"));
    let (id, emit) = source.enumerate_calls.borrow()[3].clone();
    emit(batch_event(id, ab()));
    emit(finish_event(id));
    browser.set_sort(1, SortKey::Size, SortDirection::Ascending);
    pump_until(|| source.fill_calls.borrow().len() == 2);
    browser.descend(1, loc("/fixture/sub/deep"));
    let (id, emit) = source.enumerate_calls.borrow()[4].clone();
    emit(batch_event(id, vec![batch_entry("alpha")]));
    browser.close_column(1);
    assert!(!browser.staging.borrow().contains_key(&2));
    assert!(!browser.sort_loads.borrow().contains_key(&1));
    assert!(browser.sort_awaiting_fill.borrow().is_empty());

    // 3. Native staging publishes sorted once, reconciles live deltas, retries incomplete metadata, and streams 700 rows.
    let (browser, events, source) = scripted_browser(ScriptedSource::manual(vec![], vec![]));
    browser.navigate(loc("/fixture"));
    let (id, emit) = source.enumerate_calls.borrow()[0].clone();
    emit(batch_event(
        id,
        vec![
            batch_entry("gamma"),
            batch_entry("alpha"),
            batch_entry("beta"),
        ],
    ));
    browser.handle_directory_change(
        0,
        &loc("/fixture"),
        DirectoryChange::Remove(loc("/fixture/beta")),
    );
    browser.handle_directory_change(
        0,
        &loc("/fixture"),
        DirectoryChange::Upsert(batch_entry("delta")),
    );
    assert_eq!(replaced_count(&events), 0);
    emit(finish_event(id));
    assert_eq!(column_names(&browser, 0), ["alpha", "delta", "gamma"]);
    assert!(browser.staging.borrow().is_empty());

    let source = Rc::new(ScriptedSource::manual(vec![], vec![FillAnswer::Never]));
    let browser = Browser::with_preferences(
        source.clone(),
        ViewPreferences {
            sort_key: SortKey::Size,
            ..Default::default()
        },
    );
    browser.navigate(loc("/fixture"));
    let (id, emit) = source.enumerate_calls.borrow()[0].clone();
    emit(batch_event(
        id,
        vec![
            staged_entry("beta", EntryKind::File, MetadataValue::Known(1), 1),
            staged_entry("alpha", EntryKind::File, MetadataValue::Unknown, 1),
        ],
    ));
    emit(DirectoryEvent::MetadataIncomplete { request_id: id });
    emit(finish_event(id));
    assert_eq!(column_names(&browser, 0), ["alpha", "beta"]);
    assert!(
        browser.sort_awaiting_fill.borrow().contains_key(&0) && source.fill_calls.borrow()[0].full
    );

    let (browser, events, source) = scripted_browser(ScriptedSource::manual(vec![], vec![]));
    browser.navigate(loc("/fixture"));
    let (id, emit) = source.enumerate_calls.borrow()[0].clone();
    let rows: Vec<_> = (0..700)
        .rev()
        .map(|i| batch_entry(&format!("file-{i:03}")))
        .collect();
    emit(batch_event(id, rows));
    emit(finish_event(id));
    pump_until(|| has_ev!(events, BrowserEvent::LoadFinished { .. }));
    let names = column_names(&browser, 0);
    assert!(names.len() == 700 && names.windows(2).all(|w| w[0] <= w[1]));
    assert!(browser.staged_publishes.borrow().is_empty());

    // 4. Mid-load preference change re-sorts staged result; staged sort honors keys/directions/folders_first.
    let (browser, events, _) =
        scripted_browser(ScriptedSource::scripted(vec!["b.txt", "a.txt"], vec![]));
    browser.navigate(loc("/fixture"));
    let req_id = browser.state.borrow().request_id_for_depth(0).expect("ok");
    browser.sorting.borrow_mut().insert(
        0,
        SortingLoad {
            request_id: req_id,
            deltas: Vec::new(),
        },
    );
    let prefs = ViewPreferences {
        sort_key: SortKey::Size,
        ..Default::default()
    };
    browser.finish_staged_sort(
        sorting::SortTask {
            depth: 0,
            request_id: req_id,
            plan: sorting::SortPlan {
                ordering_preferences: prefs,
                staged_preferences: prefs,
                retry_metadata: false,
                completion: loading::LoadCompletion {
                    truncated: false,
                    can_trash: None,
                    can_delete: None,
                },
            },
        },
        vec![
            Arc::new(batch_entry("b.txt")),
            Arc::new(batch_entry("a.txt")),
        ],
    );
    assert_eq!(column_names(&browser, 0), ["a.txt", "b.txt"]);
    assert!(has_ev!(events, BrowserEvent::LoadFinished { .. }));

    for (key, dir, ff, exp) in [
        (
            SortKey::Size,
            SortDirection::Ascending,
            false,
            ["a.txt", "b.txt", "sub"],
        ),
        (
            SortKey::Modified,
            SortDirection::Descending,
            true,
            ["sub", "a.txt", "b.txt"],
        ),
    ] {
        let source = Rc::new(ScriptedSource::manual(vec![], vec![]));
        let browser = Browser::with_preferences(
            source.clone(),
            ViewPreferences {
                sort_key: key,
                sort_direction: dir,
                folders_first: ff,
                ..Default::default()
            },
        );
        browser.navigate(loc("/fixture"));
        let (id, emit) = source.enumerate_calls.borrow()[0].clone();
        emit(batch_event(
            id,
            vec![
                staged_entry("b.txt", EntryKind::File, MetadataValue::Known(20), 100),
                staged_entry("sub", EntryKind::Directory, MetadataValue::Unknown, 150),
                staged_entry("a.txt", EntryKind::File, MetadataValue::Known(10), 200),
            ],
        ));
        emit(finish_event(id));
        assert_eq!(column_names(&browser, 0), exp);
    }
}
