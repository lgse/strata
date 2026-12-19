// SPDX-License-Identifier: MIT

use crate::{App, shell, slots::TabKey};
use gio::prelude::CancellableExt;
use std::collections::HashMap;
use std::collections::{HashSet, VecDeque};
use strata_core::model::{FileEntry, Location};
use strata_fs::adapters::query_file_entry;
use strata_fs::{
    adapters::probes,
    services::{ExpectedSources, Proof},
};

#[derive(Default)]
pub(super) struct Pending {
    next: u64,
    queue: VecDeque<Batch>,
}

struct Batch {
    id: u64,
    reserved: HashSet<Location>,
    task: glib::JoinHandle<()>,
    ready: Option<Vec<Candidate>>,
    tab: TabKey,
    cancel: gio::Cancellable,
}

impl Pending {
    pub(super) fn contains(&self, loc: &Location) -> bool {
        self.queue.iter().any(|b| b.reserved.contains(loc))
    }
    pub(super) fn any(&self) -> bool {
        !self.queue.is_empty()
    }

    pub(super) fn clear(&mut self) -> bool {
        let was_pending = self.any();
        for batch in self.queue.drain(..) {
            batch.cancel.cancel();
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

type Candidate = (FileEntry, probes::Source);

async fn resolve(
    locations: Vec<Location>,
    mut hints: HashMap<Location, FileEntry>,
    expected: Option<ExpectedSources>,
    cancel: gio::Cancellable,
) -> Vec<Candidate> {
    let answers = probes::sources(&locations, &cancel).await;
    let mut entries = Vec::new();
    for (loc, result) in locations.into_iter().zip(answers) {
        let Ok(mut source) = result else {
            continue;
        };
        if let Some(guards) = &expected
            && !guards
                .get(&loc)
                .is_some_and(|old| old.proof(&source.expected) == Proof::Same)
        {
            continue;
        }
        let entry = if let Some(entry) = source.entry.take().or_else(|| hints.remove(&loc)) {
            entry
        } else {
            let Ok(entry) = query_file_entry(loc.clone()).await else {
                continue;
            };
            let Some(Ok(check)) = probes::sources(std::slice::from_ref(&loc), &cancel)
                .await
                .pop()
            else {
                continue;
            };
            if check.expected.proof(&source.expected) != Proof::Same {
                continue;
            }
            entry
        };
        if entry.location == loc
            && entry.is_symbolic_link() == source.expected.link
            && (entry.is_directory() && !entry.is_symbolic_link()) == source.expected.folder
        {
            entries.push((entry, source));
        }
    }
    entries
}

pub(super) fn enqueue(
    app: &mut App,
    offered: Vec<(Location, Option<FileEntry>)>,
    expected: Option<ExpectedSources>,
) -> bool {
    if app.browser.is_chooser_mode() {
        return false;
    }
    let tab = shell::tabs::shown_tab(app);
    let later = app.shelf.later.downgrade();
    let pending = &mut app.shelf.pending;
    let mut reserved = HashSet::new();
    let mut hints = HashMap::new();
    let mut locations = Vec::new();
    for (loc, hint) in offered {
        if crate::clipboard::paths::is_trash(&loc)
            || pending.contains(&loc)
            || app.shelf.items.iter().any(|i| i.entry.location == loc)
            || !reserved.insert(loc.clone())
        {
            continue;
        }
        if let Some(entry) = hint {
            hints.insert(loc.clone(), entry);
        }
        locations.push(loc);
    }
    if locations.is_empty() {
        return false;
    }
    pending.next += 1;
    let id = pending.next;
    let cancel = gio::Cancellable::new();
    let worker = cancel.clone();
    let task = glib::MainContext::default().spawn_local(async move {
        let entries = resolve(locations, hints, expected, worker).await;
        if let Some(later) = later.upgrade() {
            later.then(move |app, tx| finish(app, id, entries, tx));
            crate::host::queues::wake_pending();
        }
    });
    pending.queue.push_back(Batch {
        id,
        tab,
        reserved,
        task,
        cancel,
        ready: None,
    });
    true
}

fn finish(app: &mut App, id: u64, entries: Vec<Candidate>, tx: &mut rune::Tx) -> bool {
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
        if batch.reserved.is_empty() {
            continue;
        }
        let items: Vec<_> = batch
            .ready
            .unwrap_or_default()
            .into_iter()
            .filter(|(e, _)| batch.reserved.contains(&e.location))
            .map(|(entry, source)| {
                super::Item::new(
                    shell::fresh_id(app),
                    shell::id_of(app, &entry.location),
                    entry,
                    source,
                )
            })
            .collect();
        let failed = items.len() < batch.reserved.len();
        let added = app.shelf.add_items(items);
        if added > 0 {
            app.shelf.changed();
        }
        if batch.tab == shell::tabs::shown_tab(app) {
            if failed {
                super::unavailable(app);
            } else {
                super::keys::flash_added(app, super::Added { added, refused: 0 }, tx);
            }
        }
    }
    true
}
