// SPDX-License-Identifier: MIT

use std::cell::{Cell, RefCell};

use super::*;
use crate::app::browser::tests::support::{
    batch_event, entry_at, finish_event, loc, lock_async, observe_events, uri,
};
use crate::{
    model::{EntryKind, Location, ViewPreferences},
    services::{DirectoryRequest, FileSource, LoadHandle, LocationValidationError},
};

#[derive(Default)]
struct PendingSource {
    last_request: Cell<Option<RequestId>>,
}

impl FileSource for PendingSource {
    fn validate_location(&self, _: &Location) -> Result<(), LocationValidationError> {
        Ok(())
    }
    fn enumerate(&self, req: DirectoryRequest, _: Rc<dyn Fn(DirectoryEvent)>) -> LoadHandle {
        self.last_request.set(Some(req.id));
        LoadHandle::new(|| {})
    }
}

pub(super) struct Fixture {
    pub(super) browser: Rc<Browser>,
    pub(super) events: Rc<RefCell<Vec<BrowserEvent>>>,
    pub(super) location: Location,
    source: Rc<PendingSource>,
}

impl Fixture {
    pub(super) fn new(location: Location) -> Self {
        let source = Rc::new(PendingSource::default());
        let browser = Browser::new(source.clone());
        let events = observe_events(&browser);
        browser.navigate(location.clone());
        events.borrow_mut().clear();
        Self {
            browser,
            events,
            location,
            source,
        }
    }

    pub(super) fn request(&self) -> RequestId {
        self.browser
            .state
            .borrow()
            .request_id_for_depth(0)
            .expect("ok")
    }

    pub(super) fn entry(&self, name: &str) -> FileEntry {
        FileEntry {
            is_hidden: name.starts_with('.'),
            ..entry_at(
                self.location.child(std::ffi::OsStr::new(name)).expect("ok"),
                EntryKind::File,
            )
        }
    }

    pub(super) fn batch(&self, entries: Vec<FileEntry>) {
        self.browser
            .handle_directory_event(batch_event(self.request(), entries));
    }

    pub(super) fn finish(&self) {
        self.browser
            .handle_directory_event(finish_event(self.request()));
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.browser.clear_observer();
        self.browser.cancel_deferred_work();
    }
}

fn failed_ev(request_id: RequestId, msg: &str) -> DirectoryEvent {
    DirectoryEvent::Failed {
        request_id,
        message: msg.into(),
        refused: false,
        denied: false,
        not_mounted: false,
    }
}

#[test]
fn native_and_remote_loading_capabilities_stale_filtering_failures_and_peek() {
    let _g = lock_async();

    for location in [loc("/fixture"), uri("sftp://example.test/fixture")] {
        let f = Fixture::new(location.clone());
        f.batch(vec![f.entry("entry")]);
        f.browser.handle_directory_event(DirectoryEvent::Finished {
            request_id: f.request(),
            truncated: true,
            can_trash: Some(false),
            can_delete: Some(true),
        });
        let col = f.browser.column_snapshot(0).expect("ok");
        assert_eq!((col.count, col.loading, col.truncated), (1, false, true));
        assert_eq!(f.browser.can_trash_at(0), Some(false));
        assert_eq!(f.browser.can_delete_at(0), Some(true));
        for can_write in [Some(false), None] {
            f.browser.handle_directory_event(DirectoryEvent::Writable {
                request_id: f.request(),
                can_write,
            });
            assert_eq!(f.browser.can_write_to(&location), can_write);
        }
        assert!(matches!(
            f.events.borrow().last(),
            Some(BrowserEvent::LoadFinished {
                depth: 0,
                truncated: true,
                kept: false,
            })
        ));

        // Completed request ignores late batch/finish, retains failure transition.
        f.events.borrow_mut().clear();
        f.batch(vec![f.entry("late")]);
        f.finish();
        assert!(
            f.events.borrow().is_empty() && f.browser.column_snapshot(0).expect("ok").count == 1
        );
        f.browser
            .handle_directory_event(failed_ev(f.request(), "err"));
        assert!(matches!(
            f.events.borrow().as_slice(),
            [BrowserEvent::LoadFailed { depth: 0, .. }]
        ));

        // Stale request events are ignored after navigation.
        let f = Fixture::new(location.clone());
        let old = f.request();
        f.batch(vec![f.entry("discarded")]);
        f.browser.navigate(loc("/replacement"));
        f.events.borrow_mut().clear();
        for ev in [
            batch_event(old, vec![f.entry("late")]),
            DirectoryEvent::MetadataIncomplete { request_id: old },
            DirectoryEvent::Finished {
                request_id: old,
                truncated: true,
                can_trash: Some(false),
                can_delete: Some(false),
            },
            failed_ev(old, "late"),
        ] {
            f.browser.handle_directory_event(ev);
        }
        assert!(f.events.borrow().is_empty() && f.browser.staging.borrow().is_empty());
        assert!(f.browser.remote.borrow().has_no_work());
        f.finish();
        assert!(!f.browser.column_snapshot(0).expect("ok").loading);

        // Completion observers can navigate reentrantly.
        let f = Fixture::new(location);
        let weak = Rc::downgrade(&f.browser);
        f.browser.observe(move |e| {
            if matches!(e, BrowserEvent::LoadFinished { .. }) {
                weak.upgrade().expect("ok").navigate(loc("/replacement"));
            }
        });
        f.batch(vec![f.entry("entry")]);
        f.finish();
        let col = f.browser.column_snapshot(0).expect("ok");
        assert_eq!(
            (col.location, col.loading, col.count),
            (loc("/replacement"), true, 0)
        );
    }

    // Native failure discards staged entries without publishing.
    let f = Fixture::new(loc("/fixture"));
    f.browser
        .handle_directory_event(DirectoryEvent::MetadataIncomplete {
            request_id: f.request(),
        });
    f.batch(vec![f.entry("partial")]);
    assert!(f.browser.staging.borrow()[&0].metadata_incomplete);
    f.browser
        .handle_directory_event(failed_ev(f.request(), "load failed"));
    assert!(f.browser.staging.borrow().is_empty() && f.browser.sorting.borrow().is_empty());
    assert!(f.browser.staged_publishes.borrow().is_empty());
    assert_eq!(
        f.browser.column_snapshot(0).expect("ok").error.as_deref(),
        Some("load failed")
    );

    // Peek keeps hidden filtering and terminals separate from columns.
    for show_hidden in [false, true] {
        let f = Fixture::new(loc("/fixture"));
        f.finish();
        f.browser.apply_default_preferences(ViewPreferences {
            show_hidden,
            ..f.browser.preferences()
        });
        f.browser.begin_peek(0, loc("/fixture/peek"));
        let id = f.source.last_request.get().expect("ok");
        f.events.borrow_mut().clear();
        f.browser.handle_directory_event(batch_event(
            id,
            vec![f.entry(".hidden"), f.entry("visible")],
        ));
        f.browser.handle_directory_event(DirectoryEvent::Finished {
            request_id: id,
            truncated: true,
            can_trash: None,
            can_delete: None,
        });
        assert!(matches!(
            f.events.borrow().as_slice(),
            [BrowserEvent::PeekEntriesAdded { entries }, BrowserEvent::PeekFinished]
            if entries.len() == 1 + usize::from(show_hidden)
        ));
        assert!(f.browser.staging.borrow().is_empty());
        assert_eq!(f.browser.column_snapshot(0).expect("ok").count, 0);
    }
}
