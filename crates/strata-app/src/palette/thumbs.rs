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
    slots::{Ids, Later, Worn},
    thumbnails::{self, Viewer},
};

pub(super) struct Thumbs {
    viewer: Viewer,
    rows: Column,
    entries: HashMap<EntryId, FileEntry>,
    worn_version: u64,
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

    pub(super) fn see(&mut self, range: Range<usize>) {
        self.visible = Some(range);
    }

    pub(super) fn set_worn(&mut self, worn: &Rc<Worn>) {
        self.rows.set_worn(worn);
    }

    pub(super) fn replace(&mut self, found: &[SearchItem], ids: &Ids, worn: &Rc<Worn>) {
        let mut rows = Vec::with_capacity(found.len());
        let mut entries = HashMap::with_capacity(found.len());
        for item in found {
            let entry = crate::filter::entry_of(item);
            let id = ids.of(&entry.location);
            rows.push(Row::of_with_id(&entry, id));
            entries.insert(id, entry);
        }
        self.rows.set_worn(worn);
        self.worn_version = worn.version();
        self.rows.apply(Edit::Replace(rows));
        self.entries = entries;
        self.synced = None;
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

fn parts(app: &mut App) -> (&mut Viewer, &mut ThumbnailStore) {
    (&mut app.palette.thumbs.viewer, app.window.thumbnails_mut())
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
    app.palette.thumbs.last_visible = 0..0;
}

fn sync_worn_items(app: &mut App, tx: &mut Tx) -> bool {
    let worn = shell::worn(app).clone();
    if app.palette.thumbs.worn_version == worn.version() {
        return false;
    }
    app.palette.thumbs.rows.set_worn(&worn);
    app.palette.thumbs.worn_version = worn.version();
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
        let start = reported.start.min(len);
        let end = reported.end.min(len).max(start);
        thumbs.last_visible = start..end;
        return start..end;
    }
    let start = thumbs.last_visible.start.min(len);
    let end = thumbs.last_visible.end.min(len).max(start);
    start..end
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
