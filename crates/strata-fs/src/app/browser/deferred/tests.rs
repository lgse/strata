// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn closing_column_allows_observer_parent_selection_and_keeps_only_parent_viewport_fill() {
    let _serial = lock_async();

    let (browser, events, source) = scripted_browser(ScriptedSource::scripted(
        vec!["alpha", "beta"],
        vec![FillAnswer::Never],
    ));
    browser.navigate(Location::local("/fixture"));
    browser.descend(0, Location::local("/fixture/sub"));
    browser.set_sort(1, SortKey::Size, SortDirection::Ascending);
    pump_until(|| !source.fill_calls.borrow().is_empty());
    let weak = Rc::downgrade(&browser);
    browser.observe(move |e| {
        if matches!(e, BrowserEvent::SortingFinished { depth: 1 }) {
            weak.upgrade().expect("ok").select(0, 1);
        }
    });
    browser.close_column(1);
    assert_eq!(finish_count(&events), 1);
    let (depth, pos, entry) = browser.focused_item().expect("ok");
    assert_eq!((depth, pos, entry.display_name.as_str()), (0, 1, "beta"));

    let (browser, _, source) = scripted_browser(ScriptedSource::scripted(
        vec!["alpha", "beta"],
        vec![FillAnswer::Never],
    ));
    browser.navigate(Location::local("/fixture"));
    browser.descend(0, Location::local("/fixture/sub"));
    browser.request_metadata_fill(0, 0, Location::local("/fixture/alpha"), false);
    browser.request_metadata_fill(1, 1, Location::local("/fixture/beta"), false);
    browser.close_column(1);
    pump_until(|| !source.fill_calls.borrow().is_empty());
    let calls = source.fill_calls.borrow();
    assert_eq!(calls.len(), 1);
    assert!(!calls[0].full && calls[0].entries == vec![Location::local("/fixture/alpha")]);
}
