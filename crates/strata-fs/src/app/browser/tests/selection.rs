// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn selection_reload_hidden_reveal_select_all_and_removals() {
    // Reload preserves selection & announces ColumnReloading before clear; explicit reveal does not.
    for reveal in [false, true] {
        let browser = Browser::new(Rc::new(RestoredSortingSource));
        browser.navigate(loc("/fixture"));
        browser.set_selection(0, &[0, 1], Some(1));
        let log = Rc::new(RefCell::new(Vec::new()));
        let (weak, obs) = (Rc::downgrade(&browser), log.clone());
        browser.observe(move |e| match e {
            BrowserEvent::ColumnReloading { .. } => {
                obs.borrow_mut().push(format!(
                    "reloading:{}",
                    weak.upgrade().expect("ok").selected_entries().len()
                ));
            }
            BrowserEvent::ColumnReloaded { .. } => obs.borrow_mut().push("reloaded".into()),
            _ => {}
        });
        if reveal {
            browser.reveal_locations(loc("/fixture"), vec![loc("/fixture/unlisted")]);
            assert_eq!(*log.borrow(), ["reloaded"]);
        } else {
            browser.reload_active();
            assert_eq!(*log.borrow(), ["reloading:2", "reloaded"]);
            assert_eq!(
                browser.column_snapshot(0).expect("ok").selected_positions,
                [0, 1]
            );
        }
    }

    // Selecting hidden by name/location emits HiddenToggled before SelectionSetChanged; select_all respects show_hidden.
    let browser = Browser::new(Rc::new(ScriptedSource::scripted(
        vec!["visible.txt", ".secret.txt"],
        Vec::new(),
    )));
    browser.navigate(loc("/fixture"));
    let events = observe_events(&browser);
    browser.select_all(0);
    assert_eq!(browser.selected_entries().len(), 1);
    assert!(!browser.select_entries_by_location_at(0, &[loc("/fixture/missing.txt")]));
    assert!(!browser.preferences().show_hidden);
    events.borrow_mut().clear();
    assert!(browser.select_entries_by_name_at(0, &[".secret.txt".into()]));
    assert!(browser.preferences().show_hidden);
    let ev = events.borrow();
    let hp = ev
        .iter()
        .position(|e| matches!(e, BrowserEvent::HiddenToggled { show_hidden: true }))
        .expect("ok");
    let sp = ev
        .iter()
        .position(|e| matches!(e, BrowserEvent::SelectionSetChanged { .. }))
        .expect("ok");
    assert!(hp < sp);
    drop(ev);
    browser.select_all(0);
    assert_eq!(browser.selected_positions(0).len(), 2);

    // Focused vs unrelated removals & visibility/preserve_fill_on_removal.
    let parent = loc("/fixture");
    for (focused, removed, exp, focus_ev) in [
        (1, "bravo", Some(1), true),
        (2, "charlie", Some(1), true),
        (1, "alpha", Some(0), false),
    ] {
        let browser = Browser::new(Rc::new(FakeFileSource));
        browser.navigate(parent.clone());
        browser.handle_directory_change(0, &parent, DirectoryChange::Remove(loc("/fixture/child")));
        for n in ["alpha", "bravo", "charlie"] {
            browser.handle_directory_change(0, &parent, DirectoryChange::Upsert(batch_entry(n)));
        }
        browser.select(0, focused);
        let events = observe_events(&browser);
        let rm = DirectoryChange::Remove(loc(&format!("/fixture/{removed}")));
        browser.handle_directory_change(0, &parent, rm);
        assert_eq!(browser.focused_item().map(|(_, p, _)| p), exp);
        let got: Vec<_> = events
            .borrow()
            .iter()
            .filter_map(|e| match e {
                BrowserEvent::FocusChanged {
                    depth: 0, position, ..
                } => Some(*position),
                _ => None,
            })
            .collect();
        assert_eq!(got, if focus_ev { vec![exp] } else { vec![] });
    }

    for (show_hidden, batched, preserve_fill, exp_focus) in [
        (false, false, false, Some("charlie.txt")),
        (false, true, true, Some("charlie.txt")),
        (true, true, true, Some(".hidden.txt")),
    ] {
        let browser = Browser::new(Rc::new(ScriptedSource::scripted(Vec::new(), Vec::new())));
        browser.apply_default_preferences(ViewPreferences {
            sort_key: SortKey::Size,
            ..Default::default()
        });
        browser.navigate(parent.clone());
        if show_hidden {
            browser.toggle_hidden();
        }
        browser.set_preserve_fill_on_removal(preserve_fill);
        for (pos, n) in ["alpha.txt", ".hidden.txt", "charlie.txt"]
            .iter()
            .enumerate()
        {
            let entry = FileEntry {
                is_hidden: n.starts_with('.'),
                size: MetadataValue::Known(pos as u64),
                ..batch_entry(n)
            };
            browser.handle_directory_change(0, &parent, DirectoryChange::Upsert(entry));
        }
        browser.select(0, 0);
        let ch = DirectoryChange::Remove(loc("/fixture/alpha.txt"));
        if batched {
            browser.flush_deferred_file_operation_changes(HashMap::from([(
                0,
                vec![(parent.clone(), ch)],
            )]));
        } else {
            browser.handle_directory_change(0, &parent, ch);
        }
        assert_eq!(
            browser.focused_entry().map(|e| e.display_name).as_deref(),
            exp_focus
        );
        assert_eq!(browser.selected_entries().is_empty(), preserve_fill);
    }
}

#[test]
fn cursor_fill_visual_mode_escape_native_sync_and_batch_dedup() {
    // Native selection syncs only valid updates.
    let browser = Browser::new(Rc::new(FilePreviewSource));
    browser.navigate(loc("/fixture"));
    let synced = Rc::new(RefCell::new(Vec::new()));
    let (obs, weak) = (synced.clone(), Rc::downgrade(&browser));
    browser.observe(move |e| {
        let BrowserEvent::SelectionSynced { depth, focused } = e else {
            panic!("unexpected: {e:?}");
        };
        obs.borrow_mut().push((
            *depth,
            *focused,
            weak.upgrade().expect("ok").selected_positions(*depth),
        ));
    });
    browser.set_selection(0, &[0], Some(0));
    browser.set_selection(0, &[], None);
    browser.set_selection(0, &[1], Some(1));
    browser.set_selection(1, &[0], Some(0));
    assert_eq!(*synced.borrow(), [(0, Some(0), vec![0]), (0, None, vec![])]);

    // Escape clears active selection only and preserves parent selection; invert is column-scoped.
    let mut src = ScriptedSource::scripted(vec!["a.txt", "b.txt"], Vec::new());
    src.dirs = vec!["child"];
    let browser = Browser::new(Rc::new(src));
    browser.navigate(loc("/fixture"));
    assert!(
        browser.selection_is_load_cursor() && browser.toggle_cursor_fill() == CursorToggle::Added
    );
    browser.select_visible(0);
    browser.invert_visible(0);
    let inv = browser.selected_positions(0);
    browser.show_child(0, loc("/fixture/child"));
    browser.select_all(1);
    browser.escape();
    assert!(browser.selected_positions(1).is_empty() && !browser.selection_is_load_cursor());
    assert_eq!(browser.selected_positions(0), inv);
    browser.invert_visible(1);
    assert_eq!(browser.selected_positions(0), inv);

    // Visual range select, unset, and leave.
    let browser = Browser::new(Rc::new(ScriptedSource::scripted(
        vec!["a.txt", "b.txt", "c.txt"],
        Vec::new(),
    )));
    browser.navigate(loc("/fixture"));
    let sel_names = |b: &Browser| {
        let mut n: Vec<_> = b
            .selected_entries()
            .into_iter()
            .map(|e| e.display_name)
            .collect();
        n.sort();
        n
    };
    let rev = [2, 1, 0];
    assert!(browser.toggle_visual(VisualKind::Select, Some(&rev)));
    browser.page_cursor(-1, 1, Some(&rev));
    assert_eq!(sel_names(&browser), ["a.txt", "b.txt"]);
    browser.place_cursor(0, 2, Some(&rev));
    assert_eq!(sel_names(&browser), ["a.txt", "b.txt", "c.txt"]);
    assert!(
        browser.toggle_visual(VisualKind::Select, Some(&rev)) && browser.visual_kind().is_none()
    );
    browser.place_cursor(0, 0, Some(&rev));
    assert!(browser.toggle_visual(VisualKind::Unset, Some(&rev)));
    assert_eq!(sel_names(&browser), ["b.txt", "c.txt"]);
    assert!(browser.leave_visual() && !browser.leave_visual());

    // Repeated remote batches emit SelectionSetChanged only once.
    let _serial = lock_async();
    let captured = CapturedLoad::default();
    let browser = Browser::new(Rc::new(BatchReplaySource {
        captured: captured.clone(),
    }));
    let events = observe_events(&browser);
    browser.navigate(uri("sftp://host/fixture"));
    let (id, emit) = captured.borrow().clone().expect("ok");
    emit(batch_event(
        id,
        vec![batch_entry("alpha"), batch_entry("beta")],
    ));
    browser.select(0, 0);
    emit(batch_event(id, vec![batch_entry("mike")]));
    emit(batch_event(id, vec![batch_entry("zulu")]));
    browser.flush_coalesced_capped(None);
    assert_eq!(
        count_ev!(events, BrowserEvent::SelectionSetChanged { .. }),
        1
    );
    assert_eq!(count_ev!(events, BrowserEvent::EntriesInserted { .. }), 2);
}
