// SPDX-License-Identifier: MIT

use std::cell::{Cell, RefCell};

use super::super::{PendingSort, SortFill, SortOrigin};
use super::*;
use crate::{
    model::{EntryKind, FileEntry, Location, MetadataValue, SortKey, ViewPreferences},
    services::{DirectoryEvent, DirectoryRequest, FileSource, LoadHandle, LocationValidationError},
    test_support::ASYNC_MAIN_CONTEXT_DEFAULT,
};

struct PendingSource;

impl FileSource for PendingSource {
    fn validate_location(&self, _: &Location) -> Result<(), LocationValidationError> {
        Ok(())
    }
    fn enumerate(&self, _: DirectoryRequest, _: Rc<dyn Fn(DirectoryEvent)>) -> LoadHandle {
        LoadHandle::new(|| {})
    }
}

struct Fixture {
    browser: Rc<Browser>,
    events: Rc<RefCell<Vec<BrowserEvent>>>,
}

impl Fixture {
    fn new(count: usize) -> Self {
        let browser = Browser::new(Rc::new(PendingSource));
        browser.navigate(Location::local("/fixture"));
        let request = browser
            .state
            .borrow()
            .request_id_for_depth(0)
            .expect("request");
        {
            let mut state = browser.state.borrow_mut();
            state.install_snapshot(request, (0..count).map(entry).collect());
            state.finish(request, false, None, None);
            if let Some(last) = count.checked_sub(1) {
                state.select(0, last);
            }
        }
        let events = Rc::new(RefCell::new(Vec::new()));
        let observed = events.clone();
        browser.observe(move |event| observed.borrow_mut().push(event.clone()));
        Self { browser, events }
    }

    fn plan(&self, terminal: PublishTerminal) -> PublicationPlan {
        let state = self.browser.state.borrow();
        PublicationPlan {
            request_id: state.request_id_for_depth(0).expect("request"),
            total: state.columns[0].entries.len(),
            focused: state.columns[0].selected,
            positions: state.selected_positions(0),
            take_focus: false,
            terminal,
        }
    }

    fn publish(&self) {
        self.browser.publish_staged(
            0,
            self.plan(PublishTerminal::SortingFinished {
                generation: None,
                background: false,
            }),
        );
    }

    fn wait_for_completion(&self) {
        pump_until(|| self.browser.staged_publishes.borrow().is_empty());
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.browser.clear_observer();
        self.browser.cancel_deferred_work();
    }
}

fn entry(index: usize) -> FileEntry {
    let name = format!("entry-{index:05}");
    FileEntry {
        location: Location::local(format!("/fixture/{name}")),
        native_name: name.clone().into(),
        display_name: name,
        thumbnail_path: None,
        kind: EntryKind::File,
        size: MetadataValue::Unknown,
        modified_unix_seconds: MetadataValue::Unknown,
        created_unix_seconds: MetadataValue::Unknown,
        mode: MetadataValue::Unknown,
        recent_unix_seconds: MetadataValue::Unknown,
        is_hidden: false,
        image_dimensions: MetadataValue::Unknown,
        child_count: MetadataValue::Unknown,
        duration_seconds: MetadataValue::Unknown,
        listable: MetadataValue::Unknown,
        recent_uri: None,
    }
}

fn pump_until(done: impl Fn() -> bool) {
    let context = glib::MainContext::default();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !done() {
        assert!(Instant::now() < deadline, "publication did not converge");
        context.iteration(false);
    }
}

/// Applies a sort through the metadata-fill path or the debounced one.
fn apply_sort(fixture: &Fixture, awaited: bool) {
    fixture.browser.pending_sorts.borrow_mut().insert(
        0,
        PendingSort {
            generation: 17,
            applied: false,
            requested: None,
            debounce: None,
        },
    );
    if awaited {
        fixture.browser.finish_awaited_sort(SortFill {
            media: None,
            generation: 17,
            depth: 0,
            origin: SortOrigin::Chosen,
            fill_request: RequestId(2),
            directory_request: RequestId(1),
            preferences: ViewPreferences::default(),
        });
    } else {
        let location = fixture.browser.location_at(0).expect("column location");
        fixture
            .browser
            .apply_debounced_sort(0, &location, 17, SortOrigin::Chosen, |_| {});
    }
}

fn assert_selection_then_sorting(events: &[BrowserEvent], focused: usize) {
    assert!(matches!(&events[events.len() - 2],
        BrowserEvent::SelectionSetChanged {
            depth: 0,
            selection: SelectionUpdate::Positions(positions),
            focused: actual,
            take_focus: false,
        } if *actual == focused && positions == &[focused]));
    assert!(matches!(
        events.last(),
        Some(BrowserEvent::SortingFinished { depth: 0 })
    ));
}

#[test]
fn chunks_are_bounded_by_budget_snapshot_and_current_model() {
    for (published, total, available, expected) in [
        (128, 5000, 5000, INITIAL_PUBLISH_CHUNK),
        (128, 400, 900, 272),
        (128, 900, 400, 272),
        (700, 700, 900, 0),
        (700, 900, 700, 0),
        (700, 900, 600, 0),
    ] {
        let staged = StagedPublish {
            published,
            chunk_size: INITIAL_PUBLISH_CHUNK,
            measured_chunks: 0,
            plan: PublicationPlan {
                request_id: RequestId(1),
                total,
                focused: None,
                positions: vec![],
                take_focus: false,
                terminal: PublishTerminal::SortingFinished {
                    generation: None,
                    background: false,
                },
            },
        };
        assert_eq!(staged.next_chunk(available), (published, expected));
    }
}

#[test]
fn inline_boundary_preserves_row_selection_and_terminal_order() {
    let _guard = ASYNC_MAIN_CONTEXT_DEFAULT.lock().expect("async test lock");
    for count in [0, STAGE_INLINE_LIMIT] {
        let fixture = Fixture::new(count);
        fixture.publish();
        let events = fixture.events.borrow();
        assert!(
            matches!(events.first(), Some(BrowserEvent::EntriesReplaced { depth: 0, count: actual }) if *actual == count)
        );
        assert_eq!(events.len(), if count == 0 { 2 } else { 3 });
        if count > 0 {
            assert_selection_then_sorting(&events, count - 1);
        }
        assert!(matches!(
            events.last(),
            Some(BrowserEvent::SortingFinished { depth: 0 })
        ));
        assert!(fixture.browser.staged_publishes.borrow().is_empty());
        assert!(fixture.browser.publish_timer.borrow().is_none());
    }
}

#[test]
fn staged_boundary_defers_selection_and_completion_until_tails() {
    let _guard = ASYNC_MAIN_CONTEXT_DEFAULT.lock().expect("async test lock");
    let fixture = Fixture::new(STAGE_INLINE_LIMIT + 1);
    fixture.publish();
    assert!(matches!(
        fixture.events.borrow().as_slice(),
        [BrowserEvent::EntriesReplaced {
            depth: 0,
            count: FIRST_PUBLISH_COUNT
        }]
    ));
    assert!(fixture.browser.publish_timer.borrow().is_some());
    fixture.wait_for_completion();
    let events = fixture.events.borrow();
    let published = events
        .iter()
        .filter_map(|event| match event {
            BrowserEvent::EntriesPublished { count, .. } => Some(*count),
            _ => None,
        })
        .sum::<usize>();
    assert_eq!(published, STAGE_INLINE_LIMIT + 1 - FIRST_PUBLISH_COUNT);
    assert_selection_then_sorting(&events, STAGE_INLINE_LIMIT);
    assert!(fixture.browser.publish_timer.borrow().is_none());
}

#[test]
fn slow_observers_yield_between_chunks_without_early_completion() {
    let _guard = ASYNC_MAIN_CONTEXT_DEFAULT.lock().expect("async test lock");
    let total = FIRST_PUBLISH_COUNT + INITIAL_PUBLISH_CHUNK * 4;
    let fixture = Fixture::new(total);
    let delayed = Rc::new(Cell::new(false));
    let observed = delayed.clone();
    fixture.browser.observe(move |event| {
        if matches!(event, BrowserEvent::EntriesPublished { .. }) {
            observed.set(true);
            // Simulate a costly subscriber, rather than waiting for asynchronous state.
            std::thread::sleep(PUBLISH_CHUNK_BUDGET + Duration::from_millis(1));
        }
    });
    fixture.publish();
    pump_until(|| delayed.get());
    assert_eq!(fixture.events.borrow().len(), 2);
    assert_eq!(
        fixture.browser.staged_publishes.borrow()[&0].published,
        FIRST_PUBLISH_COUNT + INITIAL_PUBLISH_CHUNK
    );
    assert!(fixture.browser.publish_timer.borrow().is_some());
    fixture.wait_for_completion();
    let events = fixture.events.borrow();
    let chunks: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            BrowserEvent::EntriesPublished {
                position, count, ..
            } => Some((*position, *count)),
            _ => None,
        })
        .collect();
    assert_eq!(
        chunks.first(),
        Some(&(FIRST_PUBLISH_COUNT, INITIAL_PUBLISH_CHUNK))
    );
    assert!(chunks.len() > 3, "slow publication must yield: {chunks:?}");
    assert!(
        chunks[2].1 < chunks[1].1,
        "slow subscribers must shrink later batches: {chunks:?}"
    );
    assert_eq!(
        chunks.iter().map(|(_, count)| count).sum::<usize>(),
        total - FIRST_PUBLISH_COUNT
    );
    assert_selection_then_sorting(&events, total - 1);
}

#[test]
fn draining_uses_current_rows_and_completes_only_once() {
    let _guard = ASYNC_MAIN_CONTEXT_DEFAULT.lock().expect("async test lock");
    let fixture = Fixture::new(700);
    fixture.browser.publish_staged(
        0,
        fixture.plan(PublishTerminal::LoadFinished {
            truncated: true,
            retry_metadata: false,
        }),
    );
    fixture.browser.state.borrow_mut().columns[0]
        .entries
        .extend((700..703).map(entry));
    fixture.events.borrow_mut().clear();
    fixture.browser.drain_publish(0);
    {
        let events = fixture.events.borrow();
        assert_eq!(events.len(), 3);
        assert!(matches!(
            events[0],
            BrowserEvent::EntriesPublished {
                depth: 0,
                position: 128,
                count: 575
            }
        ));
        assert!(matches!(&events[1], BrowserEvent::SelectionSetChanged {
            focused: 699,
            selection: SelectionUpdate::Positions(positions),
            take_focus: false,
            ..
        } if positions == &[699]));
        assert!(matches!(
            events[2],
            BrowserEvent::LoadFinished {
                depth: 0,
                truncated: true
            }
        ));
    }
    fixture.browser.drain_publish(0);
    pump_until(|| fixture.browser.publish_timer.borrow().is_none());
    assert_eq!(fixture.events.borrow().len(), 3);
}

#[test]
fn stale_request_discards_queued_rows_and_terminal() {
    let _guard = ASYNC_MAIN_CONTEXT_DEFAULT.lock().expect("async test lock");
    let fixture = Fixture::new(700);
    fixture.publish();
    fixture.events.borrow_mut().clear();
    fixture
        .browser
        .state
        .borrow_mut()
        .navigate(Location::local("/replacement"), RequestId(99));
    fixture.wait_for_completion();
    assert!(fixture.events.borrow().is_empty());
    assert!(fixture.browser.publish_timer.borrow().is_none());
    assert!(fixture.browser.state.borrow().columns[0].entries.is_empty());
}

#[test]
fn metadata_retry_starts_only_after_load_completion() {
    let _guard = ASYNC_MAIN_CONTEXT_DEFAULT.lock().expect("async test lock");
    for count in [1, 700] {
        for retry_metadata in [false, true] {
            let fixture = Fixture::new(count);
            fixture.browser.state.borrow_mut().apply_sort_preferences(
                0,
                ViewPreferences {
                    sort_key: SortKey::Size,
                    ..ViewPreferences::default()
                },
            );
            fixture.browser.publish_staged(
                0,
                fixture.plan(PublishTerminal::LoadFinished {
                    truncated: false,
                    retry_metadata,
                }),
            );
            fixture.wait_for_completion();
            let events = fixture.events.borrow();
            let finished = events
                .iter()
                .position(|event| matches!(event, BrowserEvent::LoadFinished { .. }))
                .expect("load completion");
            let retry = events
                .iter()
                .position(|event| matches!(event, BrowserEvent::SortingStarted { .. }));
            assert_eq!(retry.is_some(), retry_metadata);
            assert!(retry.is_none_or(|position| position > finished));
        }
    }
}

#[test]
fn sort_paths_capture_selection_before_preference_observers() {
    let _guard = ASYNC_MAIN_CONTEXT_DEFAULT.lock().expect("async test lock");
    for awaited in [false, true] {
        let fixture = Fixture::new(700);
        let weak = Rc::downgrade(&fixture.browser);
        fixture.browser.observe_preferences(move |_| {
            weak.upgrade()
                .expect("browser")
                .state
                .borrow_mut()
                .select(0, 0);
        });
        apply_sort(&fixture, awaited);
        assert_eq!(fixture.browser.state.borrow().columns[0].selected, Some(0));
        {
            let staged = fixture.browser.staged_publishes.borrow();
            assert_eq!(staged[&0].plan.focused, Some(699));
            assert_eq!(staged[&0].plan.positions, vec![699]);
            assert_eq!(staged[&0].plan.total, 700);
        }
        fixture.wait_for_completion();
        assert_selection_then_sorting(&fixture.events.borrow(), 699);
    }
}

#[test]
fn a_sort_left_while_publishing_finishes_once_and_never_after_its_rows_are_out() {
    let _guard = ASYNC_MAIN_CONTEXT_DEFAULT.lock().expect("async test lock");
    type Leave = fn(&Rc<Browser>);
    let leaves: [(&str, Leave); 3] = [
        ("cancel", |browser| browser.cancel_publish(0)),
        ("truncate", |browser| browser.truncate_deferred_from(0)),
        ("replace", |browser| browser.cancel_deferred_work()),
    ];
    for awaited in [false, true] {
        for (route, leave) in leaves {
            for published in [false, true] {
                let fixture = Fixture::new(700);
                apply_sort(&fixture, awaited);
                assert!(fixture.browser.publishing_sort(0));
                if published {
                    fixture.wait_for_completion();
                }
                leave(&fixture.browser);
                leave(&fixture.browser);
                let finished = fixture
                    .events
                    .borrow()
                    .iter()
                    .filter(|event| matches!(event, BrowserEvent::SortingFinished { depth: 0 }))
                    .count();
                assert_eq!(
                    finished, 1,
                    "awaited: {awaited}, {route}, published: {published}"
                );
            }
        }
    }
}

#[test]
fn cancelling_last_publication_removes_the_idle_source() {
    let _guard = ASYNC_MAIN_CONTEXT_DEFAULT.lock().expect("async test lock");
    let fixture = Fixture::new(700);
    fixture.publish();
    fixture.events.borrow_mut().clear();
    fixture.browser.cancel_publish(0);
    fixture.browser.cancel_publish(0);
    assert!(fixture.browser.staged_publishes.borrow().is_empty());
    assert!(fixture.browser.publish_timer.borrow().is_none());
    assert!(fixture.events.borrow().is_empty());
}

#[test]
fn tail_observer_can_cancel_publication_without_borrowing_or_completion() {
    let _guard = ASYNC_MAIN_CONTEXT_DEFAULT.lock().expect("async test lock");
    let fixture = Fixture::new(5000);
    let weak = Rc::downgrade(&fixture.browser);
    fixture.browser.observe(move |event| {
        if matches!(event, BrowserEvent::EntriesPublished { .. }) {
            let browser = weak.upgrade().expect("browser");
            assert_eq!(browser.state.borrow_mut().columns.len(), 1);
            browser.cancel_publish(0);
        }
    });
    fixture.publish();
    fixture.wait_for_completion();
    assert!(matches!(
        fixture.events.borrow().as_slice(),
        [
            BrowserEvent::EntriesReplaced { .. },
            BrowserEvent::EntriesPublished { .. }
        ]
    ));
    assert!(fixture.browser.publish_timer.borrow().is_none());
}

#[test]
fn configured_large_tail_chunks_publish_remainder_in_one_tail() {
    let _guard = ASYNC_MAIN_CONTEXT_DEFAULT.lock().expect("async test lock");
    let total = 10_000;
    let fixture = Fixture::new(total);
    fixture.browser.set_publication_chunks(131_072, 131_072);
    fixture.publish();
    assert!(matches!(
        fixture.events.borrow().as_slice(),
        [BrowserEvent::EntriesReplaced {
            depth: 0,
            count: FIRST_PUBLISH_COUNT
        }]
    ));
    fixture.wait_for_completion();
    let events = fixture.events.borrow();
    let tail_chunks: Vec<(usize, usize)> = events
        .iter()
        .filter_map(|event| match event {
            BrowserEvent::EntriesPublished {
                position, count, ..
            } => Some((*position, *count)),
            _ => None,
        })
        .collect();
    assert_eq!(
        tail_chunks,
        vec![(FIRST_PUBLISH_COUNT, total - FIRST_PUBLISH_COUNT)]
    );
    assert_selection_then_sorting(&events, total - 1);
}

#[test]
fn background_load_flag_distinguishes_loads_and_restores_from_explicit_selection() {
    let _guard = ASYNC_MAIN_CONTEXT_DEFAULT.lock().expect("async test lock");
    let fixture = Fixture::new(4);
    let observed = Rc::new(RefCell::new(Vec::new()));
    let seen = observed.clone();
    let weak = Rc::downgrade(&fixture.browser);
    fixture.browser.observe(move |event| {
        let browser = weak.upgrade().expect("live browser");
        if matches!(
            event,
            BrowserEvent::SelectionSetChanged { .. } | BrowserEvent::SelectionSynced { .. }
        ) {
            seen.borrow_mut()
                .push(browser.focus_follows_background_load());
        }
    });

    // Directory load / reload publication without reveal flags background load.
    fixture.browser.publish_staged(
        0,
        fixture.plan(PublishTerminal::LoadFinished {
            truncated: false,
            retry_metadata: false,
        }),
    );
    // Explicit reveal load (take_focus: true) does not flag background load.
    let mut reveal = fixture.plan(PublishTerminal::LoadFinished {
        truncated: false,
        retry_metadata: false,
    });
    reveal.take_focus = true;
    fixture.browser.publish_staged(0, reveal);
    // Background metadata sort flags background load; user-chosen sort does not.
    fixture.browser.publish_staged(
        0,
        fixture.plan(PublishTerminal::SortingFinished {
            generation: None,
            background: true,
        }),
    );
    fixture.browser.publish_staged(
        0,
        fixture.plan(PublishTerminal::SortingFinished {
            generation: None,
            background: false,
        }),
    );
    // Restored selection sync flags background load; direct selection sync does not.
    fixture.browser.restore_selection(0, &[1], Some(1));
    fixture.browser.set_selection(0, &[2], Some(2));

    assert_eq!(
        *observed.borrow(),
        vec![true, false, true, false, true, false]
    );
    assert!(!fixture.browser.focus_follows_background_load());
}
