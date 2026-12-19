// SPDX-License-Identifier: MIT

use super::{Item, Shelf, drawer, measure::Size};
use crate::{App, slots::Later};
use gio::prelude::CancellableExt;
use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    rc::Rc,
};
use strata_components::contract::EntryId;
use strata_core::model::{Location, MetadataValue};
use strata_fs::{
    adapters::{self, Watched, probes},
    services::{LoadHandle, Proof},
};

const MAX_WATCHES: usize = 64;

#[derive(Default)]
pub(super) struct Refresh {
    watches: HashMap<Location, LoadHandle>,
    running: Option<LoadHandle>,
    serial: u64,
    dirty: HashSet<EntryId>,
    checking: HashSet<EntryId>,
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
        if self.items.is_empty() {
            self.refresh.running = None;
            self.refresh.dirty.clear();
            self.refresh.checking.clear();
            self.refresh.serial += 1;
        }
    }

    pub(super) fn refresh_parent(&mut self, parent: &Location) {
        self.refresh.dirty.extend(
            self.items
                .iter()
                .filter(|i| i.entry.location.parent().as_ref() == Some(parent))
                .map(|i| i.id),
        );
        self.start_refresh();
    }

    pub(super) fn checking(&self, id: EntryId) -> bool {
        self.refresh.dirty.contains(&id) || self.refresh.checking.contains(&id)
    }

    fn start_refresh(&mut self) {
        if self.refresh.running.is_some() || self.refresh.dirty.is_empty() {
            return;
        }
        let dirty = std::mem::take(&mut self.refresh.dirty);
        let (ids, locations): (Vec<_>, Vec<_>) = self
            .items
            .iter()
            .filter(|i| dirty.contains(&i.id))
            .map(|i| (i.id, i.entry.location.clone()))
            .unzip();
        if ids.is_empty() {
            return;
        }
        self.refresh.serial += 1;
        self.refresh.checking = dirty;
        let serial = self.refresh.serial;
        let later = self.later.downgrade();
        let cancel = gio::Cancellable::new();
        let worker = cancel.clone();
        let task = glib::MainContext::default().spawn_local(async move {
            let results = probes::sources(&locations, &worker).await;
            if let Some(later) = later.upgrade() {
                later.then(move |app, tx| {
                    if serial != app.shelf.refresh.serial {
                        return false;
                    }
                    let focused = drawer::has_keys(app, tx);
                    let shelf = &mut app.shelf;
                    shelf.refresh.running = None;
                    shelf.refresh.checking.clear();
                    let changed = shelf.apply_sources(ids.into_iter().zip(results).collect());
                    shelf.start_refresh();
                    if changed && focused && shelf.items.is_empty() {
                        drawer::keep_keys(app, tx);
                    }
                    changed
                });
                crate::host::queues::wake_pending();
            }
        });
        self.refresh.running = Some(LoadHandle::new(move || {
            cancel.cancel();
            task.abort();
        }));
    }

    fn apply_sources(
        &mut self,
        mut answers: HashMap<EntryId, Result<probes::Source, probes::SourceError>>,
    ) -> bool {
        let mut remeasure = false;
        let mut resized = false;
        self.items.retain_mut(|item| {
            let Some(answer) = answers.remove(&item.id) else {
                return true;
            };
            let (verified, size) = (item.verified, item.size);
            let keep = item.update_source(answer);
            remeasure |= !keep || verified != item.verified;
            resized |= size != item.size;
            keep
        });
        if remeasure {
            self.changed();
        } else if resized {
            // A growing file must not keep restarting an unrelated folder walk.
            self.recalculate_total();
            self.sync_rows();
        }
        remeasure || resized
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
    shelf.refresh.dirty.extend(shelf.items.iter().map(|i| i.id));
    shelf.start_refresh();
    if shelf.drawer.is_open() {
        shelf.invalidate_measurements();
        shelf.changed();
    }
}
