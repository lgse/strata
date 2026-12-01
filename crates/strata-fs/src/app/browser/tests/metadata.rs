// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn size_sort_waits_for_its_metadata_pass() {
    let _serial = crate::test_support::ASYNC_MAIN_CONTEXT_DEFAULT
        .lock()
        .expect("the async test lock should not be poisoned");
    let browser = Browser::new(Rc::new(SortFillSource));
    let events = Rc::new(RefCell::new(Vec::new()));
    let waker: Rc<RefCell<Option<std::task::Waker>>> = Rc::new(RefCell::new(None));
    let observed = events.clone();
    let observed_waker = waker.clone();
    browser.observe(move |event| {
        let finished = matches!(event, BrowserEvent::SortingFinished { .. });
        observed.borrow_mut().push(event.clone());
        if finished && let Some(waker) = observed_waker.borrow_mut().take() {
            waker.wake();
        }
    });

    browser.navigate(Location::local("/fixture"));
    browser.set_sort(0, SortKey::Size, SortDirection::Ascending);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    glib::MainContext::default().block_on(std::future::poll_fn(|cx| {
        let done = events
            .borrow()
            .iter()
            .any(|event| matches!(event, BrowserEvent::SortingFinished { .. }));
        if done || std::time::Instant::now() >= deadline {
            std::task::Poll::Ready(())
        } else {
            *waker.borrow_mut() = Some(cx.waker().clone());
            std::task::Poll::Pending
        }
    }));

    let names: Vec<_> = browser.state.borrow().columns[0]
        .entries
        .iter()
        .map(|entry| entry.display_name.clone())
        .collect();
    assert_eq!(names, vec!["beta".to_owned(), "alpha".to_owned()]);
    assert!(
        events
            .borrow()
            .iter()
            .any(|event| { matches!(event, BrowserEvent::MetadataFilled { .. }) })
    );
    assert_eq!(
        events
            .borrow()
            .iter()
            .filter(|event| { matches!(event, BrowserEvent::SortingStarted { .. }) })
            .count(),
        1
    );
    assert_eq!(
        events
            .borrow()
            .iter()
            .filter(|event| { matches!(event, BrowserEvent::SortingFinished { .. }) })
            .count(),
        1
    );
}

#[test]
fn multi_chunk_fill_sorts_once_on_its_terminal() {
    let _serial = crate::test_support::ASYNC_MAIN_CONTEXT_DEFAULT
        .lock()
        .expect("the async test lock should not be poisoned");
    let (browser, events, _) = scripted_browser(ScriptedSource::scripted(
        vec!["alpha", "beta", "gamma"],
        vec![FillAnswer::Chunks(
            vec![vec![("alpha", 30)], vec![("beta", 10), ("gamma", 20)]],
            MetadataOutcome::Complete,
        )],
    ));
    browser.navigate(Location::local("/fixture"));
    browser.set_sort(0, SortKey::Size, SortDirection::Ascending);
    pump_until(|| finish_count(&events) == 1);

    assert_eq!(replaced_count(&events), 2);
    assert_eq!(start_count(&events), 1);
    assert_eq!(
        column_names(&browser, 0),
        vec!["beta".to_owned(), "gamma".to_owned(), "alpha".to_owned()]
    );
}

#[test]
fn truncated_fill_preserves_the_prior_order() {
    let _serial = crate::test_support::ASYNC_MAIN_CONTEXT_DEFAULT
        .lock()
        .expect("the async test lock should not be poisoned");
    let (browser, events, _) = scripted_browser(ScriptedSource::scripted(
        vec!["alpha", "beta", "gamma"],
        vec![FillAnswer::Chunks(
            vec![vec![("alpha", 30)]],
            MetadataOutcome::Truncated,
        )],
    ));
    browser.navigate(Location::local("/fixture"));
    browser.set_sort(0, SortKey::Size, SortDirection::Ascending);
    pump_until(|| finish_count(&events) == 1);

    assert_eq!(replaced_count(&events), 1);
    assert_eq!(start_count(&events), 1);
    assert_eq!(
        column_names(&browser, 0),
        vec!["alpha".to_owned(), "beta".to_owned(), "gamma".to_owned()]
    );
}

#[test]
fn unsupported_fill_abandons_the_sort_in_order() {
    let _serial = crate::test_support::ASYNC_MAIN_CONTEXT_DEFAULT
        .lock()
        .expect("the async test lock should not be poisoned");
    let (browser, events, _) = scripted_browser(ScriptedSource::scripted(
        vec!["alpha", "beta"],
        vec![FillAnswer::TerminalOnly(MetadataOutcome::Unsupported)],
    ));
    browser.navigate(Location::local("/fixture"));
    browser.set_sort(0, SortKey::Size, SortDirection::Ascending);
    pump_until(|| finish_count(&events) == 1);

    assert_eq!(replaced_count(&events), 1);
    assert_eq!(start_count(&events), 1);
    assert_eq!(
        column_names(&browser, 0),
        vec!["alpha".to_owned(), "beta".to_owned()]
    );
}

#[test]
fn failed_fill_abandons_the_sort_in_order() {
    let _serial = crate::test_support::ASYNC_MAIN_CONTEXT_DEFAULT
        .lock()
        .expect("the async test lock should not be poisoned");
    let (browser, events, _) = scripted_browser(ScriptedSource::scripted(
        vec!["alpha", "beta"],
        vec![FillAnswer::Chunks(
            vec![vec![("alpha", 30), ("beta", 10)]],
            MetadataOutcome::Failed,
        )],
    ));
    browser.navigate(Location::local("/fixture"));
    browser.set_sort(0, SortKey::Size, SortDirection::Ascending);
    pump_until(|| finish_count(&events) == 1);

    assert_eq!(replaced_count(&events), 1);
    assert_eq!(start_count(&events), 1);
    assert_eq!(
        column_names(&browser, 0),
        vec!["alpha".to_owned(), "beta".to_owned()]
    );
}

#[test]
fn empty_fill_still_closes_the_sort() {
    let _serial = crate::test_support::ASYNC_MAIN_CONTEXT_DEFAULT
        .lock()
        .expect("the async test lock should not be poisoned");
    let (browser, events, _) = scripted_browser(ScriptedSource::scripted(
        vec!["alpha", "beta"],
        vec![FillAnswer::EmptyComplete],
    ));
    browser.navigate(Location::local("/fixture"));
    browser.set_sort(0, SortKey::Size, SortDirection::Ascending);
    pump_until(|| finish_count(&events) == 1);

    assert_eq!(start_count(&events), 1);
    assert_eq!(replaced_count(&events), 2);
}

#[test]
fn navigation_cancels_an_awaiting_sort_without_stale_commit() {
    let _serial = crate::test_support::ASYNC_MAIN_CONTEXT_DEFAULT
        .lock()
        .expect("the async test lock should not be poisoned");
    let (browser, events, source) = scripted_browser(ScriptedSource::scripted(
        vec!["alpha", "beta"],
        vec![FillAnswer::Never],
    ));
    browser.navigate(Location::local("/fixture"));
    let published = replaced_count(&events);
    assert_eq!(published, 1);
    browser.set_sort(0, SortKey::Size, SortDirection::Ascending);
    pump_until(|| !source.fill_calls.borrow().is_empty());
    assert_eq!(start_count(&events), 1);

    browser.navigate(Location::local("/elsewhere"));
    assert_eq!(finish_count(&events), 1);
    assert!(browser.sort_awaiting_fill.borrow().is_empty());
    assert!(browser.pending_sorts.borrow().is_empty());

    let old = source.fill_calls.borrow();
    let old_emit = old[0].emit.clone();
    let old_id = old[0].id;
    drop(old);
    old_emit(DirectoryEvent::MetadataFilled {
        request_id: old_id,
        updates: vec![MetadataUpdate {
            location: Location::local("/fixture/alpha"),
            size: MetadataValue::Known(1),
            modified_unix_seconds: MetadataValue::Known(7),
            created_unix_seconds: MetadataValue::Unknown,
            mode: MetadataValue::Unknown,
            image_dimensions: MetadataValue::Unknown,
            child_count: MetadataValue::Unknown,
            duration_seconds: MetadataValue::Unknown,
            listable: MetadataValue::Unknown,
        }],
    });
    old_emit(DirectoryEvent::MetadataFinished {
        request_id: old_id,
        outcome: MetadataOutcome::Complete,
    });
    assert_eq!(replaced_count(&events), published + 1);
    assert_eq!(finish_count(&events), 1);
    assert_eq!(
        column_names(&browser, 0),
        vec!["alpha".to_owned(), "beta".to_owned()]
    );
}

#[test]
fn reload_cancels_an_awaiting_sort_and_ignores_its_terminal() {
    let _serial = crate::test_support::ASYNC_MAIN_CONTEXT_DEFAULT
        .lock()
        .expect("the async test lock should not be poisoned");
    let (browser, events, source) = scripted_browser(ScriptedSource::scripted(
        vec!["alpha", "beta"],
        vec![FillAnswer::Never],
    ));
    browser.navigate(Location::local("/fixture"));
    let published = replaced_count(&events);
    assert_eq!(published, 1);
    browser.set_sort(0, SortKey::Size, SortDirection::Ascending);
    pump_until(|| !source.fill_calls.borrow().is_empty());

    browser.reload_active();
    assert_eq!(finish_count(&events), 1);
    assert!(browser.sort_awaiting_fill.borrow().is_empty());

    let old = source.fill_calls.borrow();
    let old_emit = old[0].emit.clone();
    let old_id = old[0].id;
    drop(old);
    old_emit(DirectoryEvent::MetadataFinished {
        request_id: old_id,
        outcome: MetadataOutcome::Complete,
    });
    assert_eq!(replaced_count(&events), published + 1);
    assert_eq!(finish_count(&events), 1);
}

#[test]
fn viewport_flush_never_disturbs_an_active_sort() {
    let _serial = crate::test_support::ASYNC_MAIN_CONTEXT_DEFAULT
        .lock()
        .expect("the async test lock should not be poisoned");
    let (browser, events, source) = scripted_browser(ScriptedSource::scripted(
        vec!["alpha", "beta"],
        vec![FillAnswer::Never, FillAnswer::Never],
    ));
    browser.navigate(Location::local("/fixture"));
    browser.metadata_pending.borrow_mut().insert(
        0,
        vec![
            ViewportTarget {
                position: 0,
                location: Location::local("/fixture/alpha"),
                include_icon_details: false,
            },
            ViewportTarget {
                position: 1,
                location: Location::local("/fixture/beta"),
                include_icon_details: false,
            },
        ]
        .into(),
    );
    browser.flush_metadata_fills();
    assert_eq!(source.fill_calls.borrow().len(), 1);
    assert!(!source.fill_calls.borrow()[0].full);

    browser.set_sort(0, SortKey::Size, SortDirection::Ascending);
    pump_until(|| source.fill_calls.borrow().len() == 2);
    let calls = source.fill_calls.borrow();
    let viewport_id = calls[0].id;
    let viewport_emit = calls[0].emit.clone();
    let sort_id = calls[1].id;
    let sort_emit = calls[1].emit.clone();
    assert!(calls[1].full);
    assert_ne!(viewport_id, sort_id);
    drop(calls);

    viewport_emit(DirectoryEvent::MetadataFilled {
        request_id: viewport_id,
        updates: vec![MetadataUpdate {
            location: Location::local("/fixture/alpha"),
            size: MetadataValue::Known(30),
            modified_unix_seconds: MetadataValue::Known(7),
            created_unix_seconds: MetadataValue::Unknown,
            mode: MetadataValue::Unknown,
            image_dimensions: MetadataValue::Unknown,
            child_count: MetadataValue::Unknown,
            duration_seconds: MetadataValue::Unknown,
            listable: MetadataValue::Unknown,
        }],
    });
    viewport_emit(DirectoryEvent::MetadataFinished {
        request_id: viewport_id,
        outcome: MetadataOutcome::Complete,
    });
    assert_eq!(replaced_count(&events), 1);
    assert_eq!(finish_count(&events), 0);
    assert!(browser.sort_awaiting_fill.borrow().contains_key(&0));

    sort_emit(DirectoryEvent::MetadataFilled {
        request_id: sort_id,
        updates: vec![
            MetadataUpdate {
                location: Location::local("/fixture/alpha"),
                size: MetadataValue::Known(30),
                modified_unix_seconds: MetadataValue::Known(7),
                created_unix_seconds: MetadataValue::Unknown,
                mode: MetadataValue::Unknown,
                image_dimensions: MetadataValue::Unknown,
                child_count: MetadataValue::Unknown,
                duration_seconds: MetadataValue::Unknown,
                listable: MetadataValue::Unknown,
            },
            MetadataUpdate {
                location: Location::local("/fixture/beta"),
                size: MetadataValue::Known(10),
                modified_unix_seconds: MetadataValue::Known(7),
                created_unix_seconds: MetadataValue::Unknown,
                mode: MetadataValue::Unknown,
                image_dimensions: MetadataValue::Unknown,
                child_count: MetadataValue::Unknown,
                duration_seconds: MetadataValue::Unknown,
                listable: MetadataValue::Unknown,
            },
        ],
    });
    sort_emit(DirectoryEvent::MetadataFinished {
        request_id: sort_id,
        outcome: MetadataOutcome::Complete,
    });
    assert_eq!(replaced_count(&events), 2);
    assert_eq!(finish_count(&events), 1);
    assert_eq!(
        column_names(&browser, 0),
        vec!["beta".to_owned(), "alpha".to_owned()]
    );
}

#[test]
fn metadata_dispatch_coalesces_on_idle_and_reuses_covered_in_flight_requests() {
    let _serial = crate::test_support::ASYNC_MAIN_CONTEXT_DEFAULT
        .lock()
        .expect("the async test lock should not be poisoned");
    let (browser, _, source) = scripted_browser(ScriptedSource::scripted(
        vec!["alpha", "beta"],
        vec![FillAnswer::Never],
    ));
    browser.navigate(Location::local("/fixture"));
    let drain_idle = || {
        let done = Rc::new(Cell::new(false));
        let done_for_idle = done.clone();
        glib::idle_add_local_once(move || done_for_idle.set(true));
        while !done.get() {
            glib::MainContext::default().iteration(false);
        }
    };
    for _ in 0..3 {
        browser.request_metadata_fill(0, 0, Location::local("/fixture/alpha"), false);
        browser.request_metadata_fill(0, 1, Location::local("/fixture/beta"), false);
    }
    assert!(source.fill_calls.borrow().is_empty());
    drain_idle();
    assert_eq!(source.fill_calls.borrow().len(), 1);
    assert_eq!(source.fill_calls.borrow()[0].entries.len(), 2);
    assert!(!source.fill_calls.borrow()[0].full);
    for _ in 0..3 {
        browser.request_metadata_fill(0, 0, Location::local("/fixture/alpha"), false);
        browser.request_metadata_fill(0, 1, Location::local("/fixture/beta"), false);
        drain_idle();
    }
    assert_eq!(
        source.fill_calls.borrow().len(),
        1,
        "in-flight work is not restarted"
    );
    browser.request_metadata_fill(0, 0, Location::local("/fixture/alpha"), true);
    drain_idle();
    assert_eq!(source.fill_calls.borrow().len(), 1);
    let (id, emit) = {
        let calls = source.fill_calls.borrow();
        (calls[0].id, calls[0].emit.clone())
    };
    emit(DirectoryEvent::MetadataFinished {
        request_id: id,
        outcome: MetadataOutcome::Complete,
    });
    drain_idle();
    assert_eq!(
        source.fill_calls.borrow().len(),
        2,
        "richer requests reach the source after the active fill finishes"
    );
    assert!(source.fill_calls.borrow()[1].include_icon_details);
    browser.request_metadata_fill(0, 0, Location::local("/fixture/alpha"), true);
    drain_idle();
    assert_eq!(source.fill_calls.borrow().len(), 2);
    let (id, emit) = {
        let calls = source.fill_calls.borrow();
        (calls[1].id, calls[1].emit.clone())
    };
    emit(DirectoryEvent::MetadataFinished {
        request_id: id,
        outcome: MetadataOutcome::Complete,
    });
    browser.request_metadata_fill(0, 0, Location::local("/fixture/alpha"), true);
    drain_idle();
    assert_eq!(
        source.fill_calls.borrow().len(),
        3,
        "completed work releases its claim"
    );
}

#[test]
fn newly_visible_rows_do_not_discard_late_dimensions_for_the_focused_file() {
    let _serial = crate::test_support::ASYNC_MAIN_CONTEXT_DEFAULT
        .lock()
        .expect("the async test lock should not be poisoned");
    let (browser, events, source) = scripted_browser(ScriptedSource::scripted(
        vec!["alpha", "beta", "gamma"],
        vec![FillAnswer::Never],
    ));
    browser.navigate(Location::local("/fixture"));
    browser.set_selection(0, &[0], Some(0));
    browser.request_metadata_fill(0, 0, Location::local("/fixture/alpha"), true);
    pump_until(|| source.fill_calls.borrow().len() == 1);
    let (id, emit) = {
        let calls = source.fill_calls.borrow();
        (calls[0].id, calls[0].emit.clone())
    };
    let mut update = MetadataUpdate {
        location: Location::local("/fixture/alpha"),
        size: MetadataValue::Known(2048),
        modified_unix_seconds: MetadataValue::Known(7),
        created_unix_seconds: MetadataValue::Unknown,
        mode: MetadataValue::Unknown,
        image_dimensions: MetadataValue::Unknown,
        child_count: MetadataValue::Unknown,
        duration_seconds: MetadataValue::Unknown,
        listable: MetadataValue::Unknown,
    };
    emit(DirectoryEvent::MetadataFilled {
        request_id: id,
        updates: vec![update.clone()],
    });
    for (position, name) in [(1, "beta"), (2, "gamma")] {
        browser.request_metadata_fill(
            0,
            position,
            Location::local(format!("/fixture/{name}")),
            true,
        );
        pump_until(|| browser.metadata_idle.borrow().is_none());
        assert_eq!(source.fill_calls.borrow().len(), 1);
    }
    events.borrow_mut().clear();
    update.image_dimensions = MetadataValue::Known((1920, 1080));
    emit(DirectoryEvent::MetadataFilled {
        request_id: id,
        updates: vec![update],
    });
    assert_eq!(
        browser
            .entry_at(0, 0)
            .expect("focused file")
            .image_dimensions,
        MetadataValue::Known((1920, 1080))
    );
    assert!(events.borrow().iter().any(|event| matches!(
        event,
        BrowserEvent::MetadataFilled { depth: 0, updates }
            if updates.iter().any(|(position, entry)| *position == 0
                && entry.image_dimensions == MetadataValue::Known((1920, 1080)))
    )));
    emit(DirectoryEvent::MetadataFinished {
        request_id: id,
        outcome: MetadataOutcome::Complete,
    });
    pump_until(|| source.fill_calls.borrow().len() == 2);
    assert_eq!(
        source.fill_calls.borrow()[1].entries,
        vec![
            Location::local("/fixture/beta"),
            Location::local("/fixture/gamma")
        ]
    );
}

#[test]
fn visible_metadata_is_admitted_when_the_offscreen_backlog_is_full() {
    let _serial = crate::test_support::ASYNC_MAIN_CONTEXT_DEFAULT
        .lock()
        .expect("async lock");
    let (browser, _, source) = scripted_browser(ScriptedSource::scripted(
        vec!["alpha", "beta", "gamma"],
        vec![FillAnswer::Never],
    ));
    browser.navigate(Location::local("/fixture"));
    browser.request_metadata_fill(0, 0, Location::local("/fixture/alpha"), true);
    pump_until(|| source.fill_calls.borrow().len() == 1);
    let (id, emit) = {
        let calls = source.fill_calls.borrow();
        (calls[0].id, calls[0].emit.clone())
    };
    let mut backlog = (0..MAX_PENDING_FILL_LOCATIONS - 1)
        .map(|index| ViewportTarget {
            position: index + 3,
            location: Location::local(format!("/fixture/offscreen-{index}")),
            include_icon_details: false,
        })
        .collect::<Vec<_>>();
    let beta = Location::local("/fixture/beta");
    let gamma = Location::local("/fixture/gamma");
    backlog.push(ViewportTarget {
        position: 1,
        location: beta.clone(),
        include_icon_details: false,
    });
    browser
        .metadata_pending
        .borrow_mut()
        .insert(0, backlog.into());

    browser.request_visible_metadata_fill(0, 1, beta.clone(), true);
    browser.request_visible_metadata_fill(0, 2, gamma.clone(), false);
    browser.prioritize_metadata_fills(0, &[beta.clone(), gamma.clone()]);
    assert_eq!(
        browser.metadata_pending.borrow()[&0].len(),
        MAX_PENDING_FILL_LOCATIONS
    );
    pump_until(|| browser.metadata_idle.borrow().is_none());
    assert_eq!(
        source.fill_calls.borrow().len(),
        1,
        "active work is not restarted"
    );
    assert!(browser.fill_tokens.borrow().contains_key(&id));
    emit(DirectoryEvent::MetadataFinished {
        request_id: id,
        outcome: MetadataOutcome::Complete,
    });
    pump_until(|| source.fill_calls.borrow().len() == 2);
    let (second_id, second_emit) = {
        let calls = source.fill_calls.borrow();
        assert_eq!(calls[1].entries, vec![beta]);
        assert!(
            calls[1].include_icon_details,
            "promoted entries retain richer requests"
        );
        (calls[1].id, calls[1].emit.clone())
    };
    second_emit(DirectoryEvent::MetadataFinished {
        request_id: second_id,
        outcome: MetadataOutcome::Complete,
    });
    pump_until(|| source.fill_calls.borrow().len() == 3);
    let calls = source.fill_calls.borrow();
    assert_eq!(calls[2].entries.first(), Some(&gamma));
    assert!(
        !calls[2].include_icon_details,
        "non-icon-details targets do not inherit icon details from earlier targets"
    );
}

#[test]
fn viewport_metadata_reprioritizes_between_bounded_batches() {
    let _serial = crate::test_support::ASYNC_MAIN_CONTEXT_DEFAULT
        .lock()
        .expect("async lock");
    let names: Vec<&'static str> = "abcdefghijklmnopqrstuvwxyz"
        .as_bytes()
        .chunks(1)
        .map(|name| std::str::from_utf8(name).expect("ASCII name"))
        .collect();
    let (browser, _, source) = scripted_browser(ScriptedSource::scripted(
        names.clone(),
        vec![FillAnswer::Never],
    ));
    browser.navigate(Location::local("/fixture"));
    for (position, name) in names.iter().enumerate() {
        browser.request_metadata_fill(
            0,
            position,
            Location::local(format!("/fixture/{name}")),
            true,
        );
    }
    pump_until(|| source.fill_calls.borrow().len() == 1);
    let (id, emit, first_count) = {
        let calls = source.fill_calls.borrow();
        (calls[0].id, calls[0].emit.clone(), calls[0].entries.len())
    };
    assert!(
        first_count < names.len(),
        "offscreen backlog must leave room for reprioritization"
    );
    let visible = Location::local("/fixture/z");
    browser.prioritize_metadata_fills(0, std::slice::from_ref(&visible));
    emit(DirectoryEvent::MetadataFinished {
        request_id: id,
        outcome: MetadataOutcome::Complete,
    });
    pump_until(|| source.fill_calls.borrow().len() == 2);
    let calls = source.fill_calls.borrow();
    assert_eq!(calls[1].entries.first(), Some(&visible));
    let filled: HashSet<_> = calls
        .iter()
        .flat_map(|call| call.entries.iter().cloned())
        .collect();
    assert_eq!(
        filled.len(),
        names.len(),
        "reprioritization retains unfinished files"
    );
}

#[test]
fn shifted_viewport_rows_go_stale_without_repaint() {
    let _serial = crate::test_support::ASYNC_MAIN_CONTEXT_DEFAULT
        .lock()
        .expect("the async test lock should not be poisoned");
    let (browser, events, source) = scripted_browser(ScriptedSource::scripted(
        vec!["alpha", "beta", "gamma"],
        vec![FillAnswer::Never],
    ));
    browser.navigate(Location::local("/fixture"));
    browser.metadata_pending.borrow_mut().insert(
        0,
        vec![ViewportTarget {
            position: 1,
            location: Location::local("/fixture/beta"),
            include_icon_details: false,
        }]
        .into(),
    );
    browser.flush_metadata_fills();
    assert_eq!(source.fill_calls.borrow().len(), 1);

    browser.state.borrow_mut().columns[0].entries.remove(0);
    let fill = source.fill_calls.borrow();
    let emit = fill[0].emit.clone();
    let id = fill[0].id;
    drop(fill);
    emit(DirectoryEvent::MetadataFilled {
        request_id: id,
        updates: vec![MetadataUpdate {
            location: Location::local("/fixture/beta"),
            size: MetadataValue::Known(10),
            modified_unix_seconds: MetadataValue::Known(7),
            created_unix_seconds: MetadataValue::Unknown,
            mode: MetadataValue::Unknown,
            image_dimensions: MetadataValue::Unknown,
            child_count: MetadataValue::Unknown,
            duration_seconds: MetadataValue::Unknown,
            listable: MetadataValue::Unknown,
        }],
    });
    assert_eq!(replaced_count(&events), 1);
    assert!(
        !events
            .borrow()
            .iter()
            .any(|event| { matches!(event, BrowserEvent::MetadataFilled { .. }) })
    );
    assert_eq!(
        browser.state.borrow().columns[0].entries[0].size,
        MetadataValue::Unknown
    );
}

#[test]
fn remote_name_listing_fills_visible_metadata() {
    let _serial = crate::test_support::ASYNC_MAIN_CONTEXT_DEFAULT
        .lock()
        .expect("the async test lock should not be poisoned");
    let mut src = ScriptedSource::scripted(
        vec!["photo.jpg", "notes.txt"],
        vec![FillAnswer::Complete(vec![
            ("photo.jpg", 100),
            ("notes.txt", 50),
        ])],
    );
    src.uri_base = Some("sftp://host/share");
    let (browser, events, source) = scripted_browser(src);
    browser.navigate(Location::uri("sftp://host/share"));
    browser.metadata_pending.borrow_mut().insert(
        0,
        vec![
            ViewportTarget {
                position: 1,
                location: Location::uri("sftp://host/share/photo.jpg"),
                include_icon_details: false,
            },
            ViewportTarget {
                position: 0,
                location: Location::uri("sftp://host/share/notes.txt"),
                include_icon_details: false,
            },
        ]
        .into(),
    );
    browser.flush_metadata_fills();
    assert_eq!(source.fill_calls.borrow().len(), 1);
    assert!(
        events
            .borrow()
            .iter()
            .any(|event| matches!(event, BrowserEvent::MetadataFilled { .. }))
    );
    let sizes: Vec<_> = browser.state.borrow().columns[0]
        .entries
        .iter()
        .map(|entry| entry.size.clone())
        .collect();
    assert_eq!(
        sizes,
        vec![MetadataValue::Known(50), MetadataValue::Known(100)]
    );
}

#[test]
fn modified_sort_fills_directory_mtimes() {
    let _serial = crate::test_support::ASYNC_MAIN_CONTEXT_DEFAULT
        .lock()
        .expect("the async test lock should not be poisoned");
    let mut src = ScriptedSource::scripted(vec!["b.txt"], vec![FillAnswer::Never]);
    src.dirs = vec!["sub"];
    let (browser, events, source) = scripted_browser(src);
    browser.navigate(Location::local("/fixture"));
    browser.set_sort(0, SortKey::Modified, SortDirection::Ascending);
    pump_until(|| !source.fill_calls.borrow().is_empty());
    let fill = source.fill_calls.borrow();
    assert!(fill[0].full);
    assert!(fill[0].entries.contains(&Location::local("/fixture/sub")));
    let emit = fill[0].emit.clone();
    let id = fill[0].id;
    drop(fill);
    emit(DirectoryEvent::MetadataFilled {
        request_id: id,
        updates: vec![
            MetadataUpdate {
                location: Location::local("/fixture/sub"),
                size: MetadataValue::Unknown,
                modified_unix_seconds: MetadataValue::Known(200),
                created_unix_seconds: MetadataValue::Unknown,
                mode: MetadataValue::Unknown,
                image_dimensions: MetadataValue::Unknown,
                child_count: MetadataValue::Unknown,
                duration_seconds: MetadataValue::Unknown,
                listable: MetadataValue::Unknown,
            },
            MetadataUpdate {
                location: Location::local("/fixture/b.txt"),
                size: MetadataValue::Known(10),
                modified_unix_seconds: MetadataValue::Known(100),
                created_unix_seconds: MetadataValue::Unknown,
                mode: MetadataValue::Unknown,
                image_dimensions: MetadataValue::Unknown,
                child_count: MetadataValue::Unknown,
                duration_seconds: MetadataValue::Unknown,
                listable: MetadataValue::Unknown,
            },
        ],
    });
    emit(DirectoryEvent::MetadataFinished {
        request_id: id,
        outcome: MetadataOutcome::Complete,
    });
    assert_eq!(finish_count(&events), 1);
    assert_eq!(replaced_count(&events), 2);
    let column = &browser.state.borrow().columns[0].entries;
    let sub = column
        .iter()
        .find(|entry| entry.location == Location::local("/fixture/sub"))
        .expect("the directory row should still be listed");
    assert_eq!(sub.modified_unix_seconds, MetadataValue::Known(200));
    assert_eq!(sub.size, MetadataValue::Unknown);
}

#[test]
fn duration_sort_waits_for_media_and_skips_unrelated_rows() {
    let _serial = crate::test_support::ASYNC_MAIN_CONTEXT_DEFAULT
        .lock()
        .expect("the async test lock should not be poisoned");
    let (browser, events, source) = scripted_browser(ScriptedSource::scripted(
        vec!["a-long.mp4", "b-notes.txt", "z-short.wav"],
        vec![FillAnswer::Never, FillAnswer::Never],
    ));
    browser.navigate(Location::local("/fixture"));
    browser.set_sort(0, SortKey::Duration, SortDirection::Ascending);
    pump_until(|| source.fill_calls.borrow().len() == 1);
    let (id, emit) = {
        let calls = source.fill_calls.borrow();
        let call = &calls[0];
        assert!(call.include_icon_details);
        assert_eq!(
            call.entries,
            [
                Location::local("/fixture/a-long.mp4"),
                Location::local("/fixture/z-short.wav")
            ]
        );
        (call.id, call.emit.clone())
    };
    for (name, seconds) in [("a-long.mp4", 120), ("z-short.wav", 30)] {
        emit(DirectoryEvent::MetadataFilled {
            request_id: id,
            updates: vec![duration_update(name, seconds)],
        });
        assert_eq!(
            column_names(&browser, 0),
            ["a-long.mp4", "b-notes.txt", "z-short.wav"]
        );
    }
    emit(DirectoryEvent::MetadataFinished {
        request_id: id,
        outcome: MetadataOutcome::Complete,
    });
    pump_until(|| finish_count(&events) == 1);
    assert_eq!(
        column_names(&browser, 0),
        ["z-short.wav", "a-long.mp4", "b-notes.txt"]
    );

    browser.handle_directory_change(
        0,
        &Location::local("/fixture"),
        DirectoryChange::Upsert(batch_entry("c-middle.flac")),
    );
    pump_until(|| source.fill_calls.borrow().len() == 2);
    let (id, emit) = {
        let calls = source.fill_calls.borrow();
        let call = &calls[1];
        assert_eq!(call.entries, [Location::local("/fixture/c-middle.flac")]);
        (call.id, call.emit.clone())
    };
    emit(DirectoryEvent::MetadataFilled {
        request_id: id,
        updates: vec![duration_update("c-middle.flac", 60)],
    });
    emit(DirectoryEvent::MetadataFinished {
        request_id: id,
        outcome: MetadataOutcome::Complete,
    });
    pump_until(|| finish_count(&events) == 2);
    assert_eq!(
        column_names(&browser, 0),
        ["z-short.wav", "c-middle.flac", "a-long.mp4", "b-notes.txt"]
    );
    drain_main_context();
}

#[test]
fn media_sort_retries_after_a_partial_fill_and_ignores_a_replaced_file() {
    let _serial = crate::test_support::ASYNC_MAIN_CONTEXT_DEFAULT
        .lock()
        .expect("the async test lock should not be poisoned");
    let (browser, _, source) = scripted_browser(ScriptedSource::scripted(
        vec!["a-long.mp4", "z-short.wav"],
        (0..4).map(|_| FillAnswer::Never).collect(),
    ));
    let folder = Location::local("/fixture");
    browser.navigate(folder.clone());
    browser.set_sort(0, SortKey::Duration, SortDirection::Ascending);
    let (id, emit) = await_media_fill(&source, 0, &["a-long.mp4", "z-short.wav"]);
    emit_duration(id, &emit, "z-short.wav", 30);
    emit(DirectoryEvent::MetadataFinished {
        request_id: id,
        outcome: MetadataOutcome::Truncated,
    });
    assert_eq!(column_names(&browser, 0), ["z-short.wav", "a-long.mp4"]);

    let (old_id, old_emit) = await_media_fill(&source, 1, &["a-long.mp4"]);
    browser.request_visible_metadata_fill(0, 1, Location::local("/fixture/a-long.mp4"), true);
    let (viewport_id, viewport_emit) = await_media_fill(&source, 2, &["a-long.mp4"]);
    browser.handle_directory_change(
        0,
        &folder,
        DirectoryChange::Upsert(FileEntry {
            modified_unix_seconds: MetadataValue::Known(101),
            ..batch_entry("a-long.mp4")
        }),
    );
    emit_duration(old_id, &old_emit, "a-long.mp4", 120);
    emit_duration(viewport_id, &viewport_emit, "a-long.mp4", 120);
    viewport_emit(DirectoryEvent::MetadataFinished {
        request_id: viewport_id,
        outcome: MetadataOutcome::Complete,
    });
    old_emit(DirectoryEvent::MetadataFinished {
        request_id: old_id,
        outcome: MetadataOutcome::Complete,
    });

    let (id, emit) = await_media_fill(&source, 3, &["a-long.mp4"]);
    emit_duration(id, &emit, "a-long.mp4", 10);
    emit(DirectoryEvent::MetadataFinished {
        request_id: id,
        outcome: MetadataOutcome::Complete,
    });
    assert_eq!(column_names(&browser, 0), ["a-long.mp4", "z-short.wav"]);
    drain_main_context();
}

fn await_media_fill(
    source: &ScriptedSource,
    index: usize,
    names: &[&str],
) -> (RequestId, DirectoryEmit) {
    super::folder_sorts::poll_until(|| source.fill_calls.borrow().len() > index);
    let calls = source.fill_calls.borrow();
    let call = &calls[index];
    let expected = names
        .iter()
        .map(|name| Location::local(format!("/fixture/{name}")))
        .collect::<Vec<_>>();
    assert_eq!(call.entries, expected);
    (call.id, call.emit.clone())
}

fn emit_duration(id: RequestId, emit: &DirectoryEmit, name: &str, seconds: u64) {
    emit(DirectoryEvent::MetadataFilled {
        request_id: id,
        updates: vec![duration_update(name, seconds)],
    });
}

#[test]
fn media_refresh_survives_a_sort_in_another_column() {
    let _serial = crate::test_support::ASYNC_MAIN_CONTEXT_DEFAULT
        .lock()
        .expect("the async test lock should not be poisoned");
    let (browser, events, source) = scripted_browser(ScriptedSource::scripted(
        vec!["a-long.mp4", "z-short.wav"],
        vec![FillAnswer::Never, FillAnswer::Never],
    ));
    let folder = Location::local("/fixture");
    browser.navigate(folder.clone());
    browser.descend(0, Location::local("/fixture/child"));
    browser.set_sort(0, SortKey::Duration, SortDirection::Ascending);
    let (id, emit) = await_media_fill(&source, 0, &["a-long.mp4", "z-short.wav"]);
    emit_duration(id, &emit, "a-long.mp4", 120);
    emit_duration(id, &emit, "z-short.wav", 30);
    emit(DirectoryEvent::MetadataFinished {
        request_id: id,
        outcome: MetadataOutcome::Complete,
    });

    browser.handle_directory_change(
        0,
        &folder,
        DirectoryChange::Upsert(batch_entry("b-last.wav")),
    );
    super::folder_sorts::poll_until(|| start_count(&events) == 2);
    browser.set_sort(1, SortKey::Name, SortDirection::Descending);

    let (id, emit) = await_media_fill(&source, 1, &["b-last.wav"]);
    emit_duration(id, &emit, "b-last.wav", 180);
    emit(DirectoryEvent::MetadataFinished {
        request_id: id,
        outcome: MetadataOutcome::Complete,
    });
    assert_eq!(
        column_names(&browser, 0),
        ["z-short.wav", "a-long.mp4", "b-last.wav"]
    );
    assert_eq!(column_names(&browser, 1), ["z-short.wav", "a-long.mp4"]);
    drain_main_context();
}

fn duration_update(name: &str, seconds: u64) -> MetadataUpdate {
    MetadataUpdate {
        location: Location::local(format!("/fixture/{name}")),
        size: MetadataValue::Unknown,
        modified_unix_seconds: MetadataValue::Unknown,
        created_unix_seconds: MetadataValue::Unknown,
        mode: MetadataValue::Unknown,
        image_dimensions: MetadataValue::Unknown,
        child_count: MetadataValue::Unknown,
        duration_seconds: MetadataValue::Known(seconds),
        listable: MetadataValue::Unknown,
    }
}

#[test]
fn name_options_preserve_a_pending_created_sort() {
    let _serial = crate::test_support::ASYNC_MAIN_CONTEXT_DEFAULT
        .lock()
        .expect("the async test lock should not be poisoned");
    for during_fill in [false, true] {
        let (browser, events, source) = scripted_browser(ScriptedSource::scripted(
            vec!["alpha", "beta"],
            vec![FillAnswer::Never, FillAnswer::Never],
        ));
        browser.navigate(Location::local("/fixture"));
        browser.set_sort_key(0, SortKey::Created);
        if during_fill {
            pump_until(|| source.fill_calls.borrow().len() == 1);
        }
        let mut comparison = browser
            .requested_column_preferences(0)
            .expect("pending sort")
            .name_comparison;
        comparison.case_sensitive = true;
        browser.set_name_comparison(0, comparison);
        comparison = browser
            .requested_column_preferences(0)
            .expect("pending comparison")
            .name_comparison;
        comparison.natural = false;
        browser.set_name_comparison(0, comparison);
        let expected_fills = if during_fill { 2 } else { 1 };
        pump_until(|| {
            source.fill_calls.borrow().len() == expected_fills
                || finish_count(&events) == start_count(&events)
        });
        assert_eq!(
            source.fill_calls.borrow().len(),
            expected_fills,
            "Created must still request metadata"
        );
        let calls = source.fill_calls.borrow();
        let call = calls.last().expect("pending metadata");
        let id = call.id;
        let emit = call.emit.clone();
        drop(calls);
        complete_creation_sort_fill(id, &emit);
        pump_until(|| {
            browser
                .column_preferences(0)
                .is_some_and(|prefs| prefs.sort_key == SortKey::Created)
        });
        let prefs = browser.column_preferences(0).expect("column");
        assert_eq!(prefs.name_comparison, comparison);
        assert_eq!(column_names(&browser, 0), ["beta", "alpha"]);
    }
}

fn complete_creation_sort_fill(id: RequestId, emit: &DirectoryEmit) {
    emit(DirectoryEvent::MetadataFilled {
        request_id: id,
        updates: [("alpha", 20), ("beta", 10)]
            .into_iter()
            .map(|(name, created)| MetadataUpdate {
                location: Location::local(format!("/fixture/{name}")),
                size: MetadataValue::Known(1),
                modified_unix_seconds: MetadataValue::Known(1),
                created_unix_seconds: MetadataValue::Known(created),
                mode: MetadataValue::Unknown,
                image_dimensions: MetadataValue::Unknown,
                child_count: MetadataValue::Unknown,
                duration_seconds: MetadataValue::Unknown,
                listable: MetadataValue::Unknown,
            })
            .collect(),
    });
    emit(DirectoryEvent::MetadataFinished {
        request_id: id,
        outcome: MetadataOutcome::Complete,
    });
}

#[test]
fn restoring_default_sort_supersedes_an_awaiting_created_sort() {
    let _serial = crate::test_support::ASYNC_MAIN_CONTEXT_DEFAULT
        .lock()
        .expect("the async test lock should not be poisoned");
    let (browser, events, source) = scripted_browser(ScriptedSource::scripted(
        vec!["alpha", "beta"],
        vec![FillAnswer::Never],
    ));
    browser.navigate(Location::local("/fixture"));
    browser.set_sort_key(0, SortKey::Created);
    pump_until(|| source.fill_calls.borrow().len() == 1);
    let old = source.fill_calls.borrow();
    let id = old[0].id;
    let emit = old[0].emit.clone();
    drop(old);
    browser.restore_default_sort(0, ViewPreferences::default().sort_options());
    pump_until(|| finish_count(&events) >= 2);
    complete_creation_sort_fill(id, &emit);
    assert_eq!(
        browser.column_preferences(0).expect("column").sort_key,
        SortKey::Name
    );
    assert_eq!(column_names(&browser, 0), ["alpha", "beta"]);
}

fn unknown_media_update(location: Location) -> MetadataUpdate {
    MetadataUpdate {
        location,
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

fn dimensions_update(name: &str, width: u32, height: u32) -> MetadataUpdate {
    MetadataUpdate {
        location: Location::local(format!("/fixture/{name}")),
        image_dimensions: MetadataValue::Known((width, height)),
        ..unknown_media_update(Location::local(format!("/fixture/{name}")))
    }
}

#[test]
fn media_sort_advances_past_leading_broken_symlinks_without_resorting_empty_batches() {
    let _serial = crate::test_support::ASYNC_MAIN_CONTEXT_DEFAULT
        .lock()
        .expect("the async test lock should not be poisoned");
    for broken_outcome in [MetadataOutcome::Failed, MetadataOutcome::Complete] {
        let (browser, events, source) = scripted_browser(ScriptedSource::manual(
            vec![],
            (0..6).map(|_| FillAnswer::Never).collect(),
        ));
        let folder = Location::local("/fixture");
        browser.navigate(folder.clone());
        let (request_id, emit) = source.enumerate_calls.borrow()[0].clone();
        let mut entries: Vec<_> = (0..600)
            .map(|index| batch_entry(&format!("broken-{index:03}.mp4")))
            .collect();
        entries.push(batch_entry("z-long.mp4"));
        entries.push(batch_entry("z-short.mp4"));
        emit(DirectoryEvent::Batch {
            request_id,
            entries,
        });
        emit(DirectoryEvent::Finished {
            request_id,
            truncated: false,
            can_trash: None,
            can_delete: None,
        });
        super::folder_sorts::poll_until(|| browser.staged_publishes.borrow().is_empty());

        browser.set_sort(0, SortKey::Duration, SortDirection::Ascending);

        // Batch 1: first 256 broken entries resolve nothing, but record the chosen sort key.
        super::folder_sorts::poll_until(|| source.fill_calls.borrow().len() == 1);
        let (id1, emit1, batch1_entries) = {
            let calls = source.fill_calls.borrow();
            (calls[0].id, calls[0].emit.clone(), calls[0].entries.clone())
        };
        assert_eq!(batch1_entries.len(), 256);
        assert_eq!(
            batch1_entries[0],
            Location::local("/fixture/broken-000.mp4")
        );
        emit1(DirectoryEvent::MetadataFilled {
            request_id: id1,
            updates: batch1_entries
                .into_iter()
                .map(unknown_media_update)
                .collect(),
        });
        emit1(DirectoryEvent::MetadataFinished {
            request_id: id1,
            outcome: broken_outcome,
        });
        super::folder_sorts::poll_until(|| browser.staged_publishes.borrow().is_empty());

        // Batch 2: next 256 broken entries advance past Batch 1 and skip redundant column re-sort.
        super::folder_sorts::poll_until(|| source.fill_calls.borrow().len() == 2);
        let replaced_before_batch2 = replaced_count(&events);
        let (id2, emit2, batch2_entries) = {
            let calls = source.fill_calls.borrow();
            (calls[1].id, calls[1].emit.clone(), calls[1].entries.clone())
        };
        assert_eq!(batch2_entries.len(), 256);
        assert_eq!(
            batch2_entries[0],
            Location::local("/fixture/broken-256.mp4")
        );
        emit2(DirectoryEvent::MetadataFilled {
            request_id: id2,
            updates: batch2_entries
                .into_iter()
                .map(unknown_media_update)
                .collect(),
        });
        emit2(DirectoryEvent::MetadataFinished {
            request_id: id2,
            outcome: broken_outcome,
        });

        // Batch 3: remaining 88 broken entries plus the two valid videos behind them.
        super::folder_sorts::poll_until(|| source.fill_calls.borrow().len() == 3);
        assert_eq!(
            replaced_count(&events),
            replaced_before_batch2,
            "zero-resolution batch under unchanged sort key must skip full column re-sort"
        );
        let (id3, emit3, batch3_entries) = {
            let calls = source.fill_calls.borrow();
            (calls[2].id, calls[2].emit.clone(), calls[2].entries.clone())
        };
        assert_eq!(batch3_entries.len(), 90);
        assert_eq!(
            batch3_entries[0],
            Location::local("/fixture/broken-512.mp4")
        );
        assert!(batch3_entries.contains(&Location::local("/fixture/z-long.mp4")));
        assert!(batch3_entries.contains(&Location::local("/fixture/z-short.mp4")));
        emit_duration(id3, &emit3, "z-long.mp4", 120);
        emit_duration(id3, &emit3, "z-short.mp4", 30);
        emit3(DirectoryEvent::MetadataFinished {
            request_id: id3,
            outcome: MetadataOutcome::Complete,
        });
        super::folder_sorts::poll_until(|| {
            browser.sort_resync_settled() && browser.staged_publishes.borrow().is_empty()
        });

        assert_eq!(
            &column_names(&browser, 0)[..2],
            ["z-short.mp4", "z-long.mp4"],
            "valid videos behind 600 broken symlinks must be probed and sorted first ({broken_outcome:?})"
        );
        assert_eq!(source.fill_calls.borrow().len(), 3);

        // Repairing one previously broken entry re-probes only that entry.
        browser.handle_directory_change(
            0,
            &folder,
            DirectoryChange::Upsert(FileEntry {
                modified_unix_seconds: MetadataValue::Known(200),
                ..batch_entry("broken-010.mp4")
            }),
        );
        let (id4, emit4) = await_media_fill(&source, 3, &["broken-010.mp4"]);
        emit_duration(id4, &emit4, "broken-010.mp4", 10);
        emit4(DirectoryEvent::MetadataFinished {
            request_id: id4,
            outcome: MetadataOutcome::Complete,
        });
        super::folder_sorts::poll_until(|| {
            browser.sort_resync_settled() && browser.staged_publishes.borrow().is_empty()
        });
        assert_eq!(
            &column_names(&browser, 0)[..3],
            ["broken-010.mp4", "z-short.mp4", "z-long.mp4"]
        );
        drain_main_context();
    }
}

#[test]
fn dimensions_sort_advances_past_300_unresolvable_images() {
    let _serial = crate::test_support::ASYNC_MAIN_CONTEXT_DEFAULT
        .lock()
        .expect("the async test lock should not be poisoned");
    let (browser, _, source) = scripted_browser(ScriptedSource::manual(
        vec![],
        (0..3).map(|_| FillAnswer::Never).collect(),
    ));
    browser.navigate(Location::local("/fixture"));
    let (request_id, emit) = source.enumerate_calls.borrow()[0].clone();
    let mut entries: Vec<_> = (0..300)
        .map(|index| batch_entry(&format!("broken-{index:03}.png")))
        .collect();
    entries.push(batch_entry("z-large.png"));
    entries.push(batch_entry("z-small.png"));
    emit(DirectoryEvent::Batch {
        request_id,
        entries,
    });
    emit(DirectoryEvent::Finished {
        request_id,
        truncated: false,
        can_trash: None,
        can_delete: None,
    });
    super::folder_sorts::poll_until(|| browser.staged_publishes.borrow().is_empty());

    browser.set_sort(0, SortKey::Dimensions, SortDirection::Ascending);

    super::folder_sorts::poll_until(|| source.fill_calls.borrow().len() == 1);
    let (id1, emit1) = {
        let calls = source.fill_calls.borrow();
        assert_eq!(calls[0].entries.len(), 256);
        (calls[0].id, calls[0].emit.clone())
    };
    emit1(DirectoryEvent::MetadataFinished {
        request_id: id1,
        outcome: MetadataOutcome::Failed,
    });

    super::folder_sorts::poll_until(|| source.fill_calls.borrow().len() == 2);
    let (id2, emit2) = {
        let calls = source.fill_calls.borrow();
        assert_eq!(calls[1].entries.len(), 46);
        (calls[1].id, calls[1].emit.clone())
    };
    emit2(DirectoryEvent::MetadataFilled {
        request_id: id2,
        updates: vec![
            dimensions_update("z-large.png", 1920, 1080),
            dimensions_update("z-small.png", 320, 240),
        ],
    });
    emit2(DirectoryEvent::MetadataFinished {
        request_id: id2,
        outcome: MetadataOutcome::Complete,
    });
    super::folder_sorts::poll_until(|| {
        browser.sort_resync_settled() && browser.staged_publishes.borrow().is_empty()
    });
    assert_eq!(
        &column_names(&browser, 0)[..2],
        ["z-small.png", "z-large.png"]
    );
    drain_main_context();
}

struct AdminEnumerateSpySource {
    include_metadata: RefCell<Vec<bool>>,
    fill_calls: RefCell<Vec<Vec<Location>>>,
}

impl FileSource for AdminEnumerateSpySource {
    fn validate_location(&self, _location: &Location) -> Result<(), LocationValidationError> {
        Ok(())
    }

    fn supports_metadata_fill(&self, _location: &Location) -> bool {
        true
    }

    fn enumerate(&self, request: DirectoryRequest, emit: Rc<dyn Fn(DirectoryEvent)>) -> LoadHandle {
        self.include_metadata
            .borrow_mut()
            .push(request.include_metadata);
        emit(DirectoryEvent::Batch {
            request_id: request.id,
            entries: vec![FileEntry {
                location: Location::uri("admin:///etc/hosts"),
                ..batch_entry("hosts")
            }],
        });
        emit(DirectoryEvent::Finished {
            request_id: request.id,
            truncated: false,
            can_trash: Some(false),
            can_delete: Some(true),
        });
        LoadHandle::new(|| {})
    }

    fn fill_metadata(
        &self,
        request: MetadataRequest,
        emit: Rc<dyn Fn(DirectoryEvent)>,
    ) -> LoadHandle {
        self.fill_calls.borrow_mut().push(request.entries);
        emit(DirectoryEvent::MetadataFinished {
            request_id: request.id,
            outcome: MetadataOutcome::Complete,
        });
        LoadHandle::new(|| {})
    }
}

#[test]
fn admin_locations_suppress_visible_metadata_fills_and_enumerate_with_metadata() {
    let _serial = crate::test_support::ASYNC_MAIN_CONTEXT_DEFAULT
        .lock()
        .expect("the async test lock should not be poisoned");
    let source = Rc::new(AdminEnumerateSpySource {
        include_metadata: RefCell::new(Vec::new()),
        fill_calls: RefCell::new(Vec::new()),
    });
    let browser = Browser::new(source.clone());
    browser.navigate(Location::uri("admin:///etc"));
    assert_eq!(
        source.include_metadata.borrow().as_slice(),
        &[true],
        "admin:// listings must fetch stat attributes upfront even under Name sort"
    );

    let hosts = Location::uri("admin:///etc/hosts");
    browser.request_metadata_fill(0, 0, hosts.clone(), false);
    browser.request_visible_metadata_fill(0, 0, hosts.clone(), true);
    browser.flush_metadata_fills();
    drain_main_context();

    assert!(
        source.fill_calls.borrow().is_empty(),
        "visible/background metadata fills must never query admin:// rows"
    );
}

#[test]
fn truncated_media_batch_requeues_valid_entries_with_stat_only_phase_one_updates() {
    let _serial = crate::test_support::ASYNC_MAIN_CONTEXT_DEFAULT
        .lock()
        .expect("the async test lock should not be poisoned");
    let (browser, _, source) = scripted_browser(ScriptedSource::scripted(
        vec!["a-broken.mp4", "b-pending.mp4", "c-done.mp4"],
        (0..3).map(|_| FillAnswer::Never).collect(),
    ));
    browser.navigate(Location::local("/fixture"));
    browser.set_sort(0, SortKey::Duration, SortDirection::Ascending);

    let (id1, emit1) =
        await_media_fill(&source, 0, &["a-broken.mp4", "b-pending.mp4", "c-done.mp4"]);
    // Phase 1: failed stat for broken symlink + stat-only updates for valid files.
    let stat_only = |name: &str| MetadataUpdate {
        size: MetadataValue::Known(4096),
        modified_unix_seconds: MetadataValue::Known(100),
        mode: MetadataValue::Known(0o100644),
        ..unknown_media_update(Location::local(format!("/fixture/{name}")))
    };
    emit1(DirectoryEvent::MetadataFilled {
        request_id: id1,
        updates: vec![
            unknown_media_update(Location::local("/fixture/a-broken.mp4")),
            stat_only("b-pending.mp4"),
            stat_only("c-done.mp4"),
        ],
    });
    // Phase 2 finishes only c-done.mp4 before time budget truncates b-pending.mp4.
    emit_duration(id1, &emit1, "c-done.mp4", 60);
    emit1(DirectoryEvent::MetadataFinished {
        request_id: id1,
        outcome: MetadataOutcome::Truncated,
    });

    // Next batch skips a-broken.mp4 (failed stat) and c-done.mp4, and re-queues b-pending.mp4.
    let (id2, emit2) = await_media_fill(&source, 1, &["b-pending.mp4"]);
    emit_duration(id2, &emit2, "b-pending.mp4", 15);
    emit2(DirectoryEvent::MetadataFinished {
        request_id: id2,
        outcome: MetadataOutcome::Complete,
    });
    super::folder_sorts::poll_until(|| browser.sort_resync_settled());
    assert_eq!(
        column_names(&browser, 0),
        ["b-pending.mp4", "c-done.mp4", "a-broken.mp4"]
    );
    drain_main_context();
}

#[test]
fn entry_repaired_while_sorted_by_name_is_reprobed_on_return_to_duration_sort() {
    let _serial = crate::test_support::ASYNC_MAIN_CONTEXT_DEFAULT
        .lock()
        .expect("the async test lock should not be poisoned");
    let (browser, _, source) = scripted_browser(ScriptedSource::scripted(
        vec!["a-broken.mp4", "b-valid.mp4"],
        (0..3).map(|_| FillAnswer::Never).collect(),
    ));
    let folder = Location::local("/fixture");
    browser.navigate(folder.clone());
    browser.set_sort(0, SortKey::Duration, SortDirection::Ascending);

    let (id1, emit1) = await_media_fill(&source, 0, &["a-broken.mp4", "b-valid.mp4"]);
    emit1(DirectoryEvent::MetadataFilled {
        request_id: id1,
        updates: vec![
            unknown_media_update(Location::local("/fixture/a-broken.mp4")),
            duration_update("b-valid.mp4", 60),
        ],
    });
    emit1(DirectoryEvent::MetadataFinished {
        request_id: id1,
        outcome: MetadataOutcome::Complete,
    });
    super::folder_sorts::poll_until(|| browser.sort_resync_settled());

    // Switch to Name sort, then repair a-broken.mp4 via a live directory splice.
    browser.set_sort(0, SortKey::Name, SortDirection::Ascending);
    super::folder_sorts::poll_until(|| {
        browser
            .column_preferences(0)
            .is_some_and(|prefs| prefs.sort_key == SortKey::Name)
            && browser.sort_resync_settled()
    });
    browser.handle_directory_change(
        0,
        &folder,
        DirectoryChange::Upsert(FileEntry {
            modified_unix_seconds: MetadataValue::Known(200),
            ..batch_entry("a-broken.mp4")
        }),
    );

    // Switching back to Duration must re-probe the repaired entry and sort it first.
    browser.set_sort(0, SortKey::Duration, SortDirection::Ascending);
    let (id2, emit2) = await_media_fill(&source, 1, &["a-broken.mp4"]);
    emit_duration(id2, &emit2, "a-broken.mp4", 10);
    emit2(DirectoryEvent::MetadataFinished {
        request_id: id2,
        outcome: MetadataOutcome::Complete,
    });
    super::folder_sorts::poll_until(|| browser.sort_resync_settled());
    assert_eq!(column_names(&browser, 0), ["a-broken.mp4", "b-valid.mp4"]);
    drain_main_context();
}
