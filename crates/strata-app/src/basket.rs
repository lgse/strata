// SPDX-License-Identifier: MIT

//! The basket: files and folders set aside from any folder, to copy or move together later.
//!
//! It holds references only, belongs to its window, and is its own container: a pane's
//! selection is never the basket, and adding to one leaves the other alone. The drawer at the
//! window's trailing edge lists it; rows drag out of the drawer and files drag in.

mod drawer;
mod keys;
mod measure;
#[cfg(test)]
mod tests;

use std::{cell::RefCell, collections::HashSet, rc::Rc};

use rune::Tx;
use strata_components::{
    basket_drawer::{self, BasketRow, BasketState},
    collection::element::RowMarks,
    contract::EntryId,
    filter_bar::chord::TrailingPane,
};
use strata_core::{
    i18n::{file_size, list},
    model::{FileEntry, Location, MetadataValue},
};
use strata_desktop::keys::{
    KeyPress, Map, Modifiers,
    bindings::{ADD_TO_BASKET, ESCAPE, ESCAPE_ANY_SHIFT, MOVE_TO_TRASH, OPEN_BASKET},
};

use crate::{
    App,
    chooser::floating,
    clipboard::paths,
    commands::{Action, Call, Keys, On, Outcome, Reads, Situation, Stage},
    details, listing, menus, shell,
    slots::{Later, Part, Place, Scope, Setup},
    transfer,
};

pub(crate) use drawer::{counter, panel};
pub(crate) use keys::{arm, complete, in_drawer};

/// The basket's focus scope: every key in its panel starts with it.
pub(crate) const PART: &str = basket_drawer::PANEL_KEY;

struct Item {
    id: EntryId,
    entry: FileEntry,
    folder: bool,
    size: Option<measure::Size>,
}

impl Item {
    fn new(id: EntryId, entry: FileEntry) -> Self {
        let folder = entry.is_directory() && !entry.is_symbolic_link();
        let size = match entry.size {
            MetadataValue::Known(bytes) if !folder && !entry.is_symbolic_link() => {
                Some(measure::Size::known(bytes))
            }
            _ => None,
        };
        Self {
            id,
            entry,
            folder,
            size,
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

    fn row(&self) -> BasketRow {
        let origin = self.entry.location.parent();
        let origin = origin.as_ref().map(menus::compact_path).unwrap_or_default();
        let detail = self.detail();
        let said = [&origin, &detail]
            .into_iter()
            .filter(|text| !text.is_empty());
        BasketRow {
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
    /// How many of them the basket now holds that it did not before.
    pub(crate) added: usize,
    /// How many it will not take: what is in Trash.
    pub(crate) refused: usize,
}

pub(crate) struct Basket {
    items: Vec<Item>,
    staged: HashSet<EntryId>,
    drawer: BasketState,
    /// A drag the basket would take is over the header's pill.
    counter_hover: bool,
    measure_generation: u64,
    later: Later<App>,
    measurement: Option<glib::JoinHandle<()>>,
    total: measure::Size,
}

impl Part for Basket {
    const SCOPE: Scope = Scope::Window;
    // The shell puts the drawer beside the files itself (`panel`); nothing floats.
    const PLACE: Place<App> = Place::Ambient(|_, _| None);

    fn new(setup: &Setup<'_>) -> Self {
        Self {
            items: Vec::new(),
            staged: HashSet::new(),
            drawer: BasketState::new(),
            counter_hover: false,
            measure_generation: 0,
            later: setup.later.clone(),
            measurement: None,
            total: measure::Size::default(),
        }
    }

    fn poll(app: &mut App, _: f64, tx: &mut Tx) -> bool {
        drawer::tick(app, tx)
    }

    const COMMANDS: &'static [Action<App>] = &[
        Action::new("add-to-basket", add_command)
            .command(ADD_TO_BASKET)
            .keys(&[Keys::at(
                Stage::FileCommands,
                &[ADD_TO_BASKET.ignoring(Modifiers::empty())],
            )
            .when(|_, at| !at.text() && !at.beside_files())]),
        Action::new("open-basket", |app, _, tx| {
            toggle(app, tx);
            Outcome::Ran
        })
        .command(OPEN_BASKET)
        .keys(&[Keys::at(
            Stage::FileCommands,
            &[OPEN_BASKET.ignoring(Modifiers::empty())],
        )
        .when(|app, at| !app.browser.is_chooser_mode() && !at.text())]),
        Action::new("basket-escape", |app, _, tx| {
            escape(app, tx);
            Outcome::Ran
        })
        .command(ESCAPE)
        .keys(&[Keys::at(Stage::DirectCommands, &[ESCAPE_ANY_SHIFT]).when(in_basket)]),
        Action::new("basket-take-out", |app, _, tx| {
            take_out_targets(app, tx);
            Outcome::Ran
        })
        .keys(&[Keys {
            stage: Stage::DirectCommands,
            reads: Reads::Press(reads_delete),
            when: in_basket,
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

fn in_basket(_: &App, at: &Situation) -> bool {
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
    let added = add(app, entries);
    keys::flash_added(app, added, tx);
    Outcome::Ran
}

/// Whether the basket takes `entry`: anything but what is in Trash, which cannot be copied out
/// as it is and would be moved by restoring it.
fn stageable(entry: &FileEntry) -> bool {
    !paths::is_trash(&entry.location)
}

/// Puts `entries` in the basket. One already there, or inside a folder already there, is
/// skipped; a folder taken in replaces what the basket held from inside it.
pub(crate) fn add(app: &mut App, entries: Vec<FileEntry>) -> Added {
    if app.browser.is_chooser_mode() {
        return Added::default();
    }
    let offered = entries.len();
    let entries: Vec<(EntryId, FileEntry)> = entries
        .into_iter()
        .filter(stageable)
        .map(|entry| (shell::id_of(app, &entry.location), entry))
        .collect();
    let refused = offered - entries.len();
    let added = app.basket.add_entries(entries);
    if added > 0 {
        app.basket.changed();
    }
    Added { added, refused }
}

/// Puts what is at `locations` in the basket: what an open folder lists goes in now, the rest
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
        measure::add_queried(&app.basket.later, unknown);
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

/// Takes the rows `ids` out of the basket.
pub(crate) fn take_out(app: &mut App, ids: &[EntryId]) -> usize {
    let before = app.basket.items.len();
    app.basket.items.retain(|item| !ids.contains(&item.id));
    let taken = before - app.basket.items.len();
    if taken > 0 {
        app.basket.changed();
    }
    taken
}

/// Takes out the drawer's selected rows, or its cursor's row.
fn take_out_targets(app: &mut App, tx: &mut Tx) {
    let ids = app.basket.drawer.targets();
    if take_out(app, &ids) > 0 {
        drawer::keep_keys(app, tx);
    }
}

pub(crate) fn empty(app: &mut App) -> bool {
    if app.basket.items.is_empty() {
        return false;
    }
    app.basket.items.clear();
    app.basket.changed();
    true
}

pub(crate) fn is_open(app: &App) -> bool {
    app.basket.drawer.is_open()
}

/// The open drawer, as the pane a chord's panel of next keys keeps clear of: the panel would
/// otherwise cover the folder the drawer says it copies into, and its buttons.
pub(crate) fn beside_chords(app: &App) -> Option<TrailingPane<'static>> {
    is_open(app).then_some(TrailingPane {
        key: PART,
        width: basket_drawer::WIDTH,
    })
}

/// Shows the drawer and gives it the keyboard when it lists anything.
pub(crate) fn open(app: &mut App, tx: &mut Tx) {
    if app.browser.is_chooser_mode() {
        return;
    }
    if !app.basket.drawer.is_open() {
        app.basket.drawer.set_open(true);
        app.basket.invalidate_measurements();
        app.basket.changed();
    }
    drawer::take_keys(app, tx);
}

/// Hides the drawer; what it lists stays. The keyboard goes back to the files if it was here.
pub(crate) fn close(app: &mut App, tx: &mut Tx) {
    if !app.basket.drawer.is_open() {
        return;
    }
    let here = Situation::of(app, tx).within(PART);
    app.basket.drawer.set_open(false);
    app.basket.stop_measurement();
    if here {
        leave(app, tx);
    }
}

/// Whether toggling the basket from here closes it rather than showing or entering it.
pub(super) fn toggle_closes(app: &App, tx: &Tx) -> bool {
    is_open(app) && (drawer::has_keys(app, tx) || app.basket.items.is_empty())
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
    if !app.basket.drawer.collapse_selection() {
        close(app, tx);
    }
}

/// Where Copy here and Move here put the basket: where a paste would land.
pub(crate) fn destination(app: &App) -> Option<Location> {
    transfer::resolve_paste_location(app, &On::Focus)
}

fn sources(app: &App) -> Vec<Location> {
    app.basket
        .items
        .iter()
        .map(|item| item.entry.location.clone())
        .collect()
}

/// Copies or moves everything in the basket into the folder shown. A copy leaves the basket as
/// it is; what a move takes leaves it when the move reports it.
pub(crate) fn transfer_here(app: &mut App, moving: bool) -> bool {
    let Some(destination) = destination(app) else {
        return false;
    };
    let sources = sources(app);
    if sources.is_empty() {
        return false;
    }
    transfer::start_basket_transfer(app, destination, sources, moving);
    true
}

/// Asks for a folder, then copies or moves everything in the basket there.
pub(crate) fn transfer_to(app: &mut App, moving: bool) -> bool {
    let sources = sources(app);
    if sources.is_empty() {
        return false;
    }
    floating::choose_transfer(app, sources, moving);
    true
}

/// Shows the row `id` where its file is.
fn reveal(app: &mut App, id: EntryId) {
    let Some(item) = app.basket.items.iter().find(|item| item.id == id) else {
        return;
    };
    let target = item.entry.location.clone();
    if let Some(folder) = target.parent() {
        app.browser.clone().reveal_locations(folder, vec![target]);
    }
}

/// Adds the basket's mark for entry `id` onto `marks`.
pub(crate) fn with_marks(app: &App, id: EntryId, mut marks: RowMarks) -> RowMarks {
    marks.staged = app.basket.staged.contains(&id);
    marks
}

/// Whether `entries` hold anything the basket would take.
pub(crate) fn can_add(app: &App, entries: &[FileEntry]) -> bool {
    let locations: Vec<Location> = entries.iter().map(|entry| entry.location.clone()).collect();
    !app.browser.is_chooser_mode() && app.basket.takes(&locations)
}

/// Lets go of what was at `moved`: it was moved, renamed or removed.
pub(crate) fn forget_locations(app: &mut App, moved: &[Location]) -> bool {
    if !app.basket.remove_moved(moved) {
        return false;
    }
    app.basket.changed();
    true
}

thread_local! {
    static PENDING_FORGET: RefCell<Vec<Location>> = const { RefCell::new(Vec::new()) };
}

/// Tells every window's basket that what was at `moved` is no longer there.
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

impl Basket {
    /// Whether anything at `locations` would go in: not in Trash, not here already, and not
    /// inside a folder that is.
    fn takes(&self, locations: &[Location]) -> bool {
        let staged: HashSet<_> = self.items.iter().map(|item| &item.entry.location).collect();
        let folders = self.folders();
        locations.iter().any(|location| {
            !paths::is_trash(location)
                && !staged.contains(location)
                && !has_ancestor(location, &folders)
        })
    }

    fn folders(&self) -> HashSet<Location> {
        self.items
            .iter()
            .filter(|item| item.folder)
            .map(|item| item.entry.location.clone())
            .collect()
    }

    /// Adds `entries` and answers how many of them the basket now holds.
    fn add_entries(&mut self, entries: Vec<(EntryId, FileEntry)>) -> usize {
        let mut known: HashSet<_> = self
            .items
            .iter()
            .map(|item| item.entry.location.clone())
            .collect();
        let held = known.clone();
        let existing_folders = self.folders();
        for (id, entry) in entries {
            if !has_ancestor(&entry.location, &existing_folders)
                && known.insert(entry.location.clone())
            {
                self.items.push(Item::new(id, entry));
            }
        }
        // A transfer must never move a folder and then try to move one of its children.
        let folders = self.folders();
        if !folders.is_empty() {
            self.items
                .retain(|item| !has_ancestor(&item.entry.location, &folders));
        }
        self.items
            .iter()
            .filter(|item| !held.contains(&item.entry.location))
            .count()
    }

    fn remove_moved(&mut self, moved: &[Location]) -> bool {
        if self.items.is_empty() || moved.is_empty() {
            return false;
        }
        let before = self.items.len();
        let moved: HashSet<_> = moved.iter().cloned().collect();
        self.items.retain(|item| {
            !moved.contains(&item.entry.location) && !has_ancestor(&item.entry.location, &moved)
        });
        self.items.len() != before
    }

    /// What the basket holds changed: the drawer lists it again and measures it while open.
    fn changed(&mut self) {
        self.sync_rows();
        if self.drawer.is_open() {
            self.measure();
        } else {
            self.stop_measurement();
        }
    }

    fn sync_rows(&mut self) {
        self.staged = self.items.iter().map(|item| item.id).collect();
        self.drawer
            .set_rows(self.items.iter().map(Item::row).collect());
    }
}

fn has_ancestor(location: &Location, candidates: &HashSet<Location>) -> bool {
    !candidates.is_empty()
        && std::iter::successors(location.parent(), Location::parent)
            .any(|parent| candidates.contains(&parent))
}
