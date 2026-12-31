// SPDX-License-Identifier: MIT

use std::{collections::HashMap, time::Duration};

use rune::Tx;
use strata_components::{
    contract::EntryId,
    thumbnails::{Landed, Outcome, Request, ThumbnailStore, Ticket, ViewerId},
};
use strata_core::{
    file_activity,
    model::{Location, MetadataValue},
};
use strata_fs::services::MetadataUpdate;
use strata_preview::sandbox::{Cancellation, metadata::MediaMetadata};

use super::{Job, Made, Source, Target, room, submit, target, volumes};
use crate::{App, slots::Later};

/// Requeues thumbnails stopped by a file operation when its fence lifts.
pub(crate) fn watch_operations(later: &Later<App>) -> file_activity::Subscription {
    let weak = later.downgrade();
    file_activity::observe(move |notice| {
        if !matches!(notice, file_activity::Notice::Lifted(_)) {
            return;
        }
        let Some(later) = weak.upgrade() else {
            return;
        };
        later.then(|app: &mut App, tx: &mut Tx| {
            let store = app.window.thumbnails_mut();
            if store.stats().stopped == 0 {
                return false;
            }
            store.requeue_stopped();
            tx.wake_after(Duration::ZERO);
            false
        });
        crate::host::queues::wake_pending();
    })
}

/// What a view's own state and the window's store are, borrowed together.
pub(crate) type Parts = fn(&mut App) -> (&mut Viewer, &mut ThumbnailStore);

pub(crate) type Locate = fn(&App, EntryId) -> Option<(usize, usize)>;

pub(crate) struct Viewer {
    ids: Vec<ViewerId>,
    /// The requests out, each with the switch that stops its render.
    pub(super) pending: HashMap<Ticket, Cancellation>,
    later: Later<App>,
    locate: Locate,
}

impl Drop for Viewer {
    fn drop(&mut self) {
        for cancellation in self.pending.values() {
            cancellation.cancel();
        }
    }
}

/// A request sent to the pool: what its result is for.
struct Sent {
    ticket: Ticket,
    entry: EntryId,
    location: Location,
}

impl Viewer {
    pub(crate) fn new(later: Later<App>, locate: Locate) -> Self {
        Self {
            ids: Vec::new(),
            pending: HashMap::new(),
            later,
            locate,
        }
    }

    /// The view's viewer in the store, once it has one: the first [`Viewer::pump`] takes it.
    pub(crate) fn id(&self) -> Option<ViewerId> {
        self.ids.first().copied()
    }

    /// The store's viewer for the view's part `index` (Columns' column `index`).
    pub(crate) fn id_at(&self, index: usize) -> Option<ViewerId> {
        self.ids.get(index).copied()
    }

    pub(crate) fn fit(&mut self, store: &mut ThumbnailStore, count: usize) {
        let count = count.max(1);
        while self.ids.len() < count {
            self.ids.push(store.viewer());
        }
        while self.ids.len() > count {
            if let Some(id) = self.ids.pop() {
                store.drop_viewer(id);
            }
        }
    }

    /// Drops every viewer this view registered in `store`, returning any tickets cancelled.
    pub(crate) fn clear(&mut self, store: &mut ThumbnailStore) -> Vec<Ticket> {
        while let Some(id) = self.ids.pop() {
            store.drop_viewer(id);
        }
        store.take_cancelled()
    }

    pub(crate) fn cancel(&mut self, tickets: &[Ticket]) {
        for ticket in tickets {
            if let Some(cancellation) = self.pending.remove(ticket) {
                cancellation.cancel();
            }
        }
    }

    pub(crate) fn pump(app: &mut App, parts: Parts, now: f64) {
        let (cancelled, requests, locate) = {
            let (viewer, store) = parts(app);
            let cancelled = store.take_cancelled();
            let requests = viewer.pop_requests(store, now);
            (cancelled, requests, viewer.locate)
        };
        cancel_in_app(app, &cancelled);
        for request in requests {
            match resolve(app, locate, request.entry) {
                Some((location, target)) => {
                    let (viewer, _) = parts(app);
                    viewer.send(parts, request, (location, target));
                }
                None => {
                    let (_, store) = parts(app);
                    let _ = store.complete(request.ticket, Outcome::Failed, now);
                }
            }
        }
    }

    #[cfg(test)]
    pub(super) fn take_requests(&mut self, store: &mut ThumbnailStore, now: f64) -> Vec<Request> {
        if self.ids.is_empty() {
            self.ids.push(store.viewer());
        }
        let cancelled = store.take_cancelled();
        self.cancel(&cancelled);
        self.pop_requests(store, now)
    }

    fn pop_requests(&self, store: &mut ThumbnailStore, now: f64) -> Vec<Request> {
        std::iter::from_fn(|| store.pop(now)).take(room()).collect()
    }

    fn send(&mut self, parts: Parts, request: Request, (location, target): (Location, Target)) {
        let sent = Sent {
            ticket: request.ticket,
            entry: request.entry,
            location,
        };
        let cancellation = Cancellation::default();
        self.pending.insert(sent.ticket, cancellation.clone());
        let later = self.later.clone();
        let file = match &target.source {
            Source::File(path) => Some(path.clone()),
            Source::Camera(_) => None,
        };
        submit(Job {
            target,
            edge: request.step.px(),
            cancellation,
            done: Box::new(move |made: Made| {
                later.then(move |app: &mut App, tx: &mut Tx| {
                    let clock = tx.clock();
                    if let (Some(path), Outcome::Ready { .. }) = (&file, &made.outcome) {
                        volumes::note(path, sent.ticket.key());
                    }
                    let (requeued, locate) = {
                        let (viewer, store) = parts(app);
                        let locate = viewer.locate;
                        (
                            viewer.complete(store, (sent.ticket, made.outcome), clock),
                            locate,
                        )
                    };
                    if let Some(requeued) = requeued {
                        if requeued {
                            tx.wake_after(Duration::ZERO);
                        }
                        if let Some(metadata) = made.metadata {
                            publish(app, locate, sent, &metadata);
                        }
                        Viewer::pump(app, parts, clock);
                    }
                    false
                });
            }),
        });
    }

    fn complete(
        &mut self,
        store: &mut ThumbnailStore,
        (ticket, outcome): (Ticket, Outcome),
        now: f64,
    ) -> Option<bool> {
        self.pending.remove(&ticket)?;
        let landed = store.complete(ticket, outcome, now);
        let requeued = landed == Landed::Stopped && !file_activity::is_releasing();
        if requeued {
            store.requeue_stopped();
        }
        Some(requeued)
    }

    #[cfg(test)]
    pub(crate) fn finish(
        &mut self,
        store: &mut ThumbnailStore,
        result: (Ticket, Outcome),
        now: f64,
    ) -> bool {
        self.complete(store, result, now).is_some()
    }
}

/// Drops a part's registered viewer(s) from the window store and cancels any orphaned jobs.
pub(crate) fn drop_viewer(app: &mut App, parts: Parts) {
    let cancelled = {
        let (viewer, store) = parts(app);
        viewer.clear(store)
    };
    cancel_in_app(app, &cancelled);
}

pub(crate) fn drop_nonshown(app: &mut App) {
    drop_views(app, crate::shell::view_focus(app));
}

pub(crate) fn drop_all_views(app: &mut App) {
    drop_views(app, None);
}

fn drop_views(app: &mut App, shown: Option<&str>) {
    if shown != Some(crate::list::VIEW) {
        crate::list::thumbs::drop_thumbs(app);
    }
    if shown != Some(crate::icons::VIEW) {
        crate::icons::drop_thumbs(app);
    }
    if shown != Some(crate::columns::VIEW) {
        crate::columns::thumbs::drop_thumbs(app);
    }
}

/// Drains cancelled tickets from the window store and cancels matching jobs across every viewer.
pub(crate) fn drain_cancelled(app: &mut App) {
    let cancelled = app.window.thumbnails_mut().take_cancelled();
    cancel_in_app(app, &cancelled);
}

fn cancel_in_app(app: &mut App, tickets: &[Ticket]) {
    if tickets.is_empty() {
        return;
    }
    app.columns.cancel_thumbnails(tickets);
    app.icons.cancel_thumbnails(tickets);
    app.list.cancel_thumbnails(tickets);
    app.peek.cancel_thumbnails(tickets);
    app.palette.cancel_thumbnails(tickets);
}

fn locate_browser(app: &App, locate: Locate, id: EntryId) -> Option<(usize, usize)> {
    locate(app, id).or_else(|| match crate::shell::view_focus(app) {
        Some(crate::columns::VIEW) => crate::columns::thumbs::locate(app, id),
        Some(crate::icons::VIEW) => crate::icons::locate_thumbnail(app, id),
        Some(crate::list::VIEW) => crate::list::locate_thumbnail(app, id),
        _ => None,
    })
}

/// The thumbnail target of entry `id`, through the browser, filter, peek, or search palette.
fn resolve(app: &App, locate: Locate, id: EntryId) -> Option<(Location, Target)> {
    if let Some((depth, position)) = locate_browser(app, locate, id)
        && let Some((location, resolved)) = app
            .browser
            .with_column_entries(depth, |entries| {
                entries
                    .get(position)
                    .map(|entry| (entry.location.clone(), target(entry)))
            })
            .flatten()
    {
        return Some((location, resolved?));
    }
    let entry = crate::filter::entry(app, id)
        .or_else(|| crate::peek::entry(app, id))
        .or_else(|| crate::palette::entry(app, id))?;
    let resolved = target(entry)?;
    Some((entry.location.clone(), resolved))
}

fn publish(app: &App, locate: Locate, sent: Sent, metadata: &MediaMetadata) {
    let Some((depth, position)) = locate_browser(app, locate, sent.entry) else {
        return;
    };
    // Positioned updates check the location against the current row before applying it.
    let update = update_of(sent.location, metadata);
    app.browser
        .apply_thumbnail_metadata(depth, position, update);
}

fn update_of(location: Location, metadata: &MediaMetadata) -> MetadataUpdate {
    MetadataUpdate {
        location,
        size: MetadataValue::Unknown,
        modified_unix_seconds: MetadataValue::Unknown,
        created_unix_seconds: MetadataValue::Unknown,
        mode: MetadataValue::Unknown,
        image_dimensions: metadata
            .dimensions
            .map_or(MetadataValue::Unknown, MetadataValue::Known),
        child_count: MetadataValue::Unknown,
        duration_seconds: metadata.duration.map_or(MetadataValue::Unknown, |seconds| {
            MetadataValue::Known(seconds.round() as u64)
        }),
        listable: MetadataValue::Unknown,
    }
}
