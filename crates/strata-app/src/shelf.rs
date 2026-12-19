// SPDX-License-Identifier: MIT

//! The shelf: files and folders set aside from any folder, to copy or move together later.
//!
//! It holds references only, belongs to its window, and is its own container: a pane's
//! selection is never the shelf, and adding to one leaves the other alone. The drawer at the
//! window's trailing edge lists it; rows drag out of the drawer and files drag in.

mod admission;
mod drawer;
mod keys;
mod measure;
mod refresh;
mod reveal;
pub(crate) use refresh::refresh;
#[cfg(test)]
mod tests;

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    rc::Rc,
};

use rune::Tx;
use strata_components::{
    collection::element::RowMarks,
    contract::EntryId,
    filter_bar::chord::TrailingPane,
    shelf_drawer::{self, ShelfRow, ShelfState},
};
use strata_core::{
    i18n::{file_size, list},
    model::{FileEntry, Location, MetadataValue},
};
use strata_desktop::keys::{
    KeyPress, Map, Modifiers,
    bindings::{ADD_TO_SHELF, ESCAPE, ESCAPE_ANY_SHIFT, LEFT, MOVE_TO_TRASH, OPEN_SHELF},
};
use strata_fs::{adapters::probes, services::ExpectedSource};

use crate::{
    App,
    clipboard::paths,
    commands::{Action, Call, Keys, On, Outcome, Reads, Situation, Stage},
    details, listing, menus, shell,
    slots::{Later, Part, Place, Scope, Setup},
    transfer,
};

pub(crate) use drawer::{counter, panel};
pub(crate) use keys::{arm, complete, in_drawer};

/// The shelf's focus scope: every key in its panel starts with it.
pub(crate) const PART: &str = shelf_drawer::PANEL_KEY;

struct Item {
    admission: u64,
    /// This item's row in the drawer. Its own id and not the listing's for the same file: the
    /// two rows can be drawn in one frame, and the views take one id for one row.
    id: EntryId,
    /// The id the listing knows the file by, which is how its row there gets the shelf's mark.
    listed: EntryId,
    entry: FileEntry,
    expected: ExpectedSource,
    verified: bool,
    folder: bool,
    size: Option<measure::Size>,
}

impl Item {
    fn new(
        (admission, id): (u64, EntryId),
        listed: EntryId,
        mut entry: FileEntry,
        source: probes::Source,
    ) -> Self {
        let expected = source.expected;
        let folder = expected.folder;
        let verified = expected.verified();
        let size = if folder {
            None
        } else {
            entry.size = source
                .size
                .map_or(MetadataValue::Unavailable, MetadataValue::Known);
            source.size.map(measure::Size::known)
        };
        Self {
            admission,
            id,
            listed,
            entry,
            folder,
            expected,
            verified,
            size,
        }
    }

    /// A folder's item count, or a file's size, once known.
    fn detail(&self) -> String {
        if !self.verified {
            return strata_core::i18n::tr("The item's location could not be verified.");
        }
        if self.folder {
            return listing::known(&self.entry.child_count)
                .map(details::item_count)
                .unwrap_or_default();
        }
        match self.size {
            Some(size) if !size.incomplete => file_size(size.bytes()),
            _ => String::new(),
        }
    }

    fn row(&self) -> ShelfRow {
        let origin = self.entry.location.parent();
        let origin = origin.as_ref().map(menus::compact_path).unwrap_or_default();
        let detail = self.detail();
        let said = [&origin, &detail]
            .into_iter()
            .filter(|text| !text.is_empty());
        ShelfRow {
            entry: listing::list_entry(&self.entry, self.id),
            described: list(said.cloned()),
            origin,
            detail,
        }
    }
}

/// What adding entries did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Added {
    /// How many of them the shelf now holds that it did not before.
    pub(crate) added: usize,
    /// How many it will not take: what is in Trash.
    pub(crate) refused: usize,
}

pub(crate) struct Shelf {
    items: Vec<Item>,
    staged: HashSet<EntryId>,
    drawer: ShelfState,
    /// A drag the shelf would take is over the header's pill.
    counter_hover: bool,
    refresh: refresh::Refresh,
    revealing: Option<(EntryId, strata_fs::services::LoadHandle)>,
    pending: admission::Pending,
    measure_generation: u64,
    later: Later<App>,
    measurement: Option<glib::JoinHandle<()>>,
    total: measure::Size,
}

impl Part for Shelf {
    const SCOPE: Scope = Scope::Window;
    // The shell puts the drawer beside the files itself (`panel`); nothing floats.
    const PLACE: Place<App> = Place::Ambient(|_, _| None);

    fn new(setup: &Setup<'_>) -> Self {
        Self {
            items: Vec::new(),
            staged: HashSet::new(),
            drawer: ShelfState::new(),
            counter_hover: false,
            refresh: refresh::Refresh::default(),
            revealing: None,
            pending: admission::Pending::default(),
            measure_generation: 0,
            later: setup.later.clone(),
            measurement: None,
            total: measure::Size::default(),
        }
    }

    fn listen(_: &Setup<'_>) -> Option<crate::slots::Listener<App>> {
        Some(Box::new(|event, browser, heard| {
            if let strata_fs::app::BrowserEvent::LoadFinished { depth, .. } = event
                && let Some(parent) = browser.location_at(*depth)
            {
                heard.then(move |app, _| {
                    app.shelf.refresh_parent(&parent);
                    false
                });
            }
        }))
    }

    fn tab_hidden(app: &mut App, _: &mut Tx) {
        app.shelf.revealing = None;
    }

    fn poll(app: &mut App, _: f64, tx: &mut Tx) -> bool {
        drawer::tick(app, tx)
    }

    const COMMANDS: &'static [Action<App>] = &[
        Action::new("add-to-shelf", add_command)
            .command(ADD_TO_SHELF)
            .keys(&[Keys::at(
                Stage::FileCommands,
                &[ADD_TO_SHELF.ignoring(Modifiers::empty())],
            )
            .when(|_, at| !at.text() && !at.beside_files())]),
        Action::new("open-shelf", |app, _, tx| {
            toggle(app, tx);
            Outcome::Ran
        })
        .command(OPEN_SHELF)
        .keys(&[Keys::at(
            Stage::FileCommands,
            &[OPEN_SHELF.ignoring(Modifiers::empty())],
        )
        .when(|app, at| !app.browser.is_chooser_mode() && !at.text())]),
        Action::new("shelf-escape", |app, _, tx| {
            escape(app, tx);
            Outcome::Ran
        })
        .command(ESCAPE)
        .keys(&[Keys::at(Stage::DirectCommands, &[ESCAPE_ANY_SHIFT]).when(in_shelf)]),
        Action::new("shelf-leave", |app, _, tx| {
            leave(app, tx);
            Outcome::Ran
        })
        .command(LEFT)
        .keys(&[
            Keys::at(Stage::DirectCommands, &[LEFT.ignoring(Modifiers::empty())]).when(
                |app, at| {
                    in_shelf(app, at)
                        && !shell::preferences(app).tenxer_mode
                        && at.focused() != Some(shelf_drawer::LIST_KEY)
                },
            ),
        ]),
        Action::new("shelf-take-out", |app, _, tx| {
            take_out_targets(app, tx);
            Outcome::Ran
        })
        .keys(&[Keys {
            stage: Stage::DirectCommands,
            reads: Reads::Press(reads_delete),
            when: in_shelf,
        }]),
    ];
}

/// Delete, the listing's trash key: here it takes rows out and trashes nothing, so the action
/// is not the trash command's.
fn reads_delete(press: &KeyPress) -> bool {
    press.is(MOVE_TO_TRASH
        .in_map(Map::Default)
        .ignoring(Modifiers::empty()))
}

fn in_shelf(_: &App, at: &Situation) -> bool {
    at.within(PART)
}

fn add_command(app: &mut App, call: &Call<'_>, tx: &mut Tx) -> Outcome {
    if app.browser.is_chooser_mode() {
        return Outcome::Declined;
    }
    let entries = transfer::selected_entries(app, &call.on);
    if entries.is_empty() {
        return Outcome::Declined;
    }
    add(app, entries, tx);
    Outcome::Ran
}

fn unavailable(app: &mut App) {
    use crate::error_dialog::{self, Error};
    use strata_core::i18n::tr;
    error_dialog::show(
        app,
        Error::new(
            tr("Shelf"),
            tr("The item's location could not be verified."),
        ),
    );
}

fn add(app: &mut App, entries: Vec<FileEntry>, tx: &mut Tx) {
    let refused = entries
        .iter()
        .filter(|e| paths::is_trash(&e.location))
        .count();
    let offered = entries
        .into_iter()
        .map(|e| (e.location.clone(), Some(e)))
        .collect();
    if !admission::enqueue(app, offered, None) {
        keys::flash_added(app, Added { added: 0, refused }, tx);
    } else if shell::preferences(app).tenxer_mode {
        app.tenxer
            .flash
            .show(strata_core::i18n::tr("Checking…"), tx);
    }
}

#[cfg(test)]
pub(crate) fn add_locations(app: &mut App, locations: Vec<Location>) {
    add_drop(app, locations.into());
}

fn add_drop(app: &mut App, sources: crate::dnd::DropSources) {
    let locations = sources.locations;
    let offered = locations
        .into_iter()
        .map(|loc| {
            let hint = listed_entry(app, &loc);
            (loc, hint)
        })
        .collect();
    admission::enqueue(app, offered, sources.expected);
}

/// The entry an open folder lists at `location`.
fn listed_entry(app: &App, location: &Location) -> Option<FileEntry> {
    let parent = location.parent()?;
    (0..)
        .map_while(|depth| app.browser.location_at(depth).map(|at| (depth, at)))
        .filter(|(_, at)| *at == parent)
        .find_map(|(depth, _)| {
            app.browser.with_column_entries(depth, |entries| {
                entries
                    .iter()
                    .find(|entry| entry.location == *location)
                    .cloned()
            })?
        })
}

/// Takes the rows `ids` off the shelf.
pub(crate) fn take_out(app: &mut App, ids: &[EntryId]) -> usize {
    let before = app.shelf.items.len();
    app.shelf.items.retain(|item| !ids.contains(&item.id));
    let taken = before - app.shelf.items.len();
    if taken > 0 {
        app.shelf.changed();
    }
    taken
}

/// Takes out the drawer's selected rows, or its cursor's row.
fn take_out_targets(app: &mut App, tx: &mut Tx) {
    let ids = app.shelf.drawer.targets();
    if take_out(app, &ids) > 0 {
        drawer::keep_keys(app, tx);
    }
}

pub(crate) fn empty(app: &mut App) -> bool {
    let pending = app.shelf.pending.clear();
    if app.shelf.items.is_empty() && !pending {
        return false;
    }
    app.shelf.items.clear();
    app.shelf.changed();
    true
}

pub(crate) fn is_open(app: &App) -> bool {
    app.shelf.drawer.is_open()
}

/// The open drawer, as the pane a chord's panel of next keys keeps clear of: the panel would
/// otherwise cover the folder the drawer says it copies into, and its buttons.
pub(crate) fn beside_chords(app: &App) -> Option<TrailingPane<'static>> {
    is_open(app).then_some(TrailingPane {
        key: PART,
        width: shelf_drawer::WIDTH,
    })
}

/// Shows the drawer and gives it the keyboard when it lists anything.
pub(crate) fn open(app: &mut App, tx: &mut Tx) {
    if app.browser.is_chooser_mode() {
        return;
    }
    if !app.shelf.drawer.is_open() {
        app.shelf.drawer.set_open(true);
        refresh(app);
        app.shelf.invalidate_measurements();
        app.shelf.changed();
        swap_at_once(tx);
    }
    drawer::take_keys(app, tx);
}

/// Hides the drawer; what it lists stays. The keyboard goes back to the files if it was here.
pub(crate) fn close(app: &mut App, tx: &mut Tx) {
    if !app.shelf.drawer.is_open() {
        return;
    }
    let here = Situation::of(app, tx).within(PART);
    app.shelf.revealing = None;
    app.shelf.drawer.set_open(false);
    app.shelf.stop_measurement();
    swap_at_once(tx);
    if here {
        leave(app, tx);
    }
}

/// The drawer and the preview trade one place, so the change lands in a single frame: a drawer
/// that faded would stay drawn over the preview taking its place.
fn swap_at_once(tx: &mut Tx) {
    tx.instant();
}

/// Whether toggling the shelf from here closes it rather than showing or entering it.
pub(super) fn toggle_closes(app: &App, tx: &Tx) -> bool {
    is_open(app) && (drawer::has_keys(app, tx) || app.shelf.items.is_empty())
}

pub(super) fn toggle(app: &mut App, tx: &mut Tx) {
    if toggle_closes(app, tx) {
        close(app, tx);
    } else {
        open(app, tx);
    }
}

/// Gives the keyboard back to the files; the drawer stays.
pub(crate) fn leave(app: &mut App, tx: &mut Tx) {
    app.shelf.revealing = None;
    if let Some(view) = shell::view_focus(app) {
        tx.focus(view, true);
    }
}

/// Escape in the drawer: narrows a selection of several rows to the cursor's, else closes the
/// drawer.
fn escape(app: &mut App, tx: &mut Tx) {
    if !app.shelf.drawer.collapse_selection() {
        close(app, tx);
    }
}

/// Where Copy here and Move here put the shelf: where a paste would land.
pub(crate) fn destination(app: &App) -> Option<Location> {
    transfer::resolve_paste_location(app, &On::Focus)
}

#[derive(Clone)]
pub(crate) struct Snapshot {
    pub(crate) entries: Vec<FileEntry>,
    ids: Vec<EntryId>,
    pub(crate) expected: strata_fs::services::ExpectedSources,
}

impl Snapshot {
    fn capture<'a>(items: impl Iterator<Item = &'a Item>) -> Self {
        let mut entries = Vec::new();
        let mut ids = Vec::new();
        let mut expected = std::collections::HashMap::new();
        for item in items {
            entries.push(item.entry.clone());
            ids.push(item.id);
            expected.insert(item.entry.location.clone(), item.expected.clone());
        }
        Self {
            entries,
            ids,
            expected: expected.into(),
        }
    }

    pub(crate) fn locations(&self) -> Vec<Location> {
        self.entries.iter().map(|e| e.location.clone()).collect()
    }

    pub(crate) fn still_staged(&self, app: &App) -> bool {
        let held: HashSet<_> = app.shelf.items.iter().map(|i| i.id).collect();
        self.ids.iter().all(|id| held.contains(id))
    }
}

fn snapshot(app: &App) -> Option<Snapshot> {
    (!app.shelf.pending.any() && !app.shelf.items.is_empty())
        .then(|| Snapshot::capture(app.shelf.items.iter()))
}
/// Copies or moves everything on the shelf into the folder shown. A copy leaves the shelf as
/// it is; what a move takes leaves it when the move reports it.
pub(crate) fn transfer_here(app: &mut App, moving: bool) -> bool {
    let Some(destination) = destination(app) else {
        return false;
    };
    let Some(sources) = snapshot(app) else {
        return false;
    };
    transfer::start_shelf_transfer(app, destination, sources, (moving, true));
    true
}

/// Asks for a folder, then copies or moves everything on the shelf there.
fn transfer_to(app: &mut App, moving: bool, tx: &mut Tx) -> bool {
    let Some(snapshot) = snapshot(app) else {
        return false;
    };
    crate::tenxer::open_shelf_transfer(app, snapshot, moving, tx);
    true
}

/// Adds the shelf's mark for the listing's entry `id` onto `marks`.
pub(crate) fn with_marks(app: &App, id: EntryId, mut marks: RowMarks) -> RowMarks {
    marks.staged = app.shelf.staged.contains(&id);
    marks
}

/// The listing ids the shelf marks rows by: they must outlive a prune of the window's ids, or
/// a shelved file listed again would come back under a new id and without its mark.
pub(crate) fn collect_ids(app: &App, out: &mut impl Extend<EntryId>) {
    out.extend(app.shelf.staged.iter().copied());
}

/// Whether `entries` hold anything the shelf would take.
pub(crate) fn can_add(app: &App, entries: &[FileEntry]) -> bool {
    let locations: Vec<Location> = entries.iter().map(|entry| entry.location.clone()).collect();
    !app.browser.is_chooser_mode() && app.shelf.takes(&locations)
}

// A notification can sit in GLib and then in a window inbox while a later drop
// reserves the same name. Order both events on the common UI thread.
thread_local! {
    static ADMISSION:Cell<u64>=const{Cell::new(0)};
    static PENDING_FORGET:RefCell<Departures>=RefCell::default();
}

fn next_admission() -> u64 {
    let next = ADMISSION.get() + 1;
    ADMISSION.set(next);
    next
}

#[derive(Default)]
struct Departures(HashMap<Location, u64>);

impl Departures {
    fn record(&mut self, locations: &[Location]) {
        let cutoff = ADMISSION.get();
        self.0
            .extend(locations.iter().cloned().map(|loc| (loc, cutoff)));
    }

    fn affects(&self, loc: &Location, admission: u64) -> bool {
        let gone = |p: &Location| self.0.get(p).is_some_and(|id| admission <= *id);
        gone(loc) || std::iter::successors(loc.parent(), Location::parent).any(|p| gone(&p))
    }

    fn apply(&self, app: &mut App) -> bool {
        let shelf = &mut app.shelf;
        let cancelled = shelf.pending.forget(self);
        if cancelled && shelf.pending.ready() {
            // Measurement can report a departure without a Tx. The inbox supplies
            // one even when every remaining worker has already finished.
            shelf.later.then(admission::drain);
        }
        let before = shelf.items.len();
        shelf.items.retain(|item| {
            !self.affects(&item.entry.location, item.admission)
                && !self.affects(&item.expected.key, item.admission)
        });
        if shelf.items.len() == before {
            return cancelled;
        }
        shelf.changed();
        true
    }
}

pub(crate) fn forget_locations(app: &mut App, moved: &[Location]) -> bool {
    let mut departures = Departures::default();
    departures.record(moved);
    departures.apply(app)
}

/// Tells every window's shelf that what was at `moved` is no longer there.
pub(crate) fn broadcast_forget_locations(moved: &[Location]) {
    if moved.is_empty() {
        return;
    }
    let schedule = PENDING_FORGET.with(|pending| {
        let mut pending = pending.borrow_mut();
        let was_empty = pending.0.is_empty();
        pending.record(moved);
        was_empty
    });
    if schedule {
        glib::idle_add_local_once(|| {
            let batch = PENDING_FORGET.with(|pending| pending.take());
            if batch.0.is_empty() {
                return;
            }
            let batch = Rc::new(batch);
            shell::for_each_window(|later| {
                let batch = Rc::clone(&batch);
                later.then(move |app, tx| {
                    let here = drawer::has_keys(app, tx);
                    let before = app.shelf.items.len();
                    let changed = batch.apply(app);
                    if here && app.shelf.items.len() < before {
                        drawer::keep_keys(app, tx);
                    }
                    changed
                });
            });
            crate::host::queues::wake_pending();
        });
    }
}

impl Shelf {
    /// Only exact paths are known before the worker resolves parent links.
    fn takes(&self, locations: &[Location]) -> bool {
        let staged: HashSet<_> = self.items.iter().map(|item| &item.entry.location).collect();
        locations.iter().any(|loc| {
            !paths::is_trash(loc) && !staged.contains(loc) && !self.pending.contains(loc)
        })
    }

    fn add_items(&mut self, items: Vec<Item>) -> usize {
        let held: HashSet<_> = self.items.iter().map(|item| item.id).collect();
        let mut keys: HashSet<_> = self.items.iter().map(|i| i.expected.key.clone()).collect();
        self.items.extend(
            items
                .into_iter()
                .filter(|i| keys.insert(i.expected.key.clone())),
        );
        let folders = self
            .items
            .iter()
            .filter(|i| i.folder)
            .map(|i| i.expected.key.clone())
            .collect();
        self.items
            .retain(|item| !has_ancestor(&item.expected.key, &folders));
        self.items.iter().filter(|i| !held.contains(&i.id)).count()
    }

    /// What the shelf holds changed: the drawer lists it again and measures it while open.
    fn changed(&mut self) {
        if let Some((id, _)) = &self.revealing
            && !self.items.iter().any(|item| item.id == *id)
        {
            self.revealing = None;
        }
        self.sync_watches();
        self.sync_rows();
        if self.drawer.is_open() {
            self.measure();
        } else {
            self.stop_measurement();
        }
    }

    fn sync_rows(&mut self) {
        self.staged = self.items.iter().map(|item| item.listed).collect();
        self.drawer
            .set_rows(self.items.iter().map(Item::row).collect());
    }
}

fn has_ancestor(location: &Location, candidates: &HashSet<Location>) -> bool {
    !candidates.is_empty()
        && std::iter::successors(location.parent(), Location::parent)
            .any(|parent| candidates.contains(&parent))
}
