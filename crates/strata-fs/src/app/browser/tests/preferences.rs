// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn initial_sorting_hidden_propagation_and_stale_sort_guard() {
    let browser = Browser::with_preferences(
        Rc::new(RestoredSortingSource),
        ViewPreferences {
            sort_key: SortKey::Size,
            sort_direction: SortDirection::Descending,
            ..Default::default()
        },
    );
    browser.navigate(loc("/fixture"));
    assert_eq!(column_names(&browser, 0), ["large", "small"]);
    assert_eq!(
        browser.column_preferences(0).expect("ok").sort_key,
        SortKey::Size
    );

    // Toggling show_hidden re-filters without re-enumerating, and new columns inherit it.
    let count = Rc::new(Cell::new(0));
    let browser = Browser::new(Rc::new(RecordingFileSource {
        request_count: count.clone(),
    }));
    let obs_pref = Rc::new(Cell::new(None));
    let obs = obs_pref.clone();
    browser.observe_preferences(move |p| obs.set(Some(p)));
    browser.navigate(loc("/fixture"));
    browser.toggle_hidden();
    assert_eq!(count.get(), 1);
    assert!(obs_pref.get().is_some_and(|p| p.show_hidden));
    browser.descend(0, loc("/fixture/child"));
    assert_eq!(
        browser.column_preferences(1).map(|p| p.show_hidden),
        Some(true)
    );

    // Delayed awaited sort cannot overwrite a newer show_hidden preference.
    let browser = Browser::new(Rc::new(FakeFileSource));
    browser
        .state
        .borrow_mut()
        .navigate(loc("/fixture"), RequestId(1));
    let pending = browser.preferences();
    browser.pending_sorts.borrow_mut().insert(
        0,
        PendingSort {
            generation: 1,
            applied: false,
            requested: None,
            debounce: None,
        },
    );
    browser.apply_default_preferences(ViewPreferences {
        show_hidden: true,
        ..pending
    });
    browser.finish_awaited_sort(SortFill {
        media: None,
        generation: 1,
        depth: 0,
        origin: SortOrigin::Chosen,
        fill_request: RequestId(2),
        directory_request: RequestId(1),
        preferences: pending,
    });
    assert!(
        browser.preferences().show_hidden && browser.column_preferences(0).expect("ok").show_hidden
    );
}
