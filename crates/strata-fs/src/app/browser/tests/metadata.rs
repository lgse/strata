// SPDX-License-Identifier: MIT

use super::folder_sorts::poll_until;
use super::*;

fn fx(name: &str) -> Location {
    loc(&format!("/fixture/{name}"))
}

fn fill_call(source: &ScriptedSource, idx: usize) -> (RequestId, DirectoryEmit, Vec<Location>) {
    let c = &source.fill_calls.borrow()[idx];
    (c.id, c.emit.clone(), c.entries.clone())
}

fn finish_fill(id: RequestId, emit: &DirectoryEmit, outcome: MetadataOutcome) {
    emit(DirectoryEvent::MetadataFinished {
        request_id: id,
        outcome,
    });
}

fn emit_filled(id: RequestId, emit: &DirectoryEmit, updates: Vec<MetadataUpdate>) {
    emit(DirectoryEvent::MetadataFilled {
        request_id: id,
        updates,
    });
}

fn size_upd(name: &str, size: u64) -> MetadataUpdate {
    MetadataUpdate {
        size: MetadataValue::Known(size),
        modified_unix_seconds: MetadataValue::Known(7),
        ..meta_update(fx(name))
    }
}

fn dur_upd(name: &str, secs: u64) -> MetadataUpdate {
    MetadataUpdate {
        duration_seconds: MetadataValue::Known(secs),
        ..meta_update(fx(name))
    }
}

fn await_media(source: &ScriptedSource, idx: usize, names: &[&str]) -> (RequestId, DirectoryEmit) {
    poll_until(|| source.fill_calls.borrow().len() > idx);
    let (id, emit, entries) = fill_call(source, idx);
    assert_eq!(entries, names.iter().map(|n| fx(n)).collect::<Vec<_>>());
    (id, emit)
}

#[test]
fn size_sort_outcomes_cancellation_and_viewport_isolation() {
    let _serial = lock_async();
    for (label, answer, replaced, order) in [
        (
            "complete",
            FillAnswer::Complete(vec![("alpha", 100), ("beta", 1)]),
            2,
            ["beta", "alpha"],
        ),
        (
            "truncated",
            FillAnswer::Chunks(vec![vec![("alpha", 30)]], MetadataOutcome::Truncated),
            1,
            ["alpha", "beta"],
        ),
        (
            "failed",
            FillAnswer::Chunks(vec![vec![("alpha", 30)]], MetadataOutcome::Failed),
            1,
            ["alpha", "beta"],
        ),
        (
            "unsupported",
            FillAnswer::Chunks(vec![], MetadataOutcome::Unsupported),
            1,
            ["alpha", "beta"],
        ),
    ] {
        let (browser, events, _) = scripted_browser(ScriptedSource::scripted(
            vec!["alpha", "beta"],
            vec![answer],
        ));
        browser.navigate(loc("/fixture"));
        browser.set_sort(0, SortKey::Size, SortDirection::Ascending);
        pump_until(|| finish_count(&events) == 1);
        assert_eq!(
            (
                count_ev!(events, BrowserEvent::SortingStarted { .. }),
                replaced_count(&events)
            ),
            (1, replaced),
            "{label}"
        );
        assert_eq!(column_names(&browser, 0), order, "{label}");
    }

    // Navigation & reload cancel awaiting sort and ignore stale fills.
    for reload in [false, true] {
        let (browser, events, source) = scripted_browser(ScriptedSource::scripted(
            vec!["alpha", "beta"],
            vec![FillAnswer::Never],
        ));
        browser.navigate(loc("/fixture"));
        let pub0 = replaced_count(&events);
        browser.set_sort(0, SortKey::Size, SortDirection::Ascending);
        pump_until(|| !source.fill_calls.borrow().is_empty());
        if reload {
            browser.reload_active();
        } else {
            browser.navigate(loc("/elsewhere"));
        }
        assert_eq!(finish_count(&events), 1);
        assert!(browser.sort_awaiting_fill.borrow().is_empty());
        let (old_id, old_emit, _) = fill_call(&source, 0);
        emit_filled(old_id, &old_emit, vec![size_upd("alpha", 1)]);
        finish_fill(old_id, &old_emit, MetadataOutcome::Complete);
        assert_eq!(replaced_count(&events), pub0 + 1);
    }

    // Viewport flush never disturbs an active sort.
    let (browser, events, source) = scripted_browser(ScriptedSource::scripted(
        vec!["alpha", "beta"],
        vec![FillAnswer::Never; 2],
    ));
    browser.navigate(loc("/fixture"));
    browser.request_metadata_fill(0, 0, fx("alpha"), false);
    browser.flush_metadata_fills();
    assert!(!source.fill_calls.borrow()[0].full);
    browser.set_sort(0, SortKey::Size, SortDirection::Ascending);
    pump_until(|| source.fill_calls.borrow().len() == 2);
    let (vp_id, vp_emit, _) = fill_call(&source, 0);
    let (sort_id, sort_emit, _) = fill_call(&source, 1);
    assert!(source.fill_calls.borrow()[1].full && vp_id != sort_id);
    emit_filled(vp_id, &vp_emit, vec![size_upd("alpha", 30)]);
    finish_fill(vp_id, &vp_emit, MetadataOutcome::Complete);
    assert_eq!(finish_count(&events), 0);
    emit_filled(
        sort_id,
        &sort_emit,
        vec![size_upd("alpha", 30), size_upd("beta", 10)],
    );
    finish_fill(sort_id, &sort_emit, MetadataOutcome::Complete);
    assert_eq!(finish_count(&events), 1);
    assert_eq!(column_names(&browser, 0), ["beta", "alpha"]);
}

#[test]
fn viewport_coalescing_promotion_remote_and_dir_mtimes() {
    let _serial = lock_async();

    // Coalescing, in-flight reuse, richer upgrade after finish, and late focused dimensions.
    let (browser, events, source) = scripted_browser(ScriptedSource::scripted(
        vec!["alpha", "beta", "gamma"],
        vec![FillAnswer::Never],
    ));
    browser.navigate(loc("/fixture"));
    for _ in 0..2 {
        browser.request_metadata_fill(0, 0, fx("alpha"), false);
        browser.request_metadata_fill(0, 1, fx("beta"), false);
    }
    assert!(source.fill_calls.borrow().is_empty());
    drain_main_context();
    assert_eq!(source.fill_calls.borrow()[0].entries.len(), 2);
    browser.request_metadata_fill(0, 0, fx("alpha"), true);
    drain_main_context();
    assert_eq!(source.fill_calls.borrow().len(), 1);
    let (id0, emit0, _) = fill_call(&source, 0);
    finish_fill(id0, &emit0, MetadataOutcome::Complete);
    drain_main_context();
    assert!(source.fill_calls.borrow()[1].include_icon_details);

    browser.set_selection(0, &[0], Some(0));
    let (id1, emit1, _) = fill_call(&source, 1);
    let mut upd = size_upd("alpha", 2048);
    emit_filled(id1, &emit1, vec![upd.clone()]);
    browser.request_metadata_fill(0, 1, fx("beta"), true);
    pump_until(|| browser.metadata_idle.borrow().is_none());
    events.borrow_mut().clear();
    upd.image_dimensions = MetadataValue::Known((1920, 1080));
    emit_filled(id1, &emit1, vec![upd]);
    assert_eq!(
        browser.entry_at(0, 0).expect("ok").image_dimensions,
        MetadataValue::Known((1920, 1080))
    );
    assert!(has_ev!(
        events,
        BrowserEvent::MetadataFilled { depth: 0, .. }
    ));
    finish_fill(id1, &emit1, MetadataOutcome::Complete);
    pump_until(|| source.fill_calls.borrow().len() == 3);
    assert_eq!(source.fill_calls.borrow()[2].entries, [fx("beta")]);

    // Visible promotion through full offscreen backlog without leaking icon_details.
    let (browser, _, source) = scripted_browser(ScriptedSource::scripted(
        vec!["alpha", "beta", "gamma"],
        vec![FillAnswer::Never],
    ));
    browser.navigate(loc("/fixture"));
    browser.request_metadata_fill(0, 0, fx("alpha"), true);
    pump_until(|| source.fill_calls.borrow().len() == 1);
    let (id, emit, _) = fill_call(&source, 0);
    let vt = |position, name: &str| ViewportTarget {
        position,
        location: fx(name),
        include_icon_details: false,
    };
    let mut backlog: Vec<_> = (0..MAX_PENDING_FILL_LOCATIONS - 1)
        .map(|i| vt(i + 3, &format!("off-{i}")))
        .collect();
    backlog.push(vt(1, "beta"));
    browser
        .metadata_pending
        .borrow_mut()
        .insert(0, backlog.into());
    browser.request_visible_metadata_fill(0, 1, fx("beta"), true);
    browser.request_visible_metadata_fill(0, 2, fx("gamma"), false);
    browser.prioritize_metadata_fills(0, &[fx("beta"), fx("gamma")]);
    assert_eq!(
        browser.metadata_pending.borrow()[&0].len(),
        MAX_PENDING_FILL_LOCATIONS
    );
    finish_fill(id, &emit, MetadataOutcome::Complete);
    pump_until(|| source.fill_calls.borrow().len() == 2);
    let (id2, emit2, e2) = fill_call(&source, 1);
    assert!(e2 == [fx("beta")] && source.fill_calls.borrow()[1].include_icon_details);
    finish_fill(id2, &emit2, MetadataOutcome::Complete);
    pump_until(|| source.fill_calls.borrow().len() == 3);
    assert_eq!(
        source.fill_calls.borrow()[2].entries.first(),
        Some(&fx("gamma"))
    );
    assert!(!source.fill_calls.borrow()[2].include_icon_details);

    // Modified sort fills directory mtime without directory size.
    let mut src = ScriptedSource::scripted(vec!["b.txt"], vec![FillAnswer::Never]);
    src.dirs = vec!["sub"];
    let (browser, events, source) = scripted_browser(src);
    browser.navigate(loc("/fixture"));
    browser.set_sort(0, SortKey::Modified, SortDirection::Ascending);
    pump_until(|| !source.fill_calls.borrow().is_empty());
    let (id, emit, entries) = fill_call(&source, 0);
    assert!(entries.contains(&fx("sub")));
    let sub_u = MetadataUpdate {
        modified_unix_seconds: MetadataValue::Known(200),
        ..meta_update(fx("sub"))
    };
    let file_u = MetadataUpdate {
        size: MetadataValue::Known(10),
        modified_unix_seconds: MetadataValue::Known(100),
        ..meta_update(fx("b.txt"))
    };
    emit_filled(id, &emit, vec![sub_u, file_u]);
    finish_fill(id, &emit, MetadataOutcome::Complete);
    assert_eq!(finish_count(&events), 1);
    let sub = browser.entry_at_location(&fx("sub")).expect("ok");
    assert_eq!(
        (sub.modified_unix_seconds, sub.size),
        (MetadataValue::Known(200), MetadataValue::Unknown)
    );
}

#[test]
fn duration_created_sort_retries_unresolvable_batches_and_admin_suppression() {
    let _serial = lock_async();
    let folder = loc("/fixture");

    // 1. Duration probes only media, retries truncated, re-probes live upserts & repairs.
    let (browser, _, source) = scripted_browser(ScriptedSource::scripted(
        vec!["a-broken.mp4", "b-notes.txt", "c-pending.mp4", "d-done.mp4"],
        vec![FillAnswer::Never; 5],
    ));
    browser.navigate(folder.clone());
    browser.set_sort(0, SortKey::Duration, SortDirection::Ascending);
    let (id1, emit1) = await_media(&source, 0, &["a-broken.mp4", "c-pending.mp4", "d-done.mp4"]);
    assert!(source.fill_calls.borrow()[0].include_icon_details);
    let stat = |n: &str| MetadataUpdate {
        size: MetadataValue::Known(4096),
        modified_unix_seconds: MetadataValue::Known(100),
        mode: MetadataValue::Known(0o100644),
        ..meta_update(fx(n))
    };
    emit_filled(
        id1,
        &emit1,
        vec![
            meta_update(fx("a-broken.mp4")),
            stat("c-pending.mp4"),
            stat("d-done.mp4"),
        ],
    );
    emit_filled(id1, &emit1, vec![dur_upd("d-done.mp4", 60)]);
    finish_fill(id1, &emit1, MetadataOutcome::Truncated);

    let (id2, emit2) = await_media(&source, 1, &["c-pending.mp4"]);
    let upsert_at = |name: &str, mtime| {
        browser.handle_directory_change(
            0,
            &folder,
            DirectoryChange::Upsert(FileEntry {
                modified_unix_seconds: MetadataValue::Known(mtime),
                ..batch_entry(name)
            }),
        );
    };
    upsert_at("c-pending.mp4", 101);
    emit_filled(id2, &emit2, vec![dur_upd("c-pending.mp4", 120)]);
    finish_fill(id2, &emit2, MetadataOutcome::Complete);
    let (id3, emit3) = await_media(&source, 2, &["c-pending.mp4"]);
    emit_filled(id3, &emit3, vec![dur_upd("c-pending.mp4", 15)]);
    finish_fill(id3, &emit3, MetadataOutcome::Complete);
    poll_until(|| browser.sort_resync_settled());
    assert_eq!(
        column_names(&browser, 0),
        ["c-pending.mp4", "d-done.mp4", "a-broken.mp4", "b-notes.txt"]
    );

    // 2. Media sort advances past >256 unresolvable rows.
    let (browser, _, source) =
        scripted_browser(ScriptedSource::manual(vec![], vec![FillAnswer::Never; 3]));
    browser.navigate(folder.clone());
    let (req, emit) = source.enumerate_calls.borrow()[0].clone();
    let entries = (0..300)
        .map(|i| batch_entry(&format!("broken-{i:03}.mp4")))
        .chain([batch_entry("z-big.mp4"), batch_entry("z-small.mp4")])
        .collect();
    emit(batch_event(req, entries));
    emit(finish_event(req));
    poll_until(|| browser.staged_publishes.borrow().is_empty());
    browser.set_sort(0, SortKey::Duration, SortDirection::Ascending);
    poll_until(|| source.fill_calls.borrow().len() == 1);
    let (id1, emit1, b1) = fill_call(&source, 0);
    assert_eq!(b1.len(), 256);
    emit_filled(id1, &emit1, b1.into_iter().map(meta_update).collect());
    finish_fill(id1, &emit1, MetadataOutcome::Complete);
    poll_until(|| source.fill_calls.borrow().len() == 2);
    let (id2, emit2, b2) = fill_call(&source, 1);
    assert_eq!(b2.len(), 46);
    emit_filled(
        id2,
        &emit2,
        vec![dur_upd("z-big.mp4", 120), dur_upd("z-small.mp4", 30)],
    );
    finish_fill(id2, &emit2, MetadataOutcome::Complete);
    poll_until(|| browser.sort_resync_settled() && browser.staged_publishes.borrow().is_empty());
    assert_eq!(
        &column_names(&browser, 0)[..2],
        ["z-small.mp4", "z-big.mp4"]
    );

    // 3. NameComparison preserves pending Created sort; restore_default_sort supersedes it.
    let complete_created = |id, emit: &DirectoryEmit| {
        let upds = [("alpha", 20), ("beta", 10)]
            .into_iter()
            .map(|(n, c)| MetadataUpdate {
                size: MetadataValue::Known(1),
                modified_unix_seconds: MetadataValue::Known(1),
                created_unix_seconds: MetadataValue::Known(c),
                ..meta_update(fx(n))
            })
            .collect();
        emit_filled(id, emit, upds);
        finish_fill(id, emit, MetadataOutcome::Complete);
    };
    let (browser, _, source) = scripted_browser(ScriptedSource::scripted(
        vec!["alpha", "beta"],
        vec![FillAnswer::Never; 2],
    ));
    browser.navigate(folder.clone());
    browser.set_sort_key(0, SortKey::Created);
    pump_until(|| source.fill_calls.borrow().len() == 1);
    let cmp = crate::model::NameComparison {
        case_sensitive: true,
        natural: false,
    };
    browser.set_name_comparison(0, cmp);
    pump_until(|| source.fill_calls.borrow().len() == 2);
    let (id, emit, _) = fill_call(&source, 1);
    complete_created(id, &emit);
    pump_until(|| browser.column_preferences(0).expect("ok").sort_key == SortKey::Created);
    assert_eq!(
        browser.column_preferences(0).expect("ok").name_comparison,
        cmp
    );
    assert_eq!(column_names(&browser, 0), ["beta", "alpha"]);

    let (browser, _, source) = scripted_browser(ScriptedSource::scripted(
        vec!["alpha", "beta"],
        vec![FillAnswer::Never],
    ));
    browser.navigate(folder);
    browser.set_sort_key(0, SortKey::Created);
    pump_until(|| source.fill_calls.borrow().len() == 1);
    let (id, emit, _) = fill_call(&source, 0);
    browser.restore_default_sort(0, ViewPreferences::default().sort_options());
    pump_until(|| browser.column_preferences(0).expect("ok").sort_key == SortKey::Name);
    complete_created(id, &emit);
    drain_main_context();
    assert_eq!(
        browser.column_preferences(0).expect("ok").sort_key,
        SortKey::Name
    );

    // 4. admin:/// enumerates with metadata and suppresses follow-up fills.
    struct AdminSpy(RefCell<Vec<bool>>, RefCell<Vec<Vec<Location>>>);
    impl FileSource for AdminSpy {
        fn validate_location(&self, _: &Location) -> Result<(), LocationValidationError> {
            Ok(())
        }
        fn supports_metadata_fill(&self, _: &Location) -> bool {
            true
        }
        fn enumerate(&self, req: DirectoryRequest, emit: DirectoryEmit) -> LoadHandle {
            self.0.borrow_mut().push(req.include_metadata);
            emit(batch_event(
                req.id,
                vec![entry_at(uri("admin:///etc/hosts"), EntryKind::File)],
            ));
            emit(finish_event(req.id));
            LoadHandle::new(|| {})
        }
        fn fill_metadata(&self, req: MetadataRequest, emit: DirectoryEmit) -> LoadHandle {
            self.1.borrow_mut().push(req.entries);
            finish_fill(req.id, &emit, MetadataOutcome::Complete);
            LoadHandle::new(|| {})
        }
    }
    let spy = Rc::new(AdminSpy(RefCell::new(Vec::new()), RefCell::new(Vec::new())));
    let browser = Browser::new(spy.clone());
    browser.navigate(uri("admin:///etc"));
    browser.request_metadata_fill(0, 0, uri("admin:///etc/hosts"), false);
    browser.flush_metadata_fills();
    drain_main_context();
    assert_eq!(*spy.0.borrow(), [true]);
    assert!(spy.1.borrow().is_empty());
}
