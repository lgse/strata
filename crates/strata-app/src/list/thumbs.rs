// SPDX-License-Identifier: MIT

use std::{
    cell::Cell,
    hash::{DefaultHasher, Hash, Hasher},
    ops::Range,
    time::Duration,
};

use rune::Tx;
use strata_components::{
    collection::element::{RowCx, Slot},
    contract::{EntryId, EntrySource},
    thumbnails::{CornerBadge, Step, ThumbnailStore, icon_slot},
};
use strata_kit::{look::Look, slots::collection::row_icon_box};

use crate::{App, columns::thumbs::Synced, shell, slots::Later, thumbnails::Viewer};

pub(super) struct Thumbs {
    viewer: Viewer,
    synced: Synced,
    /// The display scale the view last built at, which picks the step.
    scale: Cell<f32>,
    step: Option<Step>,
}

impl Thumbs {
    pub(super) fn new(later: Later<App>) -> Self {
        Self {
            viewer: Viewer::new(later, locate),
            synced: Synced::default(),
            scale: Cell::new(1.0),
            step: None,
        }
    }

    /// The view shows `range` now. Nothing syncs until the next poll.
    pub(super) fn see(&mut self, range: Range<usize>) {
        self.synced.see(range);
    }

    /// The scale a build of the view runs at.
    pub(super) fn set_scale(&self, scale: f32) {
        if scale.is_finite() && scale > 0.0 {
            self.scale.set(scale);
        }
    }

    /// GTK's 1.384615 rem list file icon: 18 points at 13 point text.
    pub(super) fn icon_points(look: &Look) -> f32 {
        strata_kit::slots::list::icon_size(look)
            .max(row_icon_box(look, look.row.list))
            .min(look.row.list)
    }

    pub(super) fn step(&self, look: &Look) -> Step {
        Step::for_tile(look, Self::icon_points(look), self.scale.get())
    }

    /// Whether List is currently deferring thumbnail handles mid-thumb-drag.
    pub(super) fn is_deferring(&self, dragging: bool) -> bool {
        self.synced.is_deferring(dragging)
    }

    pub(super) fn icon(&self, look: &Look) -> Slot<App> {
        icon_slot(shell::thumbnails, self.step(look), Self::icon_points(look))
            .dragging(|app: &App| {
                !app.filter.pane.shows()
                    && app.list.thumbs.is_deferring(app.list.table.is_dragging())
            })
            .corner_badge(corner_badge_version, corner_badge)
            .into()
    }
    pub(super) fn cancel(&mut self, tickets: &[strata_components::thumbnails::Ticket]) {
        self.viewer.cancel(tickets);
    }
}

fn corner_badge_version(app: &App, rcx: &RowCx<'_>) -> u64 {
    let mut hasher = DefaultHasher::new();
    crate::file_providers::badge_version(app, rcx.entry.id).hash(&mut hasher);
    if !app.filter.pane.shows() {
        app.list
            .single
            .pane
            .listing()
            .map_or(0, |listing| app.plugins.annotation_rev(listing.location()))
            .hash(&mut hasher);
    }
    hasher.finish()
}

fn corner_badge(app: &App, rcx: &RowCx<'_>) -> Option<CornerBadge> {
    let item = (!app.filter.pane.shows())
        .then(|| app.list.single.pane.listing())
        .flatten()
        .and_then(|listing| crate::plugins::annotations::ui::item_at(app, listing, rcx.index));
    let provider = crate::file_providers::badge_pixels(app, rcx.entry.id);
    crate::plugins::annotations::ui::resolve_corner_badge(&app.look, item, provider)
}

/// Where entry `id` of the folder shown is in the browser.
pub(crate) fn locate(app: &App, id: EntryId) -> Option<(usize, usize)> {
    let pane = &app.list.single.pane;
    let depth = pane.depth()?;
    Some((depth, pane.position(depth, id)?))
}

fn parts(app: &mut App) -> (&mut Viewer, &mut ThumbnailStore) {
    (&mut app.list.thumbs.viewer, app.window.thumbnails_mut())
}

pub(super) fn poll(app: &mut App, clock: f64, tx: &mut Tx) -> bool {
    let step = app.list.thumbs.step(&app.look);
    let shows_hits = app.filter.pane.shows();
    let dragging = !shows_hits && app.list.table.is_dragging();
    let store = app.window.thumbnails_mut();
    let thumbs = &mut app.list.thumbs;
    thumbs.viewer.fit(store, 1);
    let restep = thumbs.step.replace(step) != Some(step);
    let active = match shows_hits {
        true => app
            .filter
            .pane
            .hits()
            .map(|hits| (hits, app.filter.pane.thumb_version())),
        false => app
            .list
            .single
            .pane
            .listing()
            .map(|listing| (listing, app.list.single.pane.thumb_version())),
    };
    let mut deferred = false;
    let mut pruned = match (thumbs.viewer.id(), active) {
        (Some(id), Some((listing, version))) => {
            match thumbs
                .synced
                .settled_for_drag(listing.location(), clock, dragging)
            {
                Ok(_) => thumbs
                    .synced
                    .next(listing.location(), version, listing.len(), restep)
                    .tell(store, id, listing, version, step),
                Err(left) => {
                    tx.wake_after(Duration::from_secs_f64(left));
                    deferred = true;
                    false
                }
            }
        }
        _ => false,
    };
    if !deferred {
        pruned |= store.take_skipped();
        Viewer::pump(app, parts, clock);
    }
    pruned
}

#[cfg(test)]
mod tests;
