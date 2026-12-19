// SPDX-License-Identifier: MIT

use crate::App;
use std::collections::{HashSet, VecDeque};
use strata_core::model::{FileEntry, Location};
use strata_fs::adapters::query_file_entry;

#[derive(Default)]
pub(super) struct Pending {
    next: u64,
    queue: VecDeque<Batch>,
}

struct Batch {
    id: u64,
    reserved: HashSet<Location>,
    task: glib::JoinHandle<()>,
    ready: Option<Vec<FileEntry>>,
}

impl Pending {
    pub(super) fn any(&self) -> bool {
        !self.queue.is_empty()
    }

    pub(super) fn clear(&mut self) -> bool {
        let was_pending = self.any();
        for batch in self.queue.drain(..) {
            batch.task.abort();
        }
        was_pending
    }

    pub(super) fn forget(&mut self, moved: &[Location]) {
        let moved = moved.iter().cloned().collect();
        for batch in &mut self.queue {
            batch
                .reserved
                .retain(|loc| !super::has_ancestor(loc, &moved) && !moved.contains(loc));
        }
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        self.clear();
    }
}

pub(super) fn enqueue(app: &mut App, locations: Vec<Location>) {
    let later = app.shelf.later.downgrade();
    let pending = &mut app.shelf.pending;
    pending.next += 1;
    let id = pending.next;
    let reserved = locations.iter().cloned().collect();
    let task = glib::MainContext::default().spawn_local(async move {
        let mut entries = Vec::new();
        for location in locations {
            if let Ok(entry) = query_file_entry(location).await {
                entries.push(entry);
            }
        }
        if let Some(later) = later.upgrade() {
            later.then(move |app, _| finish(app, id, entries));
            crate::host::queues::wake_pending();
        }
    });
    pending.queue.push_back(Batch {
        id,
        reserved,
        task,
        ready: None,
    });
}

fn finish(app: &mut App, id: u64, entries: Vec<FileEntry>) -> bool {
    // Empty removes the reservation even when this reply is already in the window queue.
    let Some(batch) = app.shelf.pending.queue.iter_mut().find(|b| b.id == id) else {
        return false;
    };
    batch.ready = Some(entries);
    while app
        .shelf
        .pending
        .queue
        .front()
        .is_some_and(|b| b.ready.is_some())
    {
        let Some(batch) = app.shelf.pending.queue.pop_front() else {
            break;
        };
        let entries = batch
            .ready
            .unwrap_or_default()
            .into_iter()
            .filter(|e| batch.reserved.contains(&e.location))
            .collect();
        super::add(app, entries);
    }
    true
}
