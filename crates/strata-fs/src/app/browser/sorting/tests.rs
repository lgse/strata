// SPDX-License-Identifier: MIT

use std::sync::Arc;

use super::*;
use crate::app::browser::{
    loading::LoadCompletion,
    sorting::{SortPlan, SortTask},
};

fn task(request_id: RequestId) -> SortTask {
    SortTask {
        depth: 0,
        request_id,
        plan: SortPlan {
            ordering_preferences: ViewPreferences::default(),
            staged_preferences: ViewPreferences::default(),
            retry_metadata: false,
            completion: LoadCompletion {
                truncated: true,
                can_trash: Some(false),
                can_delete: Some(true),
            },
        },
    }
}

fn install_sort(browser: &Browser, request_id: RequestId) {
    browser
        .state
        .borrow_mut()
        .navigate(loc("/fixture"), request_id);
    browser.sorting.borrow_mut().insert(
        0,
        SortingLoad {
            request_id,
            deltas: Vec::new(),
        },
    );
}

#[test]
fn staged_sort_worker_stale_filtering_failure_orphan_and_background_publish() {
    let _serial = lock_async();

    // Stale worker completion/failure preserves replacement and its monitor deltas.
    for failed in [false, true] {
        let (browser, events, _) = scripted_browser(ScriptedSource::manual(vec![], vec![]));
        install_sort(&browser, RequestId(2));
        let watched = loc("/fixture");
        browser.handle_directory_change(
            0,
            &watched,
            DirectoryChange::Remove(batch_entry("removed").location),
        );
        browser.handle_directory_change(0, &watched, DirectoryChange::Upsert(batch_entry("added")));
        browser
            .sorting
            .borrow_mut()
            .get_mut(&0)
            .expect("sorting")
            .deltas
            .push((
                loc("/elsewhere"),
                DirectoryChange::Upsert(batch_entry("foreign")),
            ));
        if failed {
            browser.fail_staged_sort(task(RequestId(1)));
        } else {
            browser.finish_staged_sort(task(RequestId(1)), vec![Arc::new(batch_entry("stale"))]);
        }
        // The stale worker publishes nothing: the monitor's removal notice is all there is.
        let removed = batch_entry("removed").location;
        assert!(matches!(
            events.borrow().as_slice(),
            [BrowserEvent::ExternalItemRemoved { location }] if *location == removed
        ));
        assert!(browser.column_snapshot(0).expect("ok").loading);
        browser.finish_staged_sort(
            task(RequestId(2)),
            vec![
                Arc::new(batch_entry("kept")),
                Arc::new(batch_entry("removed")),
            ],
        );
        assert_eq!(column_names(&browser, 0), ["added", "kept"]);
        let snap = browser.column_snapshot(0).expect("ok");
        assert!(!snap.loading && snap.truncated);
        assert_eq!(count_ev!(events, BrowserEvent::LoadFinished { .. }), 1);
        assert!(matches!(
            events.borrow().last(),
            Some(BrowserEvent::LoadFinished {
                truncated: true,
                ..
            })
        ));
    }

    // Double failure finishes once; removed column drops orphaned completion.
    let (browser, events, _) = scripted_browser(ScriptedSource::manual(vec![], vec![]));
    install_sort(&browser, RequestId(1));
    browser.fail_staged_sort(task(RequestId(1)));
    browser.fail_staged_sort(task(RequestId(1)));
    let snap = browser.column_snapshot(0).expect("ok");
    assert!(!snap.loading && snap.error.as_deref() == Some("Sorting the directory failed."));
    assert_eq!(count_ev!(events, BrowserEvent::LoadFailed { .. }), 1);

    let (browser, events, _) = scripted_browser(ScriptedSource::manual(vec![], vec![]));
    install_sort(&browser, RequestId(1));
    browser.state.borrow_mut().columns.clear();
    browser.finish_staged_sort(task(RequestId(1)), vec![Arc::new(batch_entry("orphan"))]);
    assert!(browser.column_snapshot(0).is_none() && events.borrow().is_empty());

    // Large reversed batch sorts in background and publishes sorted rows before LoadFinished.
    let (browser, events, source) = scripted_browser(ScriptedSource::manual(vec![], vec![]));
    browser.navigate(loc("/fixture"));
    let (id, emit) = source.enumerate_calls.borrow()[0].clone();
    let rows: Vec<_> = (0..2050)
        .rev()
        .map(|i| batch_entry(&format!("file-{i:04}")))
        .collect();
    emit(batch_event(id, rows));
    emit(finish_event(id));
    assert!(browser.column_snapshot(0).expect("ok").loading);
    pump_until(|| has_ev!(events, BrowserEvent::LoadFinished { .. }));
    let exp: Vec<_> = (0..2050).map(|i| format!("file-{i:04}")).collect();
    assert_eq!(column_names(&browser, 0), exp);
    assert!(matches!(
        events.borrow().last(),
        Some(BrowserEvent::LoadFinished { .. })
    ));
    assert!(!browser.column_snapshot(0).expect("ok").loading);
}
