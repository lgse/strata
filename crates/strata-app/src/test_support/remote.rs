// SPDX-License-Identifier: MIT

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    ffi::OsString,
    future::Future,
    pin::Pin,
    rc::Rc,
    task::{Context, Poll, Waker},
};

use gio::prelude::*;
use strata_core::model::{EntryKind, FileEntry, Location, MetadataValue};
use strata_fs::{
    adapters::LocalFileSource,
    services::{
        DirectoryEvent, DirectoryRequest, FileSource, LoadHandle, LocationValidationError,
        Responsiveness,
    },
};

type HeldAnswers = Vec<Box<dyn FnOnce()>>;

/// Test `FileSource` that delegates local paths to [`LocalFileSource`] and simulates
/// unmounted or mountable remote URIs until marked mounted.
#[derive(Clone, Default)]
pub(crate) struct RemoteFileSource {
    mounted: Rc<RefCell<HashSet<String>>>,
    mountables: Rc<RefCell<HashSet<String>>>,
    validation_errors: Rc<RefCell<HashMap<String, LocationValidationError>>>,
    listings: Rc<RefCell<HashMap<String, Vec<FileEntry>>>>,
    writable: Rc<RefCell<HashMap<String, bool>>>,
    stalled: Rc<Cell<bool>>,
    held: Rc<RefCell<Option<HeldAnswers>>>,
    held_validations: Rc<RefCell<Option<HeldAnswers>>>,
}

impl RemoteFileSource {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn mark_mounted(&self, uri: &str) {
        let key = normalize(uri);
        self.validation_errors.borrow_mut().remove(&key);
        self.mounted.borrow_mut().insert(key);
    }

    pub(crate) fn mark_unmounted(&self, uri: &str) {
        self.mounted.borrow_mut().remove(&normalize(uri));
    }

    pub(crate) fn mark_mountable(&self, uri: &str) {
        self.mountables.borrow_mut().insert(normalize(uri));
    }

    pub(crate) fn set_validation_error(&self, location: &Location, error: LocationValidationError) {
        let key = normalize(location.uri_value().unwrap_or_default());
        self.validation_errors.borrow_mut().insert(key, error);
    }

    pub(crate) fn set_listing(&self, uri: &str, entries: Vec<FileEntry>) {
        self.listings.borrow_mut().insert(normalize(uri), entries);
    }

    pub(crate) fn set_writable(&self, uri: &str, writable: bool) {
        self.writable.borrow_mut().insert(normalize(uri), writable);
    }

    /// A stalled remote stops answering: reads fail, and not as a dropped mount.
    pub(crate) fn set_stalled(&self, stalled: bool) {
        self.stalled.set(stalled);
    }

    /// A listing asked for while held is answered on release, with what it found when asked.
    pub(crate) fn hold_listings(&self, hold: bool) {
        let released = self.held.replace(hold.then(Vec::new));
        for answer in released.into_iter().flatten() {
            answer();
        }
    }

    /// The same for checking a location.
    pub(crate) fn hold_validations(&self, hold: bool) {
        let released = self.held_validations.replace(hold.then(Vec::new));
        for answer in released.into_iter().flatten() {
            answer();
        }
    }

    fn listed(&self, request: &DirectoryRequest) -> Vec<DirectoryEvent> {
        let failed = |message: String, not_mounted| {
            vec![DirectoryEvent::Failed {
                request_id: request.id,
                message,
                refused: false,
                denied: false,
                not_mounted,
            }]
        };
        let key = normalize(request.location.uri_value().unwrap_or_default());
        if self.stalled.get() {
            return failed("Timed out".into(), false);
        }
        if !self.mounted.borrow().contains(&key) {
            return failed(strata_core::i18n::tr("The location is not mounted"), true);
        }
        let entries = self
            .listings
            .borrow()
            .get(&key)
            .cloned()
            .unwrap_or_default();
        let batch = (!entries.is_empty()).then_some(DirectoryEvent::Batch {
            request_id: request.id,
            entries,
        });
        let finished = DirectoryEvent::Finished {
            request_id: request.id,
            truncated: false,
            can_trash: Some(false),
            can_delete: Some(false),
        };
        let writable = DirectoryEvent::Writable {
            request_id: request.id,
            can_write: self.writable.borrow().get(&key).copied(),
        };
        [writable]
            .into_iter()
            .chain(batch)
            .chain([finished])
            .collect()
    }
}

fn remote_entry(location: Location, name: &str, kind: EntryKind) -> FileEntry {
    FileEntry {
        location,
        thumbnail_path: None,
        native_name: OsString::from(name),
        display_name: name.to_owned(),
        kind,
        size: MetadataValue::Unavailable,
        modified_unix_seconds: MetadataValue::Unavailable,
        created_unix_seconds: MetadataValue::Unavailable,
        recent_unix_seconds: MetadataValue::Unavailable,
        recent_uri: None,
        mode: MetadataValue::Unavailable,
        image_dimensions: MetadataValue::Unavailable,
        child_count: MetadataValue::Unavailable,
        duration_seconds: MetadataValue::Unavailable,
        listable: MetadataValue::Unavailable,
        is_hidden: false,
    }
}

pub(crate) fn remote_directory_entry(uri: &str, name: &str) -> FileEntry {
    remote_entry(Location::uri(uri), name, EntryKind::Directory)
}

pub(crate) fn remote_file_entry(location: Location, name: &str) -> FileEntry {
    remote_entry(location, name, EntryKind::File)
}

fn normalize(uri: &str) -> String {
    uri.trim_end_matches('/').to_owned()
}

impl FileSource for RemoteFileSource {
    fn validate_location(&self, location: &Location) -> Result<(), LocationValidationError> {
        if location.native_path().is_some() {
            return LocalFileSource.validate_location(location);
        }
        let key = normalize(location.uri_value().unwrap_or_default());
        if let Some(error) = self.validation_errors.borrow().get(&key).cloned() {
            Err(error)
        } else if self.mounted.borrow().contains(&key) {
            Ok(())
        } else if self.mountables.borrow().contains(&key) {
            Err(LocationValidationError::Mountable(location.clone()))
        } else {
            Err(LocationValidationError::NotMounted(location.clone()))
        }
    }

    fn validate_location_async(
        &self,
        location: Location,
        emit: Rc<dyn Fn(Result<(), LocationValidationError>)>,
    ) -> LoadHandle {
        if location.native_path().is_some() {
            return LocalFileSource.validate_location_async(location, emit);
        }
        let result = self.validate_location(&location);
        let mut held = self.held_validations.borrow_mut();
        match held.as_mut() {
            Some(held) => held.push(Box::new(move || emit(result))),
            None => {
                drop(held);
                emit(result);
            }
        }
        LoadHandle::new(|| {})
    }

    fn enumerate(&self, request: DirectoryRequest, emit: Rc<dyn Fn(DirectoryEvent)>) -> LoadHandle {
        if request.location.native_path().is_some() {
            return LocalFileSource.enumerate(request, emit);
        }
        let events = self.listed(&request);
        let answer = move || events.into_iter().for_each(|event| emit(event));
        let mut held = self.held.borrow_mut();
        match held.as_mut() {
            Some(held) => held.push(Box::new(answer)),
            None => {
                drop(held);
                answer();
            }
        }
        LoadHandle::new(|| {})
    }

    fn responsiveness(&self, location: &Location) -> Responsiveness {
        match self.stalled.get() && location.native_path().is_none() {
            true => Responsiveness::NotResponding,
            false => Responsiveness::Answering,
        }
    }

    fn follow_remote_mounts(
        &self,
        notify: Rc<dyn Fn(strata_fs::services::RemoteMountEvent)>,
    ) -> LoadHandle {
        strata_fs::adapters::remote_mounts::follow(notify)
    }
}

struct ReplyState {
    result: Option<gio::MountOperationResult>,
    waker: Option<Waker>,
}

pub(crate) struct ReplyFuture {
    state: Rc<RefCell<ReplyState>>,
    handler: Option<(gio::MountOperation, glib::SignalHandlerId)>,
}

impl Future for ReplyFuture {
    type Output = gio::MountOperationResult;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let mut state = self.state.borrow_mut();
        if let Some(result) = state.result.take() {
            Poll::Ready(result)
        } else {
            state.waker = Some(cx.waker().clone());
            Poll::Pending
        }
    }
}

impl Drop for ReplyFuture {
    fn drop(&mut self) {
        if let Some((op, handler)) = self.handler.take() {
            op.disconnect(handler);
        }
    }
}

/// Resolves with the next `reply` emitted on `op`, whether synchronous or asynchronous.
pub(crate) fn next_reply(op: &gio::MountOperation) -> ReplyFuture {
    let state = Rc::new(RefCell::new(ReplyState {
        result: None,
        waker: None,
    }));
    let sink = Rc::clone(&state);
    let handler = op.connect_reply(move |_, result| {
        let mut state = sink.borrow_mut();
        state.result = Some(result);
        if let Some(waker) = state.waker.take() {
            waker.wake();
        }
    });
    ReplyFuture {
        state,
        handler: Some((op.clone(), handler)),
    }
}
