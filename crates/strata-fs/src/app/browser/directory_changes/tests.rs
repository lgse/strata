// SPDX-License-Identifier: MIT

use super::*;

fn finish(emit: &dyn Fn(DirectoryEvent), request_id: RequestId) {
    emit(DirectoryEvent::Finished {
        request_id,
        truncated: false,
        can_trash: None,
        can_delete: None,
    });
}

#[test]
fn staged_moves_and_recreated_entries_override_late_enumeration_rows() {
    let (browser, events, source) = scripted_browser(ScriptedSource::manual(vec![], vec![]));
    let root = Location::local("/fixture");
    browser.navigate(root.clone());
    let (request_id, emit) = source.enumerate_calls.borrow()[0].clone();
    let old = batch_entry("old");
    emit(DirectoryEvent::Batch {
        request_id,
        entries: vec![old.clone()],
    });
    let recreated = staged_entry("new", EntryKind::File, MetadataValue::Known(42), 10);
    browser.handle_directory_change(
        0,
        &root,
        DirectoryChange::Move {
            from: old.location.clone(),
            entry: batch_entry("new"),
        },
    );
    browser.handle_directory_change(
        0,
        &root,
        DirectoryChange::Remove(recreated.location.clone()),
    );
    browser.handle_directory_change(0, &root, DirectoryChange::Upsert(recreated));
    emit(DirectoryEvent::Batch {
        request_id,
        entries: vec![old, batch_entry("new")],
    });
    assert!(
        !events
            .borrow()
            .iter()
            .any(|event| matches!(event, BrowserEvent::EntriesSpliced { .. }))
    );
    finish(emit.as_ref(), request_id);
    assert_eq!(column_names(&browser, 0), ["new"]);
    assert_eq!(
        browser.entry_at(0, 0).expect("recreated entry").size,
        MetadataValue::Known(42)
    );
}

#[test]
fn rescan_restarts_loading_and_rejects_the_superseded_enumeration() {
    let (browser, _, source) = scripted_browser(ScriptedSource::manual(vec![], vec![]));
    let root = Location::local("/fixture");
    browser.navigate(root.clone());
    let (old_id, old_emit) = source.enumerate_calls.borrow()[0].clone();
    old_emit(DirectoryEvent::Batch {
        request_id: old_id,
        entries: vec![batch_entry("old")],
    });
    browser.handle_directory_change(0, &root, DirectoryChange::Rescan);
    let (current_id, current_emit) = source.enumerate_calls.borrow()[1].clone();
    old_emit(DirectoryEvent::Batch {
        request_id: old_id,
        entries: vec![batch_entry("stale")],
    });
    finish(old_emit.as_ref(), old_id);
    assert!(
        browser
            .column_snapshot(0)
            .expect("replacement load")
            .loading
    );
    current_emit(DirectoryEvent::Batch {
        request_id: current_id,
        entries: vec![batch_entry("current")],
    });
    finish(current_emit.as_ref(), current_id);
    assert_eq!(column_names(&browser, 0), ["current"]);
    assert!(
        !browser
            .column_snapshot(0)
            .expect("completed replacement")
            .loading
    );
}

#[test]
fn live_monitor_delta_drains_publication_tails_before_splicing() {
    let _serial = crate::test_support::ASYNC_MAIN_CONTEXT_DEFAULT
        .lock()
        .expect("async test lock");
    let (browser, events, source) = scripted_browser(ScriptedSource::manual(vec![], vec![]));
    let root = Location::local("/fixture");
    browser.navigate(root.clone());
    let (request_id, emit) = source.enumerate_calls.borrow()[0].clone();
    emit(DirectoryEvent::Batch {
        request_id,
        entries: (0..700)
            .map(|index| batch_entry(&format!("file-{index:03}")))
            .collect(),
    });
    finish(emit.as_ref(), request_id);
    assert!(
        !events
            .borrow()
            .iter()
            .any(|event| matches!(event, BrowserEvent::LoadFinished { .. }))
    );
    browser.handle_directory_change(
        0,
        &root,
        DirectoryChange::Remove(batch_entry("file-699").location),
    );
    assert_eq!(
        browser.column_snapshot(0).expect("loaded column").count,
        699
    );
    let events = events.borrow();
    let finished = events
        .iter()
        .position(|event| matches!(event, BrowserEvent::LoadFinished { .. }))
        .expect("published terminal");
    let spliced = events
        .iter()
        .position(|event| matches!(event, BrowserEvent::EntriesSpliced { .. }))
        .expect("monitor splice");
    assert!(finished < spliced);
    // Draining leaves an idle armed; remove it on its owning test thread.
    browser.cancel_publish(0);
}

#[test]
fn stale_watchers_cannot_queue_a_rescan_during_file_operations() {
    for restoring in [false, true] {
        let (browser, events, _) =
            scripted_browser(ScriptedSource::scripted(vec!["current"], vec![]));
        browser.navigate(Location::local("/fixture"));
        let request_id = browser.begin_operation();
        browser.deletion_operation.set(!restoring);
        browser.restoration_operation.set(restoring);
        let complete = browser.operation_callback(request_id, false, HashSet::new());
        events.borrow_mut().clear();
        browser.handle_directory_change(
            0,
            &Location::local("/old-location"),
            DirectoryChange::Rescan,
        );
        complete(if restoring {
            OperationEvent::Restored {
                request_id,
                locations: Vec::new(),
                restored: Vec::new(),
            }
        } else {
            OperationEvent::Deleted {
                request_id,
                locations: Vec::new(),
            }
        });
        assert_eq!(column_names(&browser, 0), ["current"]);
        assert!(
            !events
                .borrow()
                .iter()
                .any(|event| matches!(event, BrowserEvent::ColumnReloaded { .. }))
        );
    }
}

#[test]
fn a_root_departure_during_a_file_operation_is_applied_when_it_completes() {
    let root = Location::local("/fixture");
    let renamed = Location::local("/fixture-renamed");
    let mut failures = Vec::new();
    for rename in [false, true] {
        for deletion in [true, false] {
            let (browser, events, source) =
                scripted_browser(ScriptedSource::scripted(vec!["current"], vec![]));
            source.identities.identify(&root);
            browser.navigate(root.clone());
            let request_id = browser.begin_operation();
            if deletion {
                browser.deletion_operation.set(true);
            } else {
                browser.transfer_operation.set(Some(true));
                browser
                    .transfer_destination
                    .replace(Some(Location::local("/elsewhere")));
                browser.transfer_reveal.set(false);
            }
            let complete = browser.operation_callback(request_id, false, HashSet::new());
            source.missing.borrow_mut().insert(root.clone());
            if rename {
                source.identities.rename(&root, &renamed);
            }
            events.borrow_mut().clear();

            browser.handle_directory_change(0, &root, DirectoryChange::Remove(root.clone()));
            let deferred = browser.location_at(0) == Some(root.clone());
            complete(if deletion {
                OperationEvent::Deleted {
                    request_id,
                    locations: Vec::new(),
                }
            } else {
                OperationEvent::Pasted {
                    request_id,
                    locations: Vec::new(),
                }
            });

            let count = |matches: fn(&BrowserEvent) -> bool| {
                events
                    .borrow()
                    .iter()
                    .filter(|event| matches(event))
                    .count()
            };
            let resets = count(|event| matches!(event, BrowserEvent::Reset));
            let relocations =
                count(|event| matches!(event, BrowserEvent::ColumnsRelocated { from_depth: 0 }));
            let reloads = count(|event| matches!(event, BrowserEvent::ColumnReloaded { .. }));
            let (expected, expected_resets, expected_relocations) = if rename {
                (renamed.clone(), 0, 1)
            } else {
                (Location::local("/"), 1, 0)
            };
            if !deferred
                || browser.location_at(0) != Some(expected.clone())
                || resets != expected_resets
                || relocations != expected_relocations
                || reloads != 0
            {
                failures.push(format!(
                    "rename {rename}, {}: deferred={deferred}, location_at(0)={:?} (expected \
                     {expected:?}), Reset x{resets}, ColumnsRelocated x{relocations}, \
                     ColumnReloaded x{reloads}",
                    if deletion { "deletion" } else { "transfer" },
                    browser.location_at(0),
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn an_unconfirmed_departure_during_a_file_operation_keeps_the_other_changes() {
    let (browser, _events, source) =
        scripted_browser(ScriptedSource::scripted(vec!["current"], vec![]));
    let root = Location::local("/fixture");
    browser.navigate(root.clone());
    let request_id = browser.begin_operation();
    browser.deletion_operation.set(true);
    let complete = browser.operation_callback(request_id, false, HashSet::new());
    source.unreachable.borrow_mut().insert(root.clone());

    browser.handle_directory_change(0, &root, DirectoryChange::Upsert(batch_entry("added")));
    browser.handle_directory_change(0, &root, DirectoryChange::Remove(root.clone()));
    complete(OperationEvent::Deleted {
        request_id,
        locations: Vec::new(),
    });

    assert_eq!(browser.location_at(0), Some(root));
    assert_eq!(column_names(&browser, 0), ["added", "current"]);
}

struct MutableTreeSource {
    children: RefCell<HashMap<Location, Vec<FileEntry>>>,
}

impl MutableTreeSource {
    fn new(root: &Location, names: &[&str], open_dirs: &[&str]) -> Self {
        let mut children = HashMap::new();
        children.insert(
            root.clone(),
            names
                .iter()
                .map(|name| FileEntry {
                    is_hidden: name.starts_with('.'),
                    ..staged_entry(name, EntryKind::Directory, MetadataValue::Unknown, 1)
                })
                .collect(),
        );
        for dir in open_dirs {
            children.insert(Location::local(format!("/fixture/{dir}")), Vec::new());
        }
        Self {
            children: RefCell::new(children),
        }
    }

    fn remove_from(&self, parent: &Location, target: &Location) {
        if let Some(entries) = self.children.borrow_mut().get_mut(parent) {
            entries.retain(|entry| &entry.location != target);
        }
        self.children.borrow_mut().remove(target);
    }
}

impl FileSource for MutableTreeSource {
    fn validate_location(&self, location: &Location) -> Result<(), LocationValidationError> {
        if self.children.borrow().contains_key(location) {
            Ok(())
        } else {
            Err(LocationValidationError::Missing)
        }
    }

    fn enumerate(&self, request: DirectoryRequest, emit: Rc<dyn Fn(DirectoryEvent)>) -> LoadHandle {
        let entries = self
            .children
            .borrow()
            .get(&request.location)
            .cloned()
            .unwrap_or_default();
        emit(DirectoryEvent::Batch {
            request_id: request.id,
            entries,
        });
        emit(DirectoryEvent::Finished {
            request_id: request.id,
            truncated: false,
            can_trash: None,
            can_delete: None,
        });
        LoadHandle::new(|| {})
    }
}

#[test]
fn external_removal_of_an_open_folder_lands_cursor_on_nearest_surviving_neighbor() {
    let root = Location::local("/fixture");
    for (label, names, open, expected) in [
        (
            "middle folder lands on following neighbor",
            &["alpha", "bravo", "charlie", "delta"][..],
            "charlie",
            Some((2, "delta")),
        ),
        (
            "last folder clamps to previous neighbor",
            &["alpha", "bravo", "charlie"][..],
            "charlie",
            Some((1, "bravo")),
        ),
        (
            "only folder leaves empty cursor",
            &["only"][..],
            "only",
            None,
        ),
        (
            "only hidden sibling remaining leaves empty cursor",
            &[".hidden", "only"][..],
            "only",
            None,
        ),
        (
            "last visible folder lands on previous visible neighbor past hidden entry",
            &[".hidden", "alpha", "charlie"][..],
            "charlie",
            Some((1, "alpha")),
        ),
    ] {
        let source = Rc::new(MutableTreeSource::new(&root, names, &[open]));
        let browser = Browser::new(source.clone());
        browser.navigate(root.clone());
        let open_location = Location::local(format!("/fixture/{open}"));
        browser.descend(0, open_location.clone());
        assert_eq!(
            browser.location_at(1),
            Some(open_location.clone()),
            "{label}"
        );

        source.remove_from(&root, &open_location);
        browser.handle_directory_change(0, &root, DirectoryChange::Remove(open_location));

        assert_eq!(browser.location_at(1), None, "{label}");
        assert_eq!(browser.active_depth(), Some(0), "{label}");
        let focused = browser
            .focused_item()
            .map(|(_, position, entry)| (position, entry.display_name));
        let expected_focus = expected.map(|(position, name)| (position, name.to_owned()));
        assert_eq!(focused, expected_focus, "{label}");
        assert_eq!(
            browser.selected_positions(0),
            expected
                .map(|(position, _)| position)
                .into_iter()
                .collect::<Vec<_>>(),
            "{label}"
        );
    }
}

#[test]
fn external_removal_of_an_open_ancestor_column_lands_cursor_on_its_neighbor() {
    let root = Location::local("/fixture");
    let bravo = Location::local("/fixture/bravo");
    let nested = Location::local("/fixture/bravo/nested");
    let source = Rc::new(MutableTreeSource::new(
        &root,
        &["alpha", "bravo", "charlie"],
        &["bravo"],
    ));
    source.children.borrow_mut().insert(
        bravo.clone(),
        vec![FileEntry {
            location: nested.clone(),
            ..staged_entry("nested", EntryKind::Directory, MetadataValue::Unknown, 1)
        }],
    );
    source
        .children
        .borrow_mut()
        .insert(nested.clone(), Vec::new());

    let browser = Browser::new(source.clone());
    browser.navigate(root.clone());
    browser.descend(0, bravo.clone());
    browser.descend(1, nested);

    source.remove_from(&root, &bravo);
    browser.handle_directory_change(0, &root, DirectoryChange::Remove(bravo));

    assert_eq!(browser.location_at(1), None);
    let focused = browser
        .focused_item()
        .map(|(depth, position, entry)| (depth, position, entry.display_name));
    assert_eq!(focused, Some((0, 1, "charlie".to_owned())));
}
