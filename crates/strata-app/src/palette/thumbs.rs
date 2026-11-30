// SPDX-License-Identifier: MIT

use std::{cell::Cell, collections::HashMap, ops::Range, rc::Rc};

use rune::Tx;
use strata_components::{
    contract::{EntryId, EntrySource, ThumbKey},
    search_palette::Answer,
    thumbnails::{Step, ThumbnailStore, Ticket, Viewport},
};
use strata_core::model::{FileEntry, Location};
use strata_fs::services::SearchItem;
use strata_kit::{density::PALETTE_THUMB, look::Look};

use crate::{
    App,
    listing::{Column, Edit, Row},
    shell,
    slots::{Later, Worn},
    thumbnails::{self, Viewer},
};

pub(super) struct Thumbs {
    viewer: Viewer,
    rows: Column,
    entries: HashMap<EntryId, FileEntry>,
    worn_version: u64,
    /// The query generation that populated `rows`, so `sync_worn_items` never stamps stale items
    /// with an in-flight query's newer generation.
    generation: Option<u64>,
    /// The visible row range reported by `SearchPalette::on_visible`, not yet synced.
    visible: Option<Range<usize>>,
    /// The last non-empty visible range synced, reused when results, worn, or step change.
    last_visible: Range<usize>,
    scale: Cell<f32>,
    synced: Option<(u64, Range<usize>, Step)>,
}

impl Thumbs {
    pub(super) fn new(later: Later<App>, worn: Rc<Worn>) -> Self {
        let worn_version = worn.version();
        Self {
            viewer: Viewer::new(later, |_, _| None),
            rows: Column::new(Location::local("/"), true, None).with_worn(worn),
            entries: HashMap::new(),
            worn_version,
            generation: None,
            visible: None,
            last_visible: 0..0,
            scale: Cell::new(1.0),
            synced: None,
        }
    }

    pub(super) fn set_scale(&self, scale: f32) {
        if scale.is_finite() && scale > 0.0 {
            self.scale.set(scale);
        }
    }

    pub(super) fn step(&self, look: &Look) -> Step {
        Step::for_tile(look, PALETTE_THUMB, self.scale.get())
    }

    /// Records `range` reported by `SearchPalette::on_visible`. Returns `true` when `poll` must
    /// wake to sync a newly visible range.
    pub(super) fn see(&mut self, range: Range<usize>) -> bool {
        let len = self.rows.len();
        if range.is_empty() && len > 0 {
            return false;
        }
        let clamped = clamped_range(&range, len);
        let already_synced = self
            .synced
            .as_ref()
            .is_some_and(|(_, synced, _)| *synced == clamped);
        let already_pending = self
            .visible
            .as_ref()
            .is_some_and(|pending| clamped_range(pending, len) == clamped);
        self.visible = Some(range);
        !already_synced && !already_pending
    }

    pub(super) fn set_worn(&mut self, worn: &Rc<Worn>) {
        self.rows.set_worn(worn);
    }

    pub(super) fn thumbnail_at(&self, index: usize) -> Option<ThumbKey> {
        (index < self.rows.len())
            .then(|| self.rows.entry(index).thumbnail)
            .flatten()
    }

    pub(super) fn entry(&self, id: EntryId) -> Option<&FileEntry> {
        self.entries.get(&id)
    }

    pub(super) fn collect_ids(&self, out: &mut impl Extend<EntryId>) {
        self.rows.collect_ids(out);
        out.extend(self.entries.keys().copied());
    }

    pub(super) fn cancel(&mut self, tickets: &[Ticket]) {
        self.viewer.cancel(tickets);
    }

    pub(super) fn has_viewer(&self) -> bool {
        self.viewer.id().is_some()
    }
}

fn clamped_range(range: &Range<usize>, len: usize) -> Range<usize> {
    let start = range.start.min(len);
    let end = range.end.min(len).max(start);
    start..end
}

fn parts(app: &mut App) -> (&mut Viewer, &mut ThumbnailStore) {
    (&mut app.palette.thumbs.viewer, app.window.thumbnails_mut())
}

pub(super) fn replace(app: &mut App, found: &[SearchItem], generation: u64) {
    let worn = shell::worn(app).clone();
    let mut rows = Vec::with_capacity(found.len());
    let mut entries = HashMap::with_capacity(found.len());
    for item in found {
        let entry = crate::filter::entry_of(item);
        let id = app.palette.ids.of(&entry.location);
        rows.push(Row::of_with_id(&entry, id));
        entries.insert(id, entry);
    }
    let thumbs = &mut app.palette.thumbs;
    thumbs.rows.set_worn(&worn);
    thumbs.worn_version = worn.version();
    thumbs.generation = Some(generation);
    thumbs.rows.apply(Edit::Replace(rows));
    thumbs.entries = entries;
    thumbs.synced = None;

    if found.is_empty() {
        deactivate(app);
        return;
    }
    // Resync or drop an already-registered viewer immediately so replaced keys are cancelled
    // before any earlier-polled view pumps the shared ThumbnailStore.
    if let Some(id) = app.palette.thumbs.viewer.id() {
        let len = app.palette.thumbs.rows.len();
        let range = clamped_range(&app.palette.thumbs.last_visible, len);
        if range.is_empty() {
            deactivate(app);
            return;
        }
        let step = app.palette.thumbs.step(&app.look);
        let version = app.palette.thumbs.rows.thumb_version();
        let store = app.window.thumbnails_mut();
        let _ = store.sync(
            id,
            &app.palette.thumbs.rows,
            Viewport::new(range.clone(), step).listing(version),
        );
        app.palette.thumbs.synced = Some((version, range, step));
        thumbnails::drain_cancelled(app);
    }
}

pub(super) fn deactivate(app: &mut App) {
    app.palette.thumbs.synced = None;
    app.palette.thumbs.visible = None;
    if app.palette.thumbs.has_viewer() {
        thumbnails::drop_viewer(app, parts);
    }
}

pub(super) fn clear(app: &mut App) {
    deactivate(app);
    app.palette.thumbs.entries.clear();
    app.palette.thumbs.rows.apply(Edit::Replace(Vec::new()));
    app.palette.thumbs.generation = None;
    app.palette.thumbs.last_visible = 0..0;
}

fn sync_worn_items(app: &mut App, tx: &mut Tx) -> bool {
    let worn = shell::worn(app).clone();
    if app.palette.thumbs.worn_version == worn.version() {
        return false;
    }
    app.palette.thumbs.rows.set_worn(&worn);
    app.palette.thumbs.worn_version = worn.version();
    if app.palette.thumbs.generation != Some(app.palette.asked) {
        return false;
    }
    let count = app.palette.state.items().len();
    if count == 0 || count != app.palette.thumbs.rows.len() {
        return false;
    }
    let changed = (0..count)
        .any(|i| app.palette.state.items()[i].thumb != app.palette.thumbs.rows.entry(i).thumbnail);
    if !changed {
        return false;
    }
    let items = app
        .palette
        .state
        .items()
        .iter()
        .enumerate()
        .map(|(i, item)| {
            let mut updated = item.clone();
            updated.thumb = app.palette.thumbs.rows.entry(i).thumbnail;
            updated
        })
        .collect();
    let mut answer = Answer::new(app.palette.asked, items);
    if !app.palette.state.busy() {
        answer = answer.done();
    }
    if let Some(partial) = app.palette.state.partial() {
        answer = answer.partial(partial);
    }
    app.palette.state.deliver(answer, tx).changed
}

fn next_range(thumbs: &mut Thumbs, len: usize) -> Range<usize> {
    if let Some(reported) = thumbs
        .visible
        .take()
        .filter(|range| !range.is_empty() || len == 0)
    {
        let range = clamped_range(&reported, len);
        thumbs.last_visible = range.clone();
        return range;
    }
    clamped_range(&thumbs.last_visible, len)
}

pub(super) fn poll(app: &mut App, clock: f64, tx: &mut Tx) -> bool {
    let active = app.palette.state.is_open()
        && !super::jump::is_open(app)
        && !app.palette.state.items().is_empty();
    if !active {
        deactivate(app);
        return false;
    }
    let mut changed = sync_worn_items(app, tx);
    let step = app.palette.thumbs.step(&app.look);
    let len = app.palette.thumbs.rows.len();
    let range = next_range(&mut app.palette.thumbs, len);
    if range.is_empty() {
        return changed;
    }
    let version = app.palette.thumbs.rows.thumb_version();
    let store = app.window.thumbnails_mut();
    app.palette.thumbs.viewer.fit(store, 1);
    if let Some(id) = app.palette.thumbs.viewer.id()
        && app.palette.thumbs.synced.as_ref() != Some(&(version, range.clone(), step))
    {
        app.palette.thumbs.synced = Some((version, range.clone(), step));
        changed |= store.sync(
            id,
            &app.palette.thumbs.rows,
            Viewport::new(range, step).listing(version),
        );
    }
    Viewer::pump(app, parts, clock);
    changed
}
