// SPDX-License-Identifier: MIT

#[cfg(test)]
pub(super) mod tests;

use super::{Item, Shelf, drawer, measure::Size};
use crate::{App, slots::Later};
use gio::prelude::CancellableExt;
use std::{
    cell::Cell,
    collections::{HashMap, HashSet, VecDeque},
    rc::Rc,
};
use strata_components::contract::EntryId;
use strata_core::model::{Location, MetadataValue};
use strata_fs::{
    adapters::{self, Watched, probes},
    services::{LoadHandle, Proof},
};

const MAX_WATCHES: usize = 64;
// Match probes::sources' worker limit, reserving one slot for native work.
const MAX_CHECKS: usize = 8;

type Batch = HashMap<EntryId, Location>;
type BatchAnswers = HashMap<EntryId, Result<probes::Source, probes::SourceError>>;

#[derive(Default)]
pub(super) struct Refresh {
    watches: HashMap<Location, LoadHandle>,
    running: HashMap<Location, LoadHandle>,
    waiting: VecDeque<Location>,
    dirty: HashMap<Location, Batch>,
    // Includes queued and in-flight rows until their latest check returns.
    checking: HashMap<EntryId, Location>,
    // Enter probes can overlap the otherwise serial refreshes for a row.
    sequence: u64,
    published: HashMap<EntryId, u64>,
}

impl Refresh {
    pub(super) fn begin_probe(&mut self) -> u64 {
        self.sequence += 1;
        self.sequence
    }

    fn request(&mut self, item: &Item) {
        let location = &item.entry.location;
        // A native probe shares an open directory across siblings. Each URI
        // has its own GIO query, even when two URIs have the same parent.
        let key = location
            .native_path()
            .and_then(|path| path.parent())
            .map(Location::local)
            .unwrap_or_else(|| location.clone());
        self.checking.insert(item.id, key.clone());
        let batch = self.dirty.entry(key.clone()).or_default();
        if batch.is_empty() {
            self.waiting.push_back(key);
        }
        batch.insert(item.id, location.clone());
    }

    fn retain_items(&mut self, items: &[Item]) {
        if self.checking.is_empty() && self.published.is_empty() {
            return;
        }
        let live: HashSet<_> = items.iter().map(|item| item.id).collect();
        self.published.retain(|id, _| live.contains(id));
        self.checking.retain(|id, _| live.contains(id));
        self.dirty.retain(|_, batch| {
            batch.retain(|id, _| live.contains(id));
            !batch.is_empty()
        });
        self.waiting.retain(|key| self.dirty.contains_key(key));
        self.running
            .retain(|key, _| self.checking.values().any(|queued| queued == key));
    }

    fn next(&mut self) -> Option<(Location, Batch)> {
        if self.running.len() >= MAX_CHECKS {
            return None;
        }
        let reserve_native = self.running.len() == MAX_CHECKS - 1
            && self.running.keys().all(|key| key.native_path().is_none());
        let index = self.waiting.iter().position(|key| {
            (!reserve_native || key.native_path().is_some()) && !self.running.contains_key(key)
        })?;
        let key = self.waiting.remove(index)?;
        let batch = self.dirty.remove(&key)?;
        Some((key, batch))
    }

    fn finish(&mut self, key: &Location, mut answers: BatchAnswers) -> BatchAnswers {
        self.running.remove(key);
        let pending = self.dirty.get(key);
        // Probes for a row finish in order. Publish each sample even under
        // continuous writes, but keep the drag blocked until its last check.
        answers.retain(|id, _| {
            if pending.is_some_and(|batch| batch.contains_key(id)) {
                self.checking.contains_key(id)
            } else {
                self.checking.remove(id).is_some()
            }
        });
        answers
    }
}

fn watch(later: &Later<App>, parent: &Location) -> LoadHandle {
    let weak = later.downgrade();
    let parent_key = parent.clone();
    let queued = Rc::new(Cell::new(false));
    let request = move || {
        if queued.replace(true) {
            return;
        }
        if let Some(later) = weak.upgrade() {
            let parent = parent_key.clone();
            let queued = queued.clone();
            later.then(move |app, _| {
                queued.set(false);
                app.shelf.refresh_parent(&parent);
                false
            });
            crate::host::queues::wake_pending();
        }
    };
    let live = request.clone();
    adapters::watch(parent, Watched::Folder, move |_, _| request(), live)
}

impl Shelf {
    pub(super) fn sync_watches(&mut self) {
        let parents: HashSet<_> = self
            .items
            .iter()
            .filter_map(|item| item.entry.location.parent())
            .collect();
        self.refresh.watches.retain(|p, _| parents.contains(p));
        for parent in parents {
            if self.refresh.watches.len() >= MAX_WATCHES {
                break;
            }
            self.refresh
                .watches
                .entry(parent.clone())
                .or_insert_with(|| watch(&self.later, &parent));
        }
        self.refresh.retain_items(&self.items);
        self.start_refresh();
    }

    pub(super) fn refresh_parent(&mut self, parent: &Location) {
        for item in &self.items {
            if item.entry.location.parent().as_ref() == Some(parent) {
                self.refresh.request(item);
            }
        }
        self.start_refresh();
    }

    pub(super) fn checking(&self, id: EntryId) -> bool {
        self.refresh.checking.contains_key(&id)
            || self.revealing.as_ref().is_some_and(|(row, _)| *row == id)
    }

    /// Even a refused drag cancels navigation. Keep the source blocked on
    /// retry until a regular refresh has checked it without navigating.
    pub(super) fn supersede_reveal(&mut self) {
        if let Some((id, _)) = self.revealing.take()
            && let Some(item) = self.items.iter().find(|item| item.id == id)
        {
            self.refresh.request(item);
            self.start_refresh();
        }
    }

    fn start_refresh(&mut self) {
        while let Some((key, batch)) = self.refresh.next() {
            let handle = self.probe(key.clone(), batch);
            self.refresh.running.insert(key, handle);
        }
    }

    fn probe(&mut self, key: Location, batch: Batch) -> LoadHandle {
        let check = self.refresh.begin_probe();
        let (ids, locations): (Vec<_>, Vec<_>) = batch.into_iter().unzip();
        let later = self.later.downgrade();
        let cancel = gio::Cancellable::new();
        let worker = cancel.clone();
        let task = glib::MainContext::default().spawn_local(async move {
            #[cfg(test)]
            tests::before_probe(&locations).await;
            let results = probes::sources(&locations, &worker).await;
            if let Some(later) = later.upgrade() {
                later.then(move |app, tx| {
                    // The handle can expire after the worker posts its reply.
                    if worker.is_cancelled() {
                        return false;
                    }
                    let focused = drawer::has_keys(app, tx);
                    let shelf = &mut app.shelf;
                    let mut answers = shelf
                        .refresh
                        .finish(&key, ids.into_iter().zip(results).collect());
                    answers.retain(|&id, _| shelf.accept_probe(id, check));
                    let changed = !answers.is_empty() && shelf.apply_sources(answers);
                    shelf.start_refresh();
                    if changed && focused && shelf.items.is_empty() {
                        drawer::keep_keys(app, tx);
                    }
                    changed
                });
                crate::host::queues::wake_pending();
            }
        });
        LoadHandle::new(move || {
            cancel.cancel();
            task.abort();
        })
    }

    /// Remember which answer won only while another check can still reply.
    pub(super) fn accept_probe(&mut self, id: EntryId, check: u64) -> bool {
        let previous = self.refresh.published.remove(&id).unwrap_or_default();
        if self.checking(id) {
            self.refresh.published.insert(id, previous.max(check));
        }
        check > previous
    }

    pub(super) fn apply_sources(&mut self, mut answers: BatchAnswers) -> bool {
        let mut remeasure = false;
        let mut updated = false;
        self.items.retain_mut(|item| {
            let Some(answer) = answers.remove(&item.id) else {
                return true;
            };
            let (verified, size) = (item.verified, item.size);
            let keep = item.update_source(answer);
            let status_changed = verified != item.verified;
            remeasure |= !keep || (item.folder && status_changed);
            updated |= status_changed || size != item.size;
            keep
        });
        if remeasure {
            self.changed();
        } else if updated {
            // File checks supply their own size. Leave watches and unrelated folder walks alone.
            self.recalculate_total();
            self.sync_rows();
        }
        remeasure || updated
    }
}

impl Item {
    fn update_source(&mut self, answer: Result<probes::Source, probes::SourceError>) -> bool {
        if matches!(answer, Err(probes::SourceError::Missing)) {
            return false;
        }
        let proof = answer
            .as_ref()
            .map_or(Proof::Unproven, |now| self.expected.proof(&now.expected));
        if proof == Proof::Different {
            return false;
        }
        let was_verified = self.verified;
        self.verified = proof == Proof::Same;
        if !self.verified {
            self.entry.size = MetadataValue::Unavailable;
            self.entry.child_count = MetadataValue::Unavailable;
            self.size = Some(Size::unknown());
        } else if !self.folder {
            let size = answer.ok().and_then(|s| s.size);
            self.entry.size = size.map_or(MetadataValue::Unavailable, MetadataValue::Known);
            self.size = Some(size.map_or_else(Size::unknown, Size::known));
        } else if !was_verified {
            self.size = None;
        }
        true
    }
}

pub(crate) fn refresh(app: &mut App) {
    let shelf = &mut app.shelf;
    for item in &shelf.items {
        shelf.refresh.request(item);
    }
    shelf.start_refresh();
    if shelf.drawer.is_open() {
        shelf.invalidate_measurements();
        shelf.changed();
    }
}
