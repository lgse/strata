// SPDX-License-Identifier: MIT

use super::*;

fn dur(name: &str, secs: u64) -> MetadataUpdate {
    MetadataUpdate {
        duration_seconds: MetadataValue::Known(secs),
        ..meta_update(loc(&format!("/fixture/{name}")))
    }
}

fn dims(name: &str, size: (u32, u32)) -> MetadataUpdate {
    MetadataUpdate {
        image_dimensions: MetadataValue::Known(size),
        ..meta_update(loc(&format!("/fixture/{name}")))
    }
}

fn sized(name: &str, bytes: u64) -> MetadataUpdate {
    MetadataUpdate {
        size: MetadataValue::Known(bytes),
        modified_unix_seconds: MetadataValue::Known(7),
        ..meta_update(loc(&format!("/fixture/{name}")))
    }
}

fn sort_events(events: &RefCell<Vec<BrowserEvent>>, depth: usize) -> (usize, usize) {
    (
        count_ev!(events, BrowserEvent::SortingStarted { depth: d } if *d == depth),
        count_ev!(events, BrowserEvent::SortingFinished { depth: d } if *d == depth),
    )
}

fn complete_fill(source: &ScriptedSource, idx: usize, updates: Vec<MetadataUpdate>) {
    let (id, emit) = {
        let c = &source.fill_calls.borrow()[idx];
        (c.id, c.emit.clone())
    };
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
fn multi_column_media_fills_supersession_truncation_and_publishing_resort_balance() {
    let _serial = lock_async();

    // 1. Sorting another column preserves in-flight Duration/Dimensions sort.
    for (key, files, u0, u1) in [
        (
            SortKey::Duration,
            ["a-long.mp4", "z-short.wav"],
            dur("a-long.mp4", 120),
            dur("z-short.wav", 30),
        ),
        (
            SortKey::Dimensions,
            ["a-large.png", "z-small.jpg"],
            dims("a-large.png", (1920, 1080)),
            dims("z-small.jpg", (640, 480)),
        ),
    ] {
        let (browser, events, source) = scripted_browser(ScriptedSource::scripted(
            files.to_vec(),
            vec![FillAnswer::Never],
        ));
        browser.navigate(loc("/fixture"));
        browser.descend(0, loc("/fixture/child"));
        browser.set_sort(0, key, SortDirection::Ascending);
        pump_until(|| source.fill_calls.borrow().len() == 1);
        browser.set_sort(1, SortKey::Name, SortDirection::Descending);
        pump_until(|| sort_events(&events, 1) == (1, 1));
        assert_eq!(column_names(&browser, 1), [files[1], files[0]]);
        assert_eq!(sort_events(&events, 0), (1, 0));
        complete_fill(&source, 0, vec![u0, u1]);
        pump_until(|| sort_events(&events, 0) == (1, 1));
        assert_eq!(column_names(&browser, 0), [files[1], files[0]]);
    }

    // 2. Re-sorting same column mid-fill supersedes prior media sort.
    let (browser, events, source) = scripted_browser(ScriptedSource::scripted(
        vec!["a-long.mp4", "z-short.wav"],
        vec![FillAnswer::Never],
    ));
    browser.navigate(loc("/fixture"));
    browser.set_sort(0, SortKey::Duration, SortDirection::Ascending);
    pump_until(|| source.fill_calls.borrow().len() == 1);
    browser.set_sort(0, SortKey::Name, SortDirection::Descending);
    assert!(!browser.sort_awaiting_fill.borrow().contains_key(&0));
    pump_until(|| sort_events(&events, 0) == (2, 2));
    complete_fill(
        &source,
        0,
        vec![dur("a-long.mp4", 120), dur("z-short.wav", 30)],
    );
    assert_eq!(
        browser.column_preferences(0).map(|p| p.sort()),
        Some((SortKey::Name, SortDirection::Descending))
    );

    // 3. Concurrent fills complete independently; closing column 1 cancels only column 1.
    for close_col1 in [false, true] {
        let (browser, events, source) = scripted_browser(ScriptedSource::scripted(
            vec!["a-long.mp4", "z-short.wav"],
            vec![FillAnswer::Never; 2],
        ));
        browser.navigate(loc("/fixture"));
        browser.descend(0, loc("/fixture/child"));
        browser.set_sort(0, SortKey::Duration, SortDirection::Ascending);
        pump_until(|| source.fill_calls.borrow().len() == 1);
        browser.set_sort(1, SortKey::Size, SortDirection::Ascending);
        pump_until(|| source.fill_calls.borrow().len() == 2);
        if close_col1 {
            browser.close_column(1);
            assert_eq!(sort_events(&events, 1), (1, 1));
            assert!(browser.sort_awaiting_fill.borrow().contains_key(&0));
        }
        complete_fill(
            &source,
            1,
            vec![sized("a-long.mp4", 500), sized("z-short.wav", 100)],
        );
        if !close_col1 {
            pump_until(|| sort_events(&events, 1) == (1, 1));
            assert_eq!(column_names(&browser, 1), ["z-short.wav", "a-long.mp4"]);
        }
        complete_fill(
            &source,
            0,
            vec![dur("a-long.mp4", 120), dur("z-short.wav", 30)],
        );
        pump_until(|| sort_events(&events, 0) == (1, 1));
        assert_eq!(column_names(&browser, 0), ["z-short.wav", "a-long.mp4"]);
        assert!(
            browser.sort_awaiting_fill.borrow().is_empty()
                && browser.pending_sorts.borrow().is_empty()
        );
    }

    // 4. Re-sorting or cancelling a publishing 700-row column balances SortingStarted/SortingFinished.
    let folder = loc("/fixture");
    type Step = fn(&Rc<Browser>);
    let routes: [(&str, Step); 3] = [
        ("finish", |b| {
            pump_until(|| b.staged_publishes.borrow().is_empty())
        }),
        ("refresh", |b| b.refresh_column(0)),
        ("truncate", |b| b.truncate_deferred_from(0)),
    ];
    for (route, finish) in routes {
        let (browser, events, source) = scripted_browser(ScriptedSource::manual(vec![], vec![]));
        browser.navigate(folder.clone());
        let (id, emit) = source.enumerate_calls.borrow()[0].clone();
        let rows: Vec<_> = (0..700)
            .map(|i| batch_entry(&format!("entry-{i:03}")))
            .collect();
        emit(batch_event(id, rows));
        emit(finish_event(id));
        pump_until(|| browser.staged_publishes.borrow().is_empty());
        events.borrow_mut().clear();

        let g1 = browser.begin_sort(0);
        browser.apply_debounced_sort(0, &folder, g1, SortOrigin::Chosen, |p| {
            p.sort_direction = SortDirection::Descending
        });
        assert!(browser.publishing_sort(0));
        if route == "truncate" {
            browser.set_sort(0, SortKey::Type, SortDirection::Ascending);
            assert_eq!(sort_events(&events, 0), (2, 0));
        } else {
            let g2 = browser.begin_sort(0);
            browser.apply_debounced_sort(0, &folder, g2, SortOrigin::Chosen, |p| {
                p.sort_key = SortKey::Type
            });
            assert_eq!(sort_events(&events, 0), (2, 1));
        }
        finish(&browser);
        assert_eq!(sort_events(&events, 0), (2, 2), "{route}");
        assert!(!browser.column_sort_in_flight(0) && browser.pending_sorts.borrow().is_empty());
    }
}
