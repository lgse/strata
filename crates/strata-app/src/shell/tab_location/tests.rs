// SPDX-License-Identifier: MIT

use std::{cell::RefCell, collections::HashMap, ffi::OsStr, rc::Rc};

use strata_core::model::{EntryKind, FileEntry, Location, MetadataValue};
use strata_fs::{
    app::Browser,
    services::{
        DirectoryChange, DirectoryEvent, DirectoryRequest, FileSource, LoadHandle,
        LocationValidationError,
    },
};

use super::*;

type Validation = Rc<dyn Fn(Result<(), LocationValidationError>)>;
type Watch = Rc<dyn Fn(DirectoryChange)>;

#[derive(Default)]
struct HeldSource {
    validation: RefCell<Option<Validation>>,
    immediate: RefCell<Option<Result<(), LocationValidationError>>>,
    blocked: RefCell<Option<Location>>,
    cancelled: Rc<RefCell<Vec<Location>>>,
    enumerated: RefCell<Vec<Location>>,
    watchers: RefCell<HashMap<Location, Watch>>,
}

impl FileSource for HeldSource {
    fn allows_navigation(&self, location: &Location) -> bool {
        self.blocked.borrow().as_ref() != Some(location)
    }

    fn validate_location(&self, _: &Location) -> Result<(), LocationValidationError> {
        Ok(())
    }

    fn validate_location_async(&self, location: Location, emit: Validation) -> LoadHandle {
        let immediate = self.immediate.take();
        if let Some(result) = immediate {
            emit(result);
        } else {
            self.validation.replace(Some(emit));
        }
        let cancelled = self.cancelled.clone();
        LoadHandle::new(move || cancelled.borrow_mut().push(location))
    }

    fn enumerate(&self, request: DirectoryRequest, emit: Rc<dyn Fn(DirectoryEvent)>) -> LoadHandle {
        self.enumerated.borrow_mut().push(request.location);
        emit(DirectoryEvent::Finished {
            request_id: request.id,
            truncated: false,
            can_trash: None,
            can_delete: None,
        });
        LoadHandle::new(|| {})
    }

    fn watch(&self, location: Location, _: bool, notify: Watch) -> Option<LoadHandle> {
        self.watchers.borrow_mut().insert(location, notify);
        Some(LoadHandle::new(|| {}))
    }
}

fn renamed_directory(location: Location) -> FileEntry {
    let name = location.display_name();
    FileEntry {
        location,
        thumbnail_path: None,
        native_name: name.clone().into(),
        display_name: name,
        kind: EntryKind::Directory,
        size: MetadataValue::Unknown,
        modified_unix_seconds: MetadataValue::Unknown,
        created_unix_seconds: MetadataValue::Unknown,
        recent_unix_seconds: MetadataValue::Unknown,
        recent_uri: None,
        mode: MetadataValue::Unknown,
        image_dimensions: MetadataValue::Unknown,
        child_count: MetadataValue::Unknown,
        duration_seconds: MetadataValue::Unknown,
        listable: MetadataValue::Unknown,
        is_hidden: false,
    }
}

struct Harness {
    source: Rc<HeldSource>,
    browser: Rc<Browser>,
    location: Rc<RefCell<TabLocation>>,
    changes: Rc<RefCell<Vec<Option<Location>>>>,
}

impl Harness {
    fn new() -> Self {
        let source = Rc::new(HeldSource::default());
        let browser = Browser::new(source.clone());
        let location = Rc::new(RefCell::new(TabLocation::default()));
        let changes = Rc::new(RefCell::new(Vec::new()));

        let refresh_browser = Rc::downgrade(&browser);
        let refresh_location = location.clone();
        let refresh_changes = changes.clone();
        let refresh = Rc::new(move || {
            let Some(browser) = refresh_browser.upgrade() else {
                return;
            };
            let mut loc = refresh_location.borrow_mut();
            if loc.refresh(&browser, None) {
                refresh_changes
                    .borrow_mut()
                    .push(loc.current(&browser, None));
            }
        });
        let on_event = refresh.clone();
        browser.observe(move |_| on_event());
        browser.observe_navigation(move || refresh());

        Self {
            source,
            browser,
            location,
            changes,
        }
    }

    fn hold(&self) -> HoldId {
        self.location.borrow_mut().hold(&self.browser, None)
    }

    fn navigate(&self, id: HoldId, parent_depth: usize, action: impl FnOnce()) {
        let token = self
            .location
            .borrow_mut()
            .begin_navigate(id, &self.browser, parent_depth);
        action();
        if let Some(token) = token {
            let mut loc = self.location.borrow_mut();
            if loc.finish_navigate(token, &self.browser, None) {
                self.changes
                    .borrow_mut()
                    .push(loc.current(&self.browser, None));
            }
        }
    }

    fn release_pressed(&self, id: HoldId) {
        let mut loc = self.location.borrow_mut();
        if loc.release_pressed(id, &self.browser, None) {
            self.changes
                .borrow_mut()
                .push(loc.current(&self.browser, None));
        }
    }

    fn cancel(&self) {
        let mut loc = self.location.borrow_mut();
        if loc.cancel(&self.browser, None) {
            self.changes
                .borrow_mut()
                .push(loc.current(&self.browser, None));
        }
    }

    fn current(&self) -> Option<Location> {
        self.location.borrow().current(&self.browser, None)
    }

    fn clear_changes(&self) {
        self.changes.borrow_mut().clear();
    }

    fn changes(&self) -> Vec<Option<Location>> {
        self.changes.borrow().clone()
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        self.browser.clear_observer();
    }
}

#[test]
fn remote_tab_titles_wait_for_validation_and_release_on_rejection_or_superseding_navigation() {
    for outcome in [
        "success",
        "rejected",
        "superseded",
        "same_location",
        "sync_success",
        "sync_rejected",
    ] {
        let harness = Harness::new();
        let parent = Location::uri("sftp://fixture/parent");
        let alpha = Location::uri("sftp://fixture/parent/alpha");
        let beta = Location::uri("sftp://fixture/parent/beta");
        harness.browser.navigate(parent.clone());
        harness.browser.descend(0, alpha.clone());
        let complete = harness.source.validation.take().expect("first validation");
        complete(Ok(()));
        assert_eq!(harness.current(), Some(alpha.clone()));
        harness.clear_changes();

        let hold = harness.hold();
        harness.browser.set_active_column(0);
        harness.browser.focus_active();
        assert_eq!(
            harness.current(),
            Some(alpha.clone()),
            "{outcome}: held during press"
        );
        if outcome.starts_with("sync_") {
            harness
                .source
                .immediate
                .replace(Some(if outcome == "sync_success" {
                    Ok(())
                } else {
                    Err(LocationValidationError::Inaccessible)
                }));
        }
        harness.navigate(hold, 0, || harness.browser.descend(0, beta.clone()));
        if outcome.starts_with("sync_") {
            let expected = if outcome == "sync_success" {
                beta
            } else {
                parent
            };
            assert_eq!(harness.browser.pending_navigation_generation(), None);
            assert_eq!(harness.browser.active_location(), Some(expected.clone()));
            assert_eq!(harness.changes(), vec![Some(expected.clone())]);
            assert_eq!(harness.current(), Some(expected));
            continue;
        }
        assert!(
            harness.changes().is_empty(),
            "{outcome}: awaiting validation"
        );
        assert_eq!(harness.current(), Some(alpha.clone()));
        assert_eq!(harness.browser.active_location(), Some(parent.clone()));
        let complete = harness.source.validation.take().expect("held validation");
        let expected = match outcome {
            "success" => {
                complete(Ok(()));
                beta
            }
            "rejected" => {
                complete(Err(LocationValidationError::Inaccessible));
                parent
            }
            "superseded" => {
                let replacement = Location::uri("sftp://fixture/replacement");
                harness.browser.navigate(replacement.clone());
                complete(Ok(()));
                replacement
            }
            "same_location" => {
                let enumerations = harness.source.enumerated.borrow().len();
                harness.browser.navigate(parent.clone());
                assert_eq!(harness.changes(), vec![Some(parent.clone())]);
                assert!(harness.source.cancelled.borrow().contains(&beta));
                assert_eq!(harness.source.enumerated.borrow().len(), enumerations);
                complete(Ok(()));
                parent
            }
            _ => unreachable!(),
        };
        assert_eq!(
            harness.changes(),
            vec![Some(expected.clone())],
            "{outcome}: final title"
        );
        assert_eq!(harness.browser.active_location(), Some(expected.clone()));
        assert_eq!(harness.current(), Some(expected));
    }
}

#[test]
fn boundary_refused_descent_releases_the_title_without_navigation_events() {
    for parent in [
        Location::local("/fixture"),
        Location::uri("sftp://fixture/parent"),
    ] {
        let harness = Harness::new();
        let alpha = parent.child(OsStr::new("alpha")).expect("first child");
        let blocked = parent.child(OsStr::new("blocked")).expect("blocked child");
        harness.browser.navigate(parent.clone());
        harness.browser.descend(0, alpha.clone());
        if let Some(complete) = harness.source.validation.take() {
            complete(Ok(()));
        }
        harness.source.blocked.replace(Some(blocked.clone()));
        harness.clear_changes();

        let hold = harness.hold();
        harness.browser.set_active_column(0);
        harness.browser.focus_active();
        assert_eq!(harness.current(), Some(alpha.clone()));
        harness.navigate(hold, 0, || harness.browser.descend(0, blocked.clone()));
        if let Some(complete) = harness.source.validation.take() {
            assert!(harness.changes().is_empty());
            assert_eq!(harness.current(), Some(alpha.clone()));
            complete(Ok(()));
        }
        assert_eq!(harness.changes(), vec![Some(parent.clone())]);
        assert_eq!(harness.browser.active_location(), Some(parent.clone()));
        assert_eq!(harness.current(), Some(parent));
        assert_eq!(harness.browser.location_at(1), Some(alpha));
        assert!(!harness.source.enumerated.borrow().contains(&blocked));
    }
}

#[test]
fn relocation_settles_only_the_navigation_context_it_invalidates() {
    for parent_moved in [false, true] {
        let harness = Harness::new();
        let root = Location::uri("sftp://fixture/root");
        let parent = Location::uri("sftp://fixture/root/parent");
        let alpha = Location::uri("sftp://fixture/root/parent/alpha");
        let beta = Location::uri("sftp://fixture/root/parent/beta");
        harness.browser.navigate(root.clone());
        harness.browser.descend(0, parent.clone());
        harness.source.validation.take().expect("parent validation")(Ok(()));
        harness.browser.descend(1, alpha.clone());
        harness.source.validation.take().expect("child validation")(Ok(()));
        harness.clear_changes();

        let hold = harness.hold();
        harness.browser.set_active_column(1);
        harness.browser.focus_active();
        if parent_moved {
            harness.navigate(hold, 1, || harness.browser.descend(1, beta.clone()));
            let complete = harness
                .source
                .validation
                .take()
                .expect("pending child validation");
            let renamed = Location::uri("sftp://fixture/root/renamed");
            let notify = harness
                .source
                .watchers
                .borrow()
                .get(&root)
                .expect("root watcher")
                .clone();
            notify(DirectoryChange::Move {
                from: parent,
                entry: renamed_directory(renamed.clone()),
            });
            assert_eq!(harness.changes(), vec![Some(renamed.clone())]);
            complete(Ok(()));
            assert_eq!(harness.browser.active_location(), Some(renamed.clone()));
            assert_eq!(harness.changes(), vec![Some(renamed)]);
        } else {
            let notify = harness
                .source
                .watchers
                .borrow()
                .get(&parent)
                .expect("parent watcher")
                .clone();
            notify(DirectoryChange::Move {
                from: alpha,
                entry: renamed_directory(Location::uri("sftp://fixture/root/parent/omega")),
            });
            assert!(harness.changes().is_empty());
            harness.navigate(hold, 1, || harness.browser.descend(1, beta.clone()));
            harness
                .source
                .validation
                .take()
                .expect("sibling validation")(Ok(()));
            assert_eq!(harness.browser.active_location(), Some(beta.clone()));
            assert_eq!(harness.changes(), vec![Some(beta)]);
        }
    }
}

#[test]
fn older_validation_completion_preserves_a_newer_pressed_hold() {
    for rejected in [false, true] {
        let harness = Harness::new();
        let parent = Location::uri("sftp://fixture/parent");
        let alpha = Location::uri("sftp://fixture/parent/alpha");
        let beta = Location::uri("sftp://fixture/parent/beta");
        let gamma = Location::uri("sftp://fixture/parent/gamma");
        harness.browser.navigate(parent.clone());
        harness.browser.descend(0, alpha.clone());
        harness
            .source
            .validation
            .take()
            .expect("initial validation")(Ok(()));
        harness.clear_changes();

        let older = harness.hold();
        harness.browser.set_active_column(0);
        harness.browser.focus_active();
        harness.navigate(older, 0, || harness.browser.descend(0, beta));
        let complete = harness.source.validation.take().expect("older validation");
        let newer = harness.hold();
        complete(if rejected {
            Err(LocationValidationError::Inaccessible)
        } else {
            Ok(())
        });
        assert!(harness.changes().is_empty());
        assert_eq!(harness.current(), Some(alpha.clone()));

        harness.navigate(newer, 0, || harness.browser.descend(0, gamma.clone()));
        let complete = harness
            .source
            .validation
            .take()
            .expect("newer click must navigate");
        assert!(harness.changes().is_empty());
        assert_eq!(harness.current(), Some(alpha));
        complete(Ok(()));
        assert_eq!(harness.browser.active_location(), Some(gamma.clone()));
        assert_eq!(harness.changes(), vec![Some(gamma)]);
    }
}

#[test]
fn release_pressed_ignores_stale_ids_and_awaiting_holds_while_cancel_clears_all() {
    let harness = Harness::new();
    let parent = Location::uri("sftp://fixture/parent");
    let alpha = Location::uri("sftp://fixture/parent/alpha");
    let beta = Location::uri("sftp://fixture/parent/beta");
    harness.browser.navigate(parent.clone());
    harness.browser.descend(0, alpha.clone());
    harness
        .source
        .validation
        .take()
        .expect("initial validation")(Ok(()));
    harness.clear_changes();

    // A stale HoldId must not release a newer Pressed hold.
    let older = harness.hold();
    harness.browser.set_active_column(0);
    let newer = harness.hold();
    harness.release_pressed(older);
    assert_eq!(harness.current(), Some(alpha.clone()));
    assert!(harness.changes().is_empty());

    // Releasing the active Pressed hold settles to parent.
    harness.release_pressed(newer);
    assert_eq!(harness.current(), Some(parent.clone()));
    assert_eq!(harness.changes(), vec![Some(parent.clone())]);

    // release_pressed must not drop an Awaiting hold, while cancel clears it immediately.
    harness.browser.set_active_column(1);
    harness.clear_changes();
    let hold = harness.hold();
    harness.browser.set_active_column(0);
    harness.navigate(hold, 0, || harness.browser.descend(0, beta));
    let _pending = harness.source.validation.take().expect("beta validation");
    harness.release_pressed(hold);
    assert_eq!(harness.current(), Some(alpha));
    assert!(harness.changes().is_empty());

    harness.cancel();
    assert_eq!(harness.current(), Some(parent.clone()));
    assert_eq!(harness.changes(), vec![Some(parent)]);
}

#[test]
fn awaited_fallback_is_preserved_before_browser_has_an_active_location() {
    let source = Rc::new(HeldSource::default());
    let browser = Browser::new(source);
    let awaited = Location::local("/fixture/awaited");
    let mut tab_location = TabLocation::default();

    assert_eq!(
        tab_location.current(&browser, Some(&awaited)),
        Some(awaited.clone())
    );
    let hold = tab_location.hold(&browser, Some(&awaited));
    assert_eq!(tab_location.current(&browser, None), Some(awaited.clone()));
    tab_location.release_pressed(hold, &browser, Some(&awaited));
    assert_eq!(
        tab_location.current(&browser, Some(&awaited)),
        Some(awaited)
    );
}
