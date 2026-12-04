// SPDX-License-Identifier: MIT

use std::task::{Poll, Waker};

use super::*;
use crate::test_support::MainContextGuard;

pub(super) type Events = Rc<RefCell<Vec<DirectoryEvent>>>;
pub(super) type Changes = Rc<RefCell<Vec<DirectoryChange>>>;
pub(super) type FinishedFlags = (bool, Option<bool>, Option<bool>);

pub(super) fn serial() -> MainContextGuard<'static> {
    ASYNC_MAIN_CONTEXT_DEFAULT.lock().expect("async lock")
}

pub(super) fn drain_until(done: impl Fn() -> bool) {
    let ctx = glib::MainContext::default();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !done() && Instant::now() < deadline {
        ctx.iteration(false);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(done(), "awaited event timed out");
}

pub(super) fn directory_request(location: Location) -> DirectoryRequest {
    DirectoryRequest {
        id: RequestId(1),
        location,
        batch_size: 64,
        include_metadata: false,
        max_entries: 100,
        time_budget: Duration::from_secs(10),
        background: false,
    }
}

pub(super) fn metadata_request(entries: Vec<Location>) -> MetadataRequest {
    MetadataRequest {
        id: RequestId(1),
        entries,
        full: false,
        include_icon_details: false,
        time_budget: Duration::from_secs(10),
    }
}

fn ends_load(e: &DirectoryEvent) -> bool {
    matches!(
        e,
        DirectoryEvent::Finished { .. } | DirectoryEvent::Failed { .. }
    )
}

pub(super) fn run_until(
    _serial: &MainContextGuard<'_>,
    ends: fn(&DirectoryEvent) -> bool,
    start: impl FnOnce(Rc<dyn Fn(DirectoryEvent)>) -> LoadHandle,
) -> Vec<DirectoryEvent> {
    glib::MainContext::default().block_on(async move {
        let events: Events = Rc::default();
        let waker: Rc<RefCell<Option<Waker>>> = Rc::default();
        let (collected, cw) = (events.clone(), waker.clone());
        let handle = start(Rc::new(move |e| {
            let done = ends(&e);
            collected.borrow_mut().push(e);
            if done && let Some(w) = cw.borrow_mut().take() {
                w.wake();
            }
        }));
        std::future::poll_fn(|cx| {
            if events.borrow().iter().any(ends) {
                Poll::Ready(())
            } else {
                *waker.borrow_mut() = Some(cx.waker().clone());
                Poll::Pending
            }
        })
        .await;
        drop(handle);
        events.borrow().clone()
    })
}

pub(super) fn run_enumerate(request: DirectoryRequest) -> Vec<DirectoryEvent> {
    run_until(&serial(), ends_load, |emit| {
        LocalFileSource.enumerate(request, emit)
    })
}

pub(super) fn run_fill(request: MetadataRequest) -> Vec<DirectoryEvent> {
    run_until(
        &serial(),
        |e| matches!(e, DirectoryEvent::MetadataFinished { .. }),
        |emit| LocalFileSource.fill_metadata(request, emit),
    )
}

pub(super) fn batched_entries(events: &[DirectoryEvent]) -> Vec<FileEntry> {
    events
        .iter()
        .filter_map(|e| match e {
            DirectoryEvent::Batch { entries, .. } => Some(entries.iter().cloned()),
            _ => None,
        })
        .flatten()
        .collect()
}

pub(super) fn finished_flags(events: &[DirectoryEvent]) -> Option<FinishedFlags> {
    events.iter().find_map(|e| match e {
        DirectoryEvent::Finished {
            truncated,
            can_trash,
            can_delete,
            ..
        } => Some((*truncated, *can_trash, *can_delete)),
        _ => None,
    })
}

pub(super) fn failure_message(events: &[DirectoryEvent]) -> Option<&str> {
    events.iter().find_map(|e| match e {
        DirectoryEvent::Failed { message, .. } => Some(message.as_str()),
        _ => None,
    })
}

pub(super) fn fill_outcome(events: &[DirectoryEvent]) -> Option<MetadataOutcome> {
    events.iter().find_map(|e| match e {
        DirectoryEvent::MetadataFinished { outcome, .. } => Some(*outcome),
        _ => None,
    })
}

pub(super) fn filled_updates(events: &[DirectoryEvent]) -> impl Iterator<Item = &MetadataUpdate> {
    events
        .iter()
        .filter_map(|e| match e {
            DirectoryEvent::MetadataFilled { updates, .. } => Some(updates.iter()),
            _ => None,
        })
        .flatten()
}

pub(super) fn recorder(events: &Events) -> Rc<dyn Fn(DirectoryEvent)> {
    let events = events.clone();
    Rc::new(move |e| events.borrow_mut().push(e))
}

pub(super) fn load_into(events: &Events, root: &Path, id: u64) -> LoadHandle {
    LocalFileSource.enumerate(
        DirectoryRequest {
            id: RequestId(id),
            time_budget: Duration::from_secs(30),
            ..directory_request(Location::local(root))
        },
        recorder(events),
    )
}

pub(super) fn outcome_of(events: &Events, id: u64) -> Option<Result<usize, String>> {
    let events = events.borrow();
    let listed = events
        .iter()
        .filter_map(|e| match e {
            DirectoryEvent::Batch {
                request_id,
                entries,
            } if request_id.0 == id => Some(entries.len()),
            _ => None,
        })
        .sum();
    events.iter().find_map(|e| match e {
        DirectoryEvent::Finished { request_id, .. } if request_id.0 == id => Some(Ok(listed)),
        DirectoryEvent::Failed {
            request_id,
            message,
            ..
        } if request_id.0 == id => Some(Err(message.clone())),
        _ => None,
    })
}

pub(super) fn folder_identity(folder: &Path) -> Result<ItemIdentity, String> {
    let stamp = crate::adapters::local_operations::folder_stamp(folder, false)
        .map_err(|e| e.to_string())?;
    directory_stamp(folder, &stamp, SystemTime::now())
        .identity
        .ok_or_else(|| "no identity".into())
}
