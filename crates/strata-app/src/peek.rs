// SPDX-License-Identifier: MIT

use std::{
    cell::Cell,
    hash::{DefaultHasher, Hash, Hasher},
};

use rune::{El, Tx};
use strata_components::{
    collection::{
        element::{Collection, RowMarks},
        selection::Selection,
    },
    contract::{EntryId, EntrySource, Rect},
    folder_peek::{
        Change, FolderPeek, More, Origin, PeekBehavior, PeekContents, PeekLabels, PeekState,
        PeekStatus,
    },
    thumbnails::{Step, ThumbnailStore, Ticket, Viewport},
};
use strata_core::{
    i18n::tr,
    model::{FileEntry, Location},
};
use strata_fs::app::BrowserEvent;

use crate::{
    App,
    commands::Holds,
    icons::Icons,
    list::List,
    listing::{Column, Edit, Row},
    shell,
    single::SinglePane,
    slots::{Frame, Ids, Listener, Part, Place, Setup},
    thumbnails::{self, Viewer},
};

#[cfg(test)]
mod tests;

pub(crate) struct Peek {
    state: PeekState,
    /// The view a keyboard peek is open in, and its selection's revision as it opened.
    opened: Option<Opened>,
    title: String,
    status: PeekStatus,
    entries: Vec<FileEntry>,
    rows: Column,
    ids: Ids,
    thumbs: Viewer,
    scale: Cell<f32>,
    synced: Option<(u64, usize, Step)>,
}

impl Part for Peek {
    const PLACE: Place<App> = Place::Overlays(build);

    fn new(setup: &Setup<'_>) -> Self {
        Self {
            state: PeekState::new(),
            opened: None,
            title: String::new(),
            status: PeekStatus::Loading,
            entries: Vec::new(),
            rows: Column::new(Location::local("/"), true, None).with_worn(setup.worn.clone()),
            ids: setup.ids.clone(),
            thumbs: Viewer::new(setup.later.clone(), |_, _| None),
            scale: Cell::new(1.0),
            synced: None,
        }
    }

    fn listen(_: &Setup<'_>) -> Option<Listener<App>> {
        Some(Box::new(|event, _, heard| {
            let event = match event {
                BrowserEvent::PeekEntriesAdded { entries } => Heard::Entries(entries.clone()),
                BrowserEvent::PeekFinished => Heard::Finished,
                BrowserEvent::PeekFailed { message } => Heard::Failed(message.clone()),
                BrowserEvent::PeekClosed => Heard::Closed,
                _ => return,
            };
            heard.then(move |app: &mut App, _: &mut Tx| hear(app, event));
        }))
    }

    fn customized(app: &mut App) {
        let worn = shell::worn(app).clone();
        app.peek.rows.set_worn(&worn);
    }

    fn publish(app: &mut App) {
        close_once_moved(app);
        follow_preference(app);
        follow_cover(app);
    }

    fn switched(app: &mut App, _: &mut Tx) {
        close(app);
    }

    fn tab_hidden(app: &mut App, _: &mut Tx) {
        close(app);
    }

    fn tab_shown(app: &mut App, _: &mut Tx) {
        let worn = shell::worn(app).clone();
        app.peek.rows.set_worn(&worn);
    }

    fn poll(app: &mut App, clock: f64, _: &mut Tx) -> bool {
        let closed = follow_viewport(app);
        poll_thumbnails(app, clock) | closed
    }
}

impl Peek {
    pub(crate) fn collect_ids(&self, out: &mut impl Extend<strata_components::contract::EntryId>) {
        self.rows.collect_ids(out);
    }

    pub(crate) fn cancel_thumbnails(&mut self, tickets: &[Ticket]) {
        self.thumbs.cancel(tickets);
    }
}

/// The peeked folder's entry for `id`, for thumbnails of rows inside an open folder peek.
pub(crate) fn entry(app: &App, id: EntryId) -> Option<&FileEntry> {
    app.peek.state.target()?;
    let index = app.peek.rows.index_of(id)?;
    app.peek.entries.get(index)
}

fn thumb_parts(app: &mut App) -> (&mut Viewer, &mut ThumbnailStore) {
    (&mut app.peek.thumbs, app.window.thumbnails_mut())
}

fn clear_thumbnails(app: &mut App) {
    app.peek.synced = None;
    if app.peek.thumbs.id().is_some() {
        thumbnails::drop_viewer(app, thumb_parts);
    }
}

fn poll_thumbnails(app: &mut App, clock: f64) -> bool {
    if app.peek.state.target().is_none() {
        if app.peek.thumbs.id().is_some() || app.peek.synced.is_some() {
            clear_thumbnails(app);
        }
        return false;
    }
    let step = Step::for_tile(&app.look, app.look.icon_size.md, app.peek.scale.get());
    let shown = app.peek.rows.len().min(PeekBehavior::STRATA.rows);
    let version = app.peek.rows.thumb_version();
    let store = app.window.thumbnails_mut();
    app.peek.thumbs.fit(store, 1);
    let mut pruned = false;
    if let Some(id) = app.peek.thumbs.id()
        && app.peek.synced != Some((version, shown, step))
    {
        app.peek.synced = Some((version, shown, step));
        pruned = store.sync(
            id,
            &app.peek.rows,
            Viewport::new(0..shown, step).listing(version),
        );
    }
    Viewer::pump(app, thumb_parts, clock);
    pruned
}

#[derive(Clone, Copy)]
struct Opened {
    scope: &'static str,
    results: bool,
    seen: Seen,
}

/// The selection of the view a peek is open in, as the user sees it.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Seen {
    /// Moves on with every change C1 reports, a listing's sync among them.
    revision: u64,
    /// A digest of the cursor and the selected entries.
    picked: u64,
}

/// The pane of the view keyed `scope`, while it shows its listing.
fn listing_pane<'a>(app: &'a App, scope: &str) -> Option<&'a crate::pane::Pane> {
    if app.filter.pane.shows() {
        return None;
    }
    match scope {
        Icons::KEY => Some(&Icons::single(app).pane),
        List::KEY => Some(&List::single(app).pane),
        _ => None,
    }
}

fn relisting(app: &App, opened: Opened) -> bool {
    !opened.results
        && listing_pane(app, opened.scope)
            .and_then(crate::pane::Pane::listing)
            .is_some_and(crate::listing::Column::is_loading)
}

fn selection_seen(selection: &Selection, source: Option<&dyn EntrySource>) -> Seen {
    let mut picked = DefaultHasher::new();
    selection.cursor().hash(&mut picked);
    if let Some(source) = source {
        selection.selected_ids(source).hash(&mut picked);
    }
    Seen {
        revision: selection.revision(),
        picked: picked.finish(),
    }
}

/// The selection of the view keyed `scope`, over its listing or filter results.
fn seen(app: &App, scope: &str, results: bool) -> Option<Seen> {
    if results {
        if !app.filter.pane.shows() || !crate::tenxer::shows(app, scope) {
            return None;
        }
        let hits = app.filter.pane.hits()?;
        return Some(selection_seen(
            &app.filter.pane.collection().selection,
            Some(hits),
        ));
    }
    let pane = listing_pane(app, scope)?;
    Some(selection_seen(
        &pane.collection().selection,
        pane.listing().map(|listing| listing as &dyn EntrySource),
    ))
}

fn close_once_moved(app: &mut App) -> bool {
    let Some(opened) = app.peek.opened else {
        return false;
    };
    if relisting(app, opened) {
        return false;
    }
    match seen(app, opened.scope, opened.results) {
        Some(now) if now == opened.seen => false,
        Some(now) if now.picked == opened.seen.picked => {
            app.peek.opened = Some(Opened {
                seen: now,
                ..opened
            });
            false
        }
        _ => close(app),
    }
}

fn ended(app: &mut App) {
    app.peek.opened = None;
    clear_thumbnails(app);
    let on = pointer_peeking(app);
    app.peek.state.set_enabled(on);
}

/// Whether a resting pointer peeks: the `folder_peeking` preference, never in the chooser.
fn pointer_peeking(app: &App) -> bool {
    shell::preferences(app).folder_peeking && !app.browser.is_chooser_mode()
}

fn keyboard_peek_open(app: &App) -> bool {
    let target = app.peek.state.target();
    target.is_some_and(|target| target.origin == Origin::Keyboard)
}

fn follow_preference(app: &mut App) {
    let on = pointer_peeking(app);
    if keyboard_peek_open(app) || app.peek.state.enabled() == on {
        return;
    }
    if app.peek.state.set_enabled(on) {
        app.browser.close_peek();
        app.peek.opened = None;
        clear_thumbnails(app);
    }
    hold_rest(app);
}

/// Holds both views' rests until the pointer next arrives on a row.
pub(crate) fn hold_rest(app: &mut App) {
    Icons::single_mut(app).pane.parts_mut().1.hold_rest();
    List::single_mut(app).pane.parts_mut().1.hold_rest();
    app.filter.pane.parts_mut().1.hold_rest();
}

fn follow_cover(app: &mut App) {
    let covered = shell::parts(app).active().any(|part| {
        matches!(
            (part.keyboard)(app),
            Some(Holds::Menu | Holds::Popover | Holds::Modal { .. })
        )
    });
    if app.peek.state.covered() == covered {
        return;
    }
    if app.peek.state.set_covered(covered) == Change::Closed {
        app.browser.close_peek();
        ended(app);
    }
}

/// The visible horizontal scroll viewport of List's table when it is shown.
fn list_bounds(app: &App) -> Option<Rect> {
    (crate::tenxer::shows(app, List::KEY) && !app.filter.pane.shows()).then(|| app.list.viewport())
}

fn open_viewport(app: &App) -> Option<Rect> {
    let target = app.peek.state.target()?;
    let collection = if app.filter.pane.shows() {
        app.filter.pane.collection()
    } else {
        match target.collection.as_ref() {
            Icons::KEY => Icons::single(app).pane.collection(),
            List::KEY => List::single(app).pane.collection(),
            _ => return None,
        }
    };
    Some(peek().viewport(app, collection.viewport()))
}

fn follow_viewport(app: &mut App) -> bool {
    let Some(viewport) = open_viewport(app) else {
        return false;
    };
    if app.peek.state.constrain(viewport) == Change::Closed {
        app.browser.close_peek();
        ended(app);
        return true;
    }
    false
}

fn pointer_opened(app: &mut App) {
    let Some(target) = app.peek.state.target().cloned() else {
        return;
    };
    if target.origin == Origin::Keyboard {
        return;
    }
    let found = scope_of(&target.collection).and_then(|scope| {
        let (depth, entry) = folder_of(app, scope, target.folder)?;
        Some((scope, depth, entry))
    });
    let Some((scope, depth, entry)) = found.filter(|(_, depth, entry)| {
        entry.is_directory() && !app.browser.is_open_child(*depth, &entry.location)
    }) else {
        close(app);
        return;
    };
    let results = app.filter.pane.shows();
    app.peek.opened = seen(app, scope, results).map(|seen| Opened {
        scope,
        results,
        seen,
    });
    listen_to(app, depth, entry);
}

fn scope_of(collection: &str) -> Option<&'static str> {
    [Icons::KEY, List::KEY]
        .into_iter()
        .find(|key| *key == collection)
}

/// The entry `id` is in the view keyed `scope`, and the browser's column it shows.
fn folder_of(app: &App, scope: &str, id: EntryId) -> Option<(usize, FileEntry)> {
    let pane = match scope {
        Icons::KEY => &Icons::single(app).pane,
        _ => &List::single(app).pane,
    };
    let depth = pane.depth()?;
    if app.filter.pane.shows() {
        return Some((depth, crate::filter::targets::at(app, depth, id)?));
    }
    let position = pane.position(depth, id)?;
    Some((depth, app.browser.entry_at(depth, position)?))
}

/// What the browser said of the peek's listing.
enum Heard {
    Entries(Vec<FileEntry>),
    Finished,
    Failed(String),
    Closed,
}

fn hear(app: &mut App, event: Heard) -> bool {
    if event_is_stale(app, &event) {
        return false;
    }
    match event {
        Heard::Entries(entries) => append(app, &entries),
        Heard::Finished => app.peek.status = PeekStatus::Ready,
        Heard::Failed(message) => app.peek.status = PeekStatus::Error(message),
        Heard::Closed => {
            app.peek.state.close();
            ended(app);
        }
    }
    true
}

/// A listing heard with no peek open in the views: a Columns peek's, which is not this part's.
fn event_is_stale(app: &App, event: &Heard) -> bool {
    app.peek.state.target().is_none() && !matches!(event, Heard::Closed)
}

fn append(app: &mut App, entries: &[FileEntry]) {
    let peek = &mut app.peek;
    peek.entries.extend_from_slice(entries);
    let rows = peek.entries.iter().map(|entry| Row::of(entry, &peek.ids));
    peek.rows.apply(Edit::Replace(rows.collect()));
}

fn labels() -> PeekLabels {
    let mut labels = PeekLabels::default();
    labels.peek = tr("Folder peek");
    labels.loading = tr("Loading");
    labels.empty = tr("This directory is empty");
    labels.unreadable = tr("Unable to read this directory");
    labels
}

fn peek() -> FolderPeek<App> {
    FolderPeek::new(
        |app: &App| &app.peek.state,
        |app: &mut App| &mut app.peek.state,
        |app: &App| {
            PeekContents::new(&app.peek.title, &app.peek.status, &app.peek.rows)
                .more(Some(More::Exactly(0)))
        },
        |app: &App| &app.look,
    )
    .labels(labels())
    .thumbnails(shell::thumbnails)
    .bounds(list_bounds)
    .on_change(|app: &mut App, change, _| match change {
        Change::Closed => {
            app.browser.close_peek();
            ended(app);
        }
        Change::Opened => pointer_opened(app),
        Change::None => {}
    })
    .on_open(|app: &mut App, _, tx| {
        shell::publish(app);
        app.browser.commit_peek();
        shell::settle(app, tx);
    })
}

fn build(app: &App, frame: &mut Frame<'_, App>) -> Option<El> {
    let scale = frame.cx.env().scale;
    if scale.is_finite() && scale > 0.0 {
        app.peek.scale.set(scale);
    }
    peek().card(app, frame.layer);
    None
}

/// `base` with the anchor the card hangs from in its folder's row (Icons and List).
pub(crate) fn rows(base: Collection<App>) -> Collection<App> {
    peek().rows(base)
}

/// Follows List's horizontal scroll so an open peek hides immediately on sideways motion.
pub(crate) fn follow_sideways(app: &App) -> impl Fn(rune::ScrollPos) + use<> {
    peek().follow_sideways(app)
}

/// `marks` with the row a peek is open from marked, in collection `scope`.
pub(crate) fn with_marks(app: &App, scope: &str, id: EntryId, mut marks: RowMarks) -> RowMarks {
    marks.peek_anchor = app.peek.state.is_anchor(scope, id);
    marks
}

pub(crate) fn close(app: &mut App) -> bool {
    let card = app.peek.state.close();
    ended(app);
    app.browser.close_peek() | card
}

pub(crate) fn toggle_at_cursor(app: &mut App) -> bool {
    shell::publish(app);
    if app.peek.state.target().is_some() {
        close(app);
        return true;
    }
    let Some((depth, entry)) = cursor_entry(app) else {
        return false;
    };
    if !entry.is_directory() {
        return false;
    }
    let Some(spot) = cursor_spot(app, &entry) else {
        return false;
    };
    app.peek.state.set_enabled(true);
    let change = app.peek.state.open(
        spot.scope,
        spot.id,
        Origin::Keyboard,
        spot.item,
        spot.viewport,
    );
    match change {
        Change::Opened => {
            let results = app.filter.pane.shows();
            app.peek.opened = seen(app, spot.scope, results).map(|seen| Opened {
                scope: spot.scope,
                results,
                seen,
            });
            listen_to(app, depth, entry);
        }
        _ => ended(app),
    }
    true
}

fn cursor_entry(app: &App) -> Option<(usize, FileEntry)> {
    if app.filter.pane.shows() {
        crate::filter::targets::under_cursor(app)
    } else {
        app.browser
            .focused_item()
            .map(|(depth, _, entry)| (depth, entry))
    }
}

fn listen_to(app: &mut App, depth: usize, entry: FileEntry) {
    clear_thumbnails(app);
    app.peek.title = entry.display_name.clone();
    app.peek.status = PeekStatus::Loading;
    app.peek.entries.clear();
    app.peek.rows =
        Column::new(entry.location.clone(), true, None).with_worn(shell::worn(app).clone());
    app.browser.begin_peek(depth, entry.location);
}

struct Spot {
    scope: &'static str,
    id: EntryId,
    item: Rect,
    viewport: Rect,
}

fn cursor_spot(app: &App, entry: &FileEntry) -> Option<Spot> {
    let id = shell::id_of(app, &entry.location);
    if app.filter.pane.shows() {
        return results_spot(app, id);
    }
    if crate::tenxer::shows(app, "icons") {
        let collection = crate::icons::view::grid().collection(app);
        spot::<Icons>(app, &collection, id)
    } else if crate::tenxer::shows(app, "list") {
        let collection = crate::list::view::ticked(app);
        spot::<List>(app, &collection, id)
    } else {
        None
    }
}

fn results_spot(app: &App, id: EntryId) -> Option<Spot> {
    let (scope, collection) = if crate::tenxer::shows(app, "icons") {
        (Icons::KEY, crate::icons::view::results().collection(app))
    } else if crate::tenxer::shows(app, "list") {
        (List::KEY, crate::list::view::results(app))
    } else {
        return None;
    };
    let hits = &app.filter.pane;
    let index = hits.source().index_of(id)?;
    let viewport = peek().viewport(app, hits.collection().viewport());
    Some(Spot {
        scope,
        id,
        item: collection.window_rect_of(app, index),
        viewport,
    })
}

fn spot<V: SinglePane>(app: &App, collection: &Collection<App>, id: EntryId) -> Option<Spot> {
    let pane = &V::single(app).pane;
    let index = pane.source().index_of(id)?;
    let viewport = peek().viewport(app, pane.collection().viewport());
    Some(Spot {
        scope: V::KEY,
        id,
        item: collection.window_rect_of(app, index),
        viewport,
    })
}
