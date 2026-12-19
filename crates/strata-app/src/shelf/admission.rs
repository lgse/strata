// SPDX-License-Identifier: MIT

use crate::{App, shell, slots::TabKey};
use gio::prelude::CancellableExt;
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet, VecDeque},
    rc::Rc,
    time::Duration,
};
use strata_core::model::{FileEntry, Location};
use strata_fs::{
    adapters::{mount_lanes, probes, query_file_entry},
    services::{ExpectedSources, Proof},
};

#[derive(Default)]
pub(super) struct Pending {
    queue: VecDeque<Batch>,
}

struct Batch {
    id: u64,
    reserved: Reservations,
    task: glib::JoinHandle<()>,
    cancel: gio::Cancellable,
    ready: Option<Vec<Candidate>>,
    tab: TabKey,
}

impl Drop for Batch {
    fn drop(&mut self) {
        self.cancel.cancel();
        self.task.abort();
    }
}

// The worker and the window share reservations until the result reaches the inbox.
// Only an unlisted entry needs its own cancellable, while reading its metadata.
type Reservations = Rc<RefCell<HashMap<Location, Reservation>>>;

struct Reservation {
    hint: Option<FileEntry>,
    key: Option<Location>,
    lookup: Option<gio::Cancellable>,
}

impl Drop for Reservation {
    fn drop(&mut self) {
        if let Some(cancel) = &self.lookup {
            cancel.cancel();
        }
    }
}

impl Pending {
    pub(super) fn contains(&self, loc: &Location) -> bool {
        self.queue
            .iter()
            .any(|b| b.reserved.borrow().contains_key(loc))
    }

    pub(super) fn any(&self) -> bool {
        !self.queue.is_empty()
    }

    pub(super) fn clear(&mut self) -> bool {
        let was_pending = self.any();
        self.queue.clear();
        was_pending
    }

    pub(super) fn forget(&mut self, moved: &super::Departures) -> bool {
        let mut changed = false;
        self.queue.retain(|batch| {
            let mut reserved = batch.reserved.borrow_mut();
            let before = reserved.len();
            reserved.retain(|loc, entry| {
                !moved.affects(loc, batch.id)
                    && entry
                        .key
                        .as_ref()
                        .is_none_or(|key| !moved.affects(key, batch.id))
            });
            changed |= before != reserved.len();
            !reserved.is_empty()
        });
        changed
    }

    pub(super) fn ready(&self) -> bool {
        self.queue
            .front()
            .is_some_and(|batch| batch.ready.is_some())
    }

    #[cfg(test)]
    pub(super) fn finished(&self, loc: &Location) -> bool {
        self.queue.iter().any(|batch| {
            batch.reserved.borrow().contains_key(loc) && batch.task.source().is_destroyed()
        })
    }
}

type Candidate = (FileEntry, probes::Source);

pub(super) struct Metadata<F> {
    pub(super) query: F,
    pub(super) budget: Duration,
}

impl<F: AsyncFn(Location) -> Result<FileEntry, glib::Error>> Metadata<F> {
    async fn lookup(
        &self,
        loc: &Location,
        source: &probes::Source,
        reserved: &Reservations,
    ) -> Option<FileEntry> {
        let cancel = reserved
            .borrow_mut()
            .get_mut(loc)?
            .lookup
            .insert(gio::Cancellable::new())
            .clone();
        let work = async {
            let entry = (self.query)(loc.clone()).await.ok()?;
            let check = probes::sources(std::slice::from_ref(loc), &cancel)
                .await
                .pop()?
                .ok()?;
            match source.expected.proof(&check.expected) {
                Proof::Same => Some(entry),
                // Only a reference already limited to inspection may lack proof.
                // Keep the first probe: it cannot authorize a transfer.
                Proof::Unproven if !source.expected.verified() => Some(entry),
                Proof::Different | Proof::Unproven => None,
            }
        };
        let result = gio::CancellableFuture::new(work, cancel.clone()).await;
        reserved.borrow_mut().get_mut(loc)?.lookup = None;
        result.ok().flatten()
    }

    async fn resolve(
        self,
        mut locations: Vec<Location>,
        reserved: Reservations,
        expected: Option<ExpectedSources>,
        cancel: gio::Cancellable,
    ) -> Vec<Candidate> {
        locations.retain(|loc| reserved.borrow().contains_key(loc));
        let answers = probes::sources(&locations, &cancel).await;
        let mut sources: Vec<_> = locations
            .into_iter()
            .zip(answers)
            .filter_map(|(loc, result)| {
                let mut source = result.ok()?;
                if let Some(guards) = &expected
                    && guards.get(&loc)?.proof(&source.expected) != Proof::Same
                {
                    return None;
                }
                let mut held = reserved.borrow_mut();
                let reservation = held.get_mut(&loc)?;
                if source.expected.key != loc {
                    reservation.key = Some(source.expected.key.clone());
                }
                source.entry = source.entry.or(reservation.hint.take());
                Some((loc, source))
            })
            .collect();

        // A single deadline covers all follow-up queries and identity rechecks.
        // Dropping the query cancels its GIO work. Keep completed and listed entries.
        let _ = glib::future_with_timeout(self.budget, async {
            for (loc, source) in &mut sources {
                if source.entry.is_none() {
                    source.entry = self.lookup(loc, source, &reserved).await;
                }
            }
        })
        .await;
        sources.into_iter().filter_map(candidate).collect()
    }
}

fn candidate((loc, mut source): (Location, probes::Source)) -> Option<Candidate> {
    let entry = source.entry.take()?;
    (entry.location == loc
        && entry.is_symbolic_link() == source.expected.link
        && (entry.is_directory() && !entry.is_symbolic_link()) == source.expected.folder)
        .then_some((entry, source))
}

pub(super) fn enqueue(
    app: &mut App,
    offered: Vec<(Location, Option<FileEntry>)>,
    expected: Option<ExpectedSources>,
) -> bool {
    enqueue_with(
        app,
        offered,
        expected,
        Metadata {
            query: query_file_entry,
            budget: mount_lanes::NOT_RESPONDING_AFTER,
        },
    )
}

pub(super) fn enqueue_with(
    app: &mut App,
    offered: Vec<(Location, Option<FileEntry>)>,
    expected: Option<ExpectedSources>,
    metadata: Metadata<impl AsyncFn(Location) -> Result<FileEntry, glib::Error> + 'static>,
) -> bool {
    if app.browser.is_chooser_mode() {
        return false;
    }
    let tab = shell::tabs::shown_tab(app);
    let later = app.shelf.later.downgrade();
    let pending = &mut app.shelf.pending;
    let mut reserved = HashMap::new();
    let mut locations = Vec::new();
    let staged: HashSet<_> = app.shelf.items.iter().map(|i| &i.entry.location).collect();
    for (loc, hint) in offered {
        if crate::clipboard::paths::is_trash(&loc)
            || pending.contains(&loc)
            || staged.contains(&loc)
            || reserved.contains_key(&loc)
        {
            continue;
        }
        reserved.insert(
            loc.clone(),
            Reservation {
                hint,
                key: None,
                lookup: None,
            },
        );
        locations.push(loc);
    }
    if locations.is_empty() {
        return false;
    }
    let id = super::next_admission();
    let cancel = gio::Cancellable::new();
    let worker = cancel.clone();
    let reserved = Rc::new(RefCell::new(reserved));
    let held = Rc::clone(&reserved);
    let task = glib::MainContext::default().spawn_local(async move {
        let entries = metadata.resolve(locations, held, expected, worker).await;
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
    drain(app, tx)
}

pub(super) fn drain(app: &mut App, tx: &mut rune::Tx) -> bool {
    let ready = app.shelf.pending.ready();
    while app.shelf.pending.ready() {
        let Some(mut batch) = app.shelf.pending.queue.pop_front() else {
            break;
        };
        let reserved = batch.reserved.borrow();
        let items: Vec<_> = batch
            .ready
            .take()
            .unwrap_or_default()
            .into_iter()
            .filter(|(e, _)| reserved.contains_key(&e.location))
            .map(|(entry, source)| {
                super::Item::new(
                    (batch.id, shell::fresh_id(app)),
                    shell::id_of(app, &entry.location),
                    entry,
                    source,
                )
            })
            .collect();
        let failed = items.len() < reserved.len();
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
    ready
}
