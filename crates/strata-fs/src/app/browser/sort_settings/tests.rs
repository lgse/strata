// SPDX-License-Identifier: MIT

use super::*;

#[derive(Clone, Copy)]
struct MediaCase {
    key: SortKey,
    files: [&'static str; 2],
    first_metadata: fn(&str) -> MetadataUpdate,
    second_metadata: fn(&str) -> MetadataUpdate,
}

fn blank_update(name: &str) -> MetadataUpdate {
    MetadataUpdate {
        location: Location::local(format!("/fixture/{name}")),
        size: MetadataValue::Unknown,
        modified_unix_seconds: MetadataValue::Unknown,
        created_unix_seconds: MetadataValue::Unknown,
        mode: MetadataValue::Unknown,
        image_dimensions: MetadataValue::Unknown,
        child_count: MetadataValue::Unknown,
        duration_seconds: MetadataValue::Unknown,
        listable: MetadataValue::Unknown,
    }
}

fn long_duration(name: &str) -> MetadataUpdate {
    MetadataUpdate {
        duration_seconds: MetadataValue::Known(120),
        ..blank_update(name)
    }
}

fn short_duration(name: &str) -> MetadataUpdate {
    MetadataUpdate {
        duration_seconds: MetadataValue::Known(30),
        ..blank_update(name)
    }
}

fn large_dimensions(name: &str) -> MetadataUpdate {
    MetadataUpdate {
        image_dimensions: MetadataValue::Known((1920, 1080)),
        ..blank_update(name)
    }
}

fn small_dimensions(name: &str) -> MetadataUpdate {
    MetadataUpdate {
        image_dimensions: MetadataValue::Known((640, 480)),
        ..blank_update(name)
    }
}

fn size_update(name: &str, size: u64) -> MetadataUpdate {
    MetadataUpdate {
        size: MetadataValue::Known(size),
        modified_unix_seconds: MetadataValue::Known(7),
        ..blank_update(name)
    }
}

const MEDIA_CASES: [MediaCase; 2] = [
    MediaCase {
        key: SortKey::Duration,
        files: ["a-long.mp4", "z-short.wav"],
        first_metadata: long_duration,
        second_metadata: short_duration,
    },
    MediaCase {
        key: SortKey::Dimensions,
        files: ["a-large.png", "z-small.jpg"],
        first_metadata: large_dimensions,
        second_metadata: small_dimensions,
    },
];

fn depth_sort_events(events: &Rc<RefCell<Vec<BrowserEvent>>>, depth: usize) -> (usize, usize) {
    let events = events.borrow();
    let started = events
        .iter()
        .filter(|event| matches!(event, BrowserEvent::SortingStarted { depth: d } if *d == depth))
        .count();
    let finished = events
        .iter()
        .filter(|event| matches!(event, BrowserEvent::SortingFinished { depth: d } if *d == depth))
        .count();
    (started, finished)
}

fn call_handle(source: &ScriptedSource, index: usize) -> (RequestId, DirectoryEmit) {
    let calls = source.fill_calls.borrow();
    let call = &calls[index];
    (call.id, call.emit.clone())
}

fn complete_fill(id: RequestId, emit: &DirectoryEmit, updates: Vec<MetadataUpdate>) {
    emit(DirectoryEvent::MetadataFilled {
        request_id: id,
        updates,
    });
    emit(DirectoryEvent::MetadataFinished {
        request_id: id,
        outcome: MetadataOutcome::Complete,
    });
}

#[test]
fn sorting_another_column_preserves_in_flight_media_sort() {
    let _serial = crate::test_support::ASYNC_MAIN_CONTEXT_DEFAULT
        .lock()
        .expect("the async test lock should not be poisoned");
    for case in MEDIA_CASES {
        let (browser, events, source) = scripted_browser(ScriptedSource::scripted(
            case.files.to_vec(),
            vec![FillAnswer::Never],
        ));
        browser.navigate(Location::local("/fixture"));
        browser.descend(0, Location::local("/fixture/child"));

        browser.set_sort(0, case.key, SortDirection::Ascending);
        pump_until(|| source.fill_calls.borrow().len() == 1);
        let (fill_id, fill_emit) = call_handle(&source, 0);

        // Sorting column 1 mid-fill must not cancel or clobber column 0's media sort.
        browser.set_sort(1, SortKey::Name, SortDirection::Descending);
        pump_until(|| depth_sort_events(&events, 1) == (1, 1));

        assert_eq!(column_names(&browser, 1), [case.files[1], case.files[0]]);
        assert_eq!(depth_sort_events(&events, 0), (1, 0));
        assert!(browser.sort_awaiting_fill.borrow().contains_key(&0));
        assert_eq!(
            browser
                .requested_column_preferences(0)
                .map(|prefs| prefs.sort_key),
            Some(case.key)
        );

        complete_fill(
            fill_id,
            &fill_emit,
            vec![
                (case.first_metadata)(case.files[0]),
                (case.second_metadata)(case.files[1]),
            ],
        );
        pump_until(|| depth_sort_events(&events, 0) == (1, 1));

        assert_eq!(column_names(&browser, 0), [case.files[1], case.files[0]]);
        assert_eq!(column_names(&browser, 1), [case.files[1], case.files[0]]);
        assert_eq!(
            browser.column_preferences(0).map(|prefs| prefs.sort_key),
            Some(case.key)
        );
        assert_eq!(depth_sort_events(&events, 1), (1, 1));
    }
}

#[test]
fn concurrent_metadata_fills_in_separate_columns_complete_independently() {
    let _serial = crate::test_support::ASYNC_MAIN_CONTEXT_DEFAULT
        .lock()
        .expect("the async test lock should not be poisoned");
    let (browser, events, source) = scripted_browser(ScriptedSource::scripted(
        vec!["a-long.mp4", "z-short.wav"],
        vec![FillAnswer::Never, FillAnswer::Never],
    ));
    browser.navigate(Location::local("/fixture"));
    browser.descend(0, Location::local("/fixture/child"));

    browser.set_sort(0, SortKey::Duration, SortDirection::Ascending);
    pump_until(|| source.fill_calls.borrow().len() == 1);
    browser.set_sort(1, SortKey::Size, SortDirection::Ascending);
    pump_until(|| source.fill_calls.borrow().len() == 2);

    assert!(browser.sort_awaiting_fill.borrow().contains_key(&0));
    assert!(browser.sort_awaiting_fill.borrow().contains_key(&1));
    assert_eq!(depth_sort_events(&events, 0), (1, 0));
    assert_eq!(depth_sort_events(&events, 1), (1, 0));

    let (col0_id, col0_emit) = call_handle(&source, 0);
    let (col1_id, col1_emit) = call_handle(&source, 1);

    complete_fill(
        col1_id,
        &col1_emit,
        vec![
            size_update("a-long.mp4", 500),
            size_update("z-short.wav", 100),
        ],
    );
    pump_until(|| depth_sort_events(&events, 1) == (1, 1));
    assert_eq!(column_names(&browser, 1), ["z-short.wav", "a-long.mp4"]);
    assert_eq!(depth_sort_events(&events, 0), (1, 0));
    assert!(browser.sort_awaiting_fill.borrow().contains_key(&0));

    complete_fill(
        col0_id,
        &col0_emit,
        vec![long_duration("a-long.mp4"), short_duration("z-short.wav")],
    );
    pump_until(|| depth_sort_events(&events, 0) == (1, 1));
    assert_eq!(column_names(&browser, 0), ["z-short.wav", "a-long.mp4"]);
    assert!(browser.sort_awaiting_fill.borrow().is_empty());
    assert!(browser.pending_sorts.borrow().is_empty());
}

#[test]
fn re_sorting_same_column_mid_fill_supersedes_prior_media_sort() {
    let _serial = crate::test_support::ASYNC_MAIN_CONTEXT_DEFAULT
        .lock()
        .expect("the async test lock should not be poisoned");
    for case in MEDIA_CASES {
        let (browser, events, source) = scripted_browser(ScriptedSource::scripted(
            case.files.to_vec(),
            vec![FillAnswer::Never],
        ));
        browser.navigate(Location::local("/fixture"));

        browser.set_sort(0, case.key, SortDirection::Ascending);
        pump_until(|| source.fill_calls.borrow().len() == 1);
        let (stale_id, stale_emit) = call_handle(&source, 0);

        browser.set_sort(0, SortKey::Name, SortDirection::Descending);
        assert!(!browser.sort_awaiting_fill.borrow().contains_key(&0));
        assert_eq!(depth_sort_events(&events, 0), (2, 1));

        pump_until(|| depth_sort_events(&events, 0) == (2, 2));
        assert_eq!(column_names(&browser, 0), [case.files[1], case.files[0]]);

        // A late arrival from the superseded media fill must not overwrite the new sort.
        complete_fill(
            stale_id,
            &stale_emit,
            vec![
                (case.first_metadata)(case.files[0]),
                (case.second_metadata)(case.files[1]),
            ],
        );
        assert_eq!(
            browser.column_preferences(0).map(|prefs| prefs.sort()),
            Some((SortKey::Name, SortDirection::Descending))
        );
        assert_eq!(depth_sort_events(&events, 0), (2, 2));
    }
}

#[test]
fn truncating_columns_cancels_only_closed_column_sorts() {
    let _serial = crate::test_support::ASYNC_MAIN_CONTEXT_DEFAULT
        .lock()
        .expect("the async test lock should not be poisoned");
    let (browser, events, source) = scripted_browser(ScriptedSource::scripted(
        vec!["a-long.mp4", "z-short.wav"],
        vec![FillAnswer::Never, FillAnswer::Never],
    ));
    browser.navigate(Location::local("/fixture"));
    browser.descend(0, Location::local("/fixture/child"));

    browser.set_sort(0, SortKey::Duration, SortDirection::Ascending);
    pump_until(|| source.fill_calls.borrow().len() == 1);
    browser.set_sort(1, SortKey::Size, SortDirection::Ascending);
    pump_until(|| source.fill_calls.borrow().len() == 2);

    let (col0_id, col0_emit) = call_handle(&source, 0);
    let (col1_id, col1_emit) = call_handle(&source, 1);

    browser.close_column(1);
    assert_eq!(depth_sort_events(&events, 1), (1, 1));
    assert_eq!(depth_sort_events(&events, 0), (1, 0));
    assert!(!browser.sort_awaiting_fill.borrow().contains_key(&1));
    assert!(!browser.pending_sorts.borrow().contains_key(&1));
    assert!(browser.sort_awaiting_fill.borrow().contains_key(&0));
    assert!(browser.pending_sorts.borrow().contains_key(&0));

    complete_fill(
        col1_id,
        &col1_emit,
        vec![
            size_update("a-long.mp4", 500),
            size_update("z-short.wav", 100),
        ],
    );
    assert_eq!(depth_sort_events(&events, 1), (1, 1));

    complete_fill(
        col0_id,
        &col0_emit,
        vec![long_duration("a-long.mp4"), short_duration("z-short.wav")],
    );
    pump_until(|| depth_sort_events(&events, 0) == (1, 1));
    assert_eq!(column_names(&browser, 0), ["z-short.wav", "a-long.mp4"]);
    assert!(browser.sort_awaiting_fill.borrow().is_empty());
    assert!(browser.pending_sorts.borrow().is_empty());
}

fn large_column_browser(
    count: usize,
) -> (
    Rc<Browser>,
    Rc<RefCell<Vec<BrowserEvent>>>,
    Rc<ScriptedSource>,
) {
    let (browser, events, source) = scripted_browser(ScriptedSource::manual(vec![], vec![]));
    browser.navigate(Location::local("/fixture"));
    let (request_id, emit) = source.enumerate_calls.borrow()[0].clone();
    emit(DirectoryEvent::Batch {
        request_id,
        entries: (0..count)
            .map(|index| batch_entry(&format!("entry-{index:03}")))
            .collect(),
    });
    emit(DirectoryEvent::Finished {
        request_id,
        truncated: false,
        can_trash: None,
        can_delete: None,
    });
    pump_until(|| browser.staged_publishes.borrow().is_empty());
    events.borrow_mut().clear();
    (browser, events, source)
}

#[test]
fn re_sorting_a_publishing_large_column_preserves_second_sort_and_balances_events() {
    let _serial = crate::test_support::ASYNC_MAIN_CONTEXT_DEFAULT
        .lock()
        .expect("the async test lock should not be poisoned");
    type Finish = fn(&Rc<Browser>);
    let outcomes: [(&str, Finish); 4] = [
        ("finish", |browser| {
            pump_until(|| browser.staged_publishes.borrow().is_empty());
        }),
        ("refresh", |browser| browser.refresh_column(0)),
        ("truncate", |browser| browser.truncate_deferred_from(0)),
        ("replace", |browser| browser.cancel_deferred_work()),
    ];
    let folder = Location::local("/fixture");
    for (route, finish) in outcomes {
        let (browser, events, _source) = large_column_browser(700);
        let gen1 = browser.begin_sort(0);
        browser.apply_debounced_sort(0, &folder, gen1, SortOrigin::Chosen, |prefs| {
            prefs.sort_direction = SortDirection::Descending;
        });
        assert!(browser.publishing_sort(0), "{route}");
        assert!(browser.column_sort_in_flight(0), "{route}");
        assert_eq!(depth_sort_events(&events, 0), (1, 0), "{route}");

        // Applying a second sort drains the first staged publication and starts a second one.
        let gen2 = browser.begin_sort(0);
        browser.apply_debounced_sort(0, &folder, gen2, SortOrigin::Chosen, |prefs| {
            prefs.sort_key = SortKey::Type;
            prefs.sort_direction = SortDirection::Ascending;
        });
        assert_eq!(depth_sort_events(&events, 0), (2, 1), "{route}");
        assert!(browser.publishing_sort(0), "{route}");
        assert!(browser.column_sort_in_flight(0), "{route}");
        assert!(
            browser
                .pending_sorts
                .borrow()
                .get(&0)
                .is_some_and(|sort| sort.generation == gen2 && sort.applied),
            "draining sort 1 must not remove sort 2's pending entry ({route})"
        );

        finish(&browser);
        assert_eq!(depth_sort_events(&events, 0), (2, 2), "{route}");
        assert!(!browser.column_sort_in_flight(0), "{route}");
        assert!(browser.pending_sorts.borrow().is_empty(), "{route}");
        assert!(browser.staged_publishes.borrow().is_empty(), "{route}");
    }
}

#[test]
fn cancelling_a_publishing_large_column_with_a_queued_sort_balances_both_events() {
    let _serial = crate::test_support::ASYNC_MAIN_CONTEXT_DEFAULT
        .lock()
        .expect("the async test lock should not be poisoned");
    type Cancel = fn(&Rc<Browser>);
    let routes: [(&str, Cancel); 3] = [
        ("refresh", |browser| browser.refresh_column(0)),
        ("truncate", |browser| browser.truncate_deferred_from(0)),
        ("replace", |browser| browser.cancel_deferred_work()),
    ];
    let folder = Location::local("/fixture");
    for (route, cancel) in routes {
        let (browser, events, _source) = large_column_browser(700);
        let gen1 = browser.begin_sort(0);
        browser.apply_debounced_sort(0, &folder, gen1, SortOrigin::Chosen, |prefs| {
            prefs.sort_direction = SortDirection::Descending;
        });
        assert!(browser.publishing_sort(0), "{route}");

        // Queue a second debounced sort while the first is still publishing rows.
        browser.set_sort(0, SortKey::Type, SortDirection::Ascending);
        assert_eq!(depth_sort_events(&events, 0), (2, 0), "{route}");
        assert!(browser.publishing_sort(0), "{route}");
        assert!(browser.column_sort_in_flight(0), "{route}");

        cancel(&browser);
        assert_eq!(depth_sort_events(&events, 0), (2, 2), "{route}");
        assert!(!browser.column_sort_in_flight(0), "{route}");
        assert!(browser.pending_sorts.borrow().is_empty(), "{route}");
        assert!(browser.staged_publishes.borrow().is_empty(), "{route}");
    }
}
