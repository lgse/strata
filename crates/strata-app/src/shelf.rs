// SPDX-License-Identifier: MIT

//! The shelf: files and folders set aside from any folder, to copy or move together later.
//!
//! It holds references only, belongs to its window, and is its own container: a pane's
//! selection is never the shelf, and adding to one leaves the other alone. The drawer at the
//! window's trailing edge lists it; rows drag out of the drawer and files drag in.

mod drawer;
mod keys;
mod measure;
#[cfg(test)]
mod tests;

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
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
    Active, KeyPress, Map, Modifiers,
    bindings::{ADD_TO_SHELF, ESCAPE, ESCAPE_ANY_SHIFT, LEFT, MOVE_TO_TRASH, OPEN_SHELF},
};
use strata_fs::app::{Browser, BrowserEvent};

use crate::{
    App,
    clipboard::paths,
    commands::{Action, Call, Keys, On, Outcome, Reads, Situation, Stage},
    details, listing, menus, shell,
    slots::{Heard, Later, Listener, Part, Place, Scope, Setup},
    transfer,
};

pub(crate) use drawer::{counter, panel};
pub(crate) use keys::{arm, complete, in_drawer};

/// The shelf's focus scope: every key in its panel starts with it.
pub(crate) const PART: &str = shelf_drawer::PANEL_KEY;

struct Item {
    /// This item's row in the drawer. Its own id and not the listing's for the same file: the
    /// two rows can be drawn in one frame, and the views take one id for one row.
    id: EntryId,
    /// The id the listing knows the file by, which is how its row there gets the shelf's mark.
    listed: EntryId,
    entry: FileEntry,
    canonical: Option<PathBuf>,
    folder: bool,
    size: Option<measure::Size>,
    identity: Option<measure::SourceIdentity>,
}

impl Item {
    fn new(id: EntryId, listed: EntryId, entry: FileEntry, canonical: &mut Canonical) -> Self {
        let canonical = canonical.of(&entry.location);
        let folder = entry.is_directory() && !entry.is_symbolic_link();
        let size = match entry.size {
            MetadataValue::Known(bytes) if !folder && !entry.is_symbolic_link() => {
                Some(measure::Size::known(bytes))
            }
            _ => None,
        };
        let identity = entry
            .location
            .native_path()
            .and_then(measure::SourceIdentity::capture_local);
        Self {
            id,
            listed,
            entry,
            canonical,
            folder,
            size,
            identity,
        }
    }

    /// A folder's item count, or a file's size, once known.
    fn detail(&self) -> String {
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

    /// Updates a staged regular file's cached size from a refreshed listing entry.
    fn apply_listed_size(&mut self, entry: &FileEntry) -> bool {
        if self.folder
            || self.entry.is_symbolic_link()
            || entry.is_directory()
            || entry.is_symbolic_link()
        {
            return false;
        }
        let MetadataValue::Known(bytes) = entry.size else {
            let cleared_size = self.size.take().is_some();
            let cleared_entry = std::mem::replace(&mut self.entry.size, MetadataValue::Unknown)
                != MetadataValue::Unknown;
            return cleared_size || cleared_entry;
        };
        let differs = self
            .size
            .is_none_or(|size| size.bytes() != bytes || size.incomplete)
            || self.entry.size != MetadataValue::Known(bytes);
        if differs {
            self.size = Some(measure::Size::known(bytes));
            self.entry.size = MetadataValue::Known(bytes);
        }
        differs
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
    add_generation: u64,
    measure_generation: u64,
    later: Later<App>,
    pending_adds: Vec<glib::JoinHandle<()>>,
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
            add_generation: 0,
            measure_generation: 0,
            later: setup.later.clone(),
            pending_adds: Vec::new(),
            measurement: None,
            total: measure::Size::default(),
        }
    }

    fn listen(_: &Setup<'_>) -> Option<Listener<App>> {
        Some(Box::new(hear_listing))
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
        Action::new("shelf-leave", leave_command)
            .command(LEFT)
            .keys(&[Keys::at(
                Stage::PreviewNavigation,
                &[LEFT.ignoring(Modifiers::empty())],
            )
            .when(in_shelf)]),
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

fn leave_command(app: &mut App, call: &Call<'_>, tx: &mut Tx) -> Outcome {
    if let Some(press) = call.press
        && shell::live_keys(app).type_to_search_active()
        && press
            .text()
            .is_some_and(|ch| !ch.is_whitespace() && !ch.is_control())
    {
        return Outcome::Declined;
    }
    leave(app, tx);
    Outcome::Ran
}

fn add_command(app: &mut App, call: &Call<'_>, tx: &mut Tx) -> Outcome {
    if app.browser.is_chooser_mode() {
        return Outcome::Declined;
    }
    let entries = transfer::selected_entries(app, &call.on);
    if entries.is_empty() {
        return Outcome::Declined;
    }
    let added = add(app, entries);
    keys::flash_added(app, added, tx);
    Outcome::Ran
}

/// Whether the shelf takes `entry`: anything but what is in Trash, which cannot be copied out
/// as it is and would be moved by restoring it.
fn stageable(entry: &FileEntry) -> bool {
    !paths::is_trash(&entry.location)
}

/// Puts `entries` on the shelf. One already there, or inside a folder already there, is
/// skipped; a folder taken in replaces what the shelf held from inside it.
pub(crate) fn add(app: &mut App, entries: Vec<FileEntry>) -> Added {
    if app.browser.is_chooser_mode() {
        return Added::default();
    }
    let offered = entries.len();
    let mut canonical = Canonical::default();
    let items: Vec<Item> = entries
        .into_iter()
        .filter(stageable)
        .map(|entry| {
            let listed = shell::id_of(app, &entry.location);
            Item::new(shell::fresh_id(app), listed, entry, &mut canonical)
        })
        .collect();
    let refused = offered - items.len();
    let added = app.shelf.add_items(items);
    if added > 0 {
        app.shelf.changed();
    }
    Added { added, refused }
}

/// Puts what is at `locations` on the shelf: what an open folder lists goes in now, the rest
/// once its file has been asked what it is.
pub(crate) fn add_locations(app: &mut App, locations: Vec<Location>) -> Added {
    let (known, unknown): (Vec<_>, Vec<_>) = locations
        .into_iter()
        .map(|location| listed_entry(app, &location).ok_or(location))
        .partition(Result::is_ok);
    let known = known.into_iter().filter_map(Result::ok).collect();
    let unknown: Vec<Location> = unknown.into_iter().filter_map(Result::err).collect();
    let added = add(app, known);
    if !unknown.is_empty() {
        measure::add_queried(&mut app.shelf, unknown);
    }
    added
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
    app.shelf.cancel_pending_adds();
    if app.shelf.items.is_empty() {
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

/// Copies or moves everything on the shelf into the folder shown. A copy leaves the shelf as
/// it is; what a move takes leaves it when the move reports it.
pub(crate) fn transfer_here(app: &mut App, moving: bool) -> bool {
    let Some(destination) = destination(app) else {
        return false;
    };
    if app.shelf.items.is_empty() {
        return false;
    }
    measure::verify_and_transfer(app, destination, moving);
    true
}

/// Cloned entries currently held on the shelf.
pub(crate) fn entries(app: &App) -> Vec<FileEntry> {
    app.shelf
        .items
        .iter()
        .map(|item| item.entry.clone())
        .collect()
}

/// Verifies every shelf item without following symlinks and transfers the valid items into
/// `destination` in place, keeping the active listing's cursor intact.
pub(crate) fn transfer_in_place(app: &mut App, destination: Location, moving: bool) {
    if app.shelf.items.is_empty() {
        return;
    }
    measure::verify_and_run(app, move |app, valid| {
        transfer::start_in_place_transfer(
            app,
            transfer::InPlaceTransfer {
                destination,
                sources: valid,
                move_sources: moving,
                replace_cursor: false,
            },
        );
    });
}

/// Shows the row `id` where its file is.
fn reveal(app: &mut App, id: EntryId) {
    let Some(item) = app.shelf.items.iter().find(|item| item.id == id) else {
        return;
    };
    let target = item.entry.location.clone();
    if let Some(folder) = target.parent() {
        app.browser.clone().reveal_locations(folder, vec![target]);
    }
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

/// Lets go of what was at `moved`: it was moved, renamed or removed.
pub(crate) fn forget_locations(app: &mut App, moved: &[Location]) -> bool {
    if !app.shelf.remove_moved(moved) {
        return false;
    }
    app.shelf.changed();
    true
}

thread_local! {
    static PENDING_FORGET: RefCell<Vec<Location>> = const { RefCell::new(Vec::new()) };
}

/// Tells every window's shelf that what was at `moved` is no longer there.
pub(crate) fn broadcast_forget_locations(moved: &[Location]) {
    if moved.is_empty() {
        return;
    }
    let schedule = PENDING_FORGET.with(|pending| {
        let mut pending = pending.borrow_mut();
        let was_empty = pending.is_empty();
        pending.extend(moved.iter().cloned());
        was_empty
    });
    if schedule {
        glib::idle_add_local_once(|| {
            let batch: Vec<Location> = PENDING_FORGET.with(|pending| pending.take());
            if batch.is_empty() {
                return;
            }
            let batch: Rc<[Location]> = batch.into();
            shell::for_each_window(|later| {
                let batch = Rc::clone(&batch);
                later.then(move |app, _| forget_locations(app, &batch));
            });
        });
    }
}

impl Shelf {
    /// Whether anything at `locations` would go in: not in Trash, not here already, and not
    /// inside a folder that is.
    fn takes(&self, locations: &[Location]) -> bool {
        let staged = LocationSet::from_items(self.items.iter());
        let folders = self.folders();
        let mut canonical = Canonical::default();
        locations.iter().any(|location| {
            if paths::is_trash(location) {
                return false;
            }
            let path = canonical.of(location);
            !staged.contains(location, path.as_deref())
                && !folders.covers(location, path.as_deref())
        })
    }

    fn folders(&self) -> LocationSet {
        LocationSet::from_items(self.items.iter().filter(|item| item.folder))
    }

    /// Adds `items` and answers how many of them the shelf now holds.
    fn add_items(&mut self, items: Vec<Item>) -> usize {
        let mut known = LocationSet::from_items(self.items.iter());
        let held = known.clone();
        let existing_folders = self.folders();
        for item in items {
            let canonical = item.canonical.as_deref();
            if !existing_folders.covers(&item.entry.location, canonical)
                && known.insert(&item.entry.location, canonical)
            {
                self.items.push(item);
            }
        }
        // A transfer must never move a folder and then try to move one of its children.
        self.retain_uncovered();
        self.items
            .iter()
            .filter(|item| !held.contains(&item.entry.location, item.canonical.as_deref()))
            .count()
    }

    fn retain_uncovered(&mut self) {
        let folders = self.folders();
        if !folders.is_empty() {
            self.items
                .retain(|item| !folders.covers(&item.entry.location, item.canonical.as_deref()));
        }
    }

    fn remove_moved(&mut self, moved: &[Location]) -> bool {
        if self.items.is_empty() || moved.is_empty() {
            return false;
        }
        let before = self.items.len();
        let moved = LocationSet::from_locations(moved);
        self.items.retain(|item| {
            let canonical = item.canonical.as_deref();
            !moved.contains(&item.entry.location, canonical)
                && !moved.covers(&item.entry.location, canonical)
        });
        self.items.len() != before
    }

    /// What the shelf holds changed: the drawer lists it again and measures it while open.
    fn changed(&mut self) {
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

    fn apply_listing_updates(&mut self, updates: Vec<(usize, FileEntry)>) -> bool {
        let mut changed = false;
        for (index, entry) in updates {
            changed |= self.items[index].apply_listed_size(&entry);
        }
        if !changed {
            return false;
        }
        self.measure();
        self.sync_rows();
        true
    }
}

fn hear_listing(event: &BrowserEvent, browser: &Browser, heard: &mut Heard<'_, App>) {
    let depth = match event {
        BrowserEvent::LoadFinished { depth, .. } | BrowserEvent::EntriesSpliced { depth, .. } => {
            *depth
        }
        _ => return,
    };
    let Some(folder) = browser.location_at(depth) else {
        return;
    };
    heard.then(move |app, _| refresh_from_listing(app, depth, &folder));
}

fn refresh_from_listing(app: &mut App, depth: usize, folder: &Location) -> bool {
    if app.shelf.items.is_empty() || !app.shelf.drawer.is_open() {
        return false;
    }
    if app.browser.location_at(depth).as_ref() != Some(folder) {
        return false;
    }
    let staged: HashMap<&Location, usize> = app
        .shelf
        .items
        .iter()
        .enumerate()
        .filter(|(_, item)| item.entry.location.parent().as_ref() == Some(folder))
        .map(|(index, item)| (&item.entry.location, index))
        .collect();
    if staged.is_empty() {
        return false;
    }
    let Some(updates) = app.browser.with_column_entries(depth, |entries| {
        entries
            .iter()
            .filter_map(|entry| {
                staged
                    .get(&entry.location)
                    .map(|&index| (index, entry.clone()))
            })
            .collect::<Vec<_>>()
    }) else {
        return false;
    };
    app.shelf.apply_listing_updates(updates)
}

/// Locations as given, and as `Canonical` resolves them, so a path through a symlinked folder
/// meets the real one.
#[derive(Clone)]
struct LocationSet {
    locations: HashSet<Location>,
    paths: HashSet<PathBuf>,
}

impl LocationSet {
    fn from_items<'a>(items: impl Iterator<Item = &'a Item>) -> Self {
        let mut locations = HashSet::new();
        let mut paths = HashSet::new();
        for item in items {
            locations.insert(item.entry.location.clone());
            if let Some(path) = &item.canonical {
                paths.insert(path.clone());
            }
        }
        Self { locations, paths }
    }

    fn from_locations(raw: &[Location]) -> Self {
        let mut canonical = Canonical::default();
        let mut locations = HashSet::new();
        let mut paths = HashSet::new();
        for location in raw {
            locations.insert(location.clone());
            if let Some(path) = canonical.of(location) {
                paths.insert(path);
            }
        }
        Self { locations, paths }
    }

    fn is_empty(&self) -> bool {
        self.locations.is_empty() && self.paths.is_empty()
    }

    fn contains(&self, location: &Location, canonical: Option<&Path>) -> bool {
        self.locations.contains(location) || canonical.is_some_and(|path| self.paths.contains(path))
    }

    fn covers(&self, location: &Location, canonical: Option<&Path>) -> bool {
        has_ancestor(location, &self.locations)
            || canonical.is_some_and(|path| has_path_ancestor(path, &self.paths))
    }

    fn insert(&mut self, location: &Location, canonical: Option<&Path>) -> bool {
        if self.contains(location, canonical) {
            return false;
        }
        self.locations.insert(location.clone());
        if let Some(path) = canonical {
            self.paths.insert(path.to_path_buf());
        }
        true
    }
}

/// Native paths with their parent folder resolved: a path through a symlinked folder becomes
/// the real one, while a staged symlink stays itself. Each folder is resolved once, since a
/// drag over the shelf asks again on every move.
#[derive(Default)]
struct Canonical(HashMap<PathBuf, Option<PathBuf>>);

impl Canonical {
    fn of(&mut self, location: &Location) -> Option<PathBuf> {
        let path = location.native_path()?;
        let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
            return std::fs::canonicalize(path).ok();
        };
        self.0
            .entry(parent.to_path_buf())
            .or_insert_with(|| std::fs::canonicalize(parent).ok())
            .as_ref()
            .map(|parent| parent.join(name))
    }
}

fn has_ancestor(location: &Location, candidates: &HashSet<Location>) -> bool {
    !candidates.is_empty()
        && std::iter::successors(location.parent(), Location::parent)
            .any(|parent| candidates.contains(&parent))
}

fn has_path_ancestor(path: &Path, candidates: &HashSet<PathBuf>) -> bool {
    !candidates.is_empty()
        && path
            .ancestors()
            .skip(1)
            .any(|parent| candidates.contains(parent))
}
