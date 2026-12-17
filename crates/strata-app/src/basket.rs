// SPDX-License-Identifier: MIT

mod measure;
mod selection;
#[cfg(test)]
mod tests;
mod view;

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
};

use rune::Tx;
use strata_core::model::{FileEntry, Location, MetadataValue};
use strata_desktop::keys::{
    Modifiers,
    bindings::{ADD_TO_BASKET, OPEN_BASKET},
};

use crate::{
    App,
    chooser::floating,
    commands::{Action, Call, Holds, Keys, Outcome, Stage},
    slots::{Later, Part, Place, Scope, Setup, TabKey},
    transfer,
};

pub(crate) use selection::{clear_selection, operation_targets, sync_pending, targets, toggle};
pub(crate) use view::counter;

struct Item {
    id: u64,
    entry: FileEntry,
    folder: bool,
    size: Option<measure::Size>,
    capabilities: (Option<bool>, Option<bool>),
}

impl Item {
    fn new(id: u64, entry: FileEntry) -> Self {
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
            capabilities: (None, None),
        }
    }
}

#[derive(Default)]
struct Added {
    changed: bool,
    evicted: bool,
}

pub(crate) struct Basket {
    items: Vec<Item>,
    stashed: Vec<Item>,
    next_item_id: u64,
    open: bool,
    mounted: bool,
    selecting: bool,
    pane: Option<selection::Pane>,
    touched_panes: HashSet<(TabKey, Location)>,
    revision: u64,
    measure_generation: u64,
    later: Later<App>,
    measurement: Option<glib::JoinHandle<()>>,
    total: measure::Size,
}

impl Part for Basket {
    const SCOPE: Scope = Scope::Window;
    const PLACE: Place<App> = Place::Dialogs(view::build);

    fn new(setup: &Setup<'_>) -> Self {
        Self {
            items: Vec::new(),
            stashed: Vec::new(),
            next_item_id: 0,
            open: false,
            mounted: false,
            selecting: false,
            pane: None,
            touched_panes: HashSet::new(),
            revision: 0,
            measure_generation: 0,
            later: setup.later.clone(),
            measurement: None,
            total: measure::Size::default(),
        }
    }

    fn poll(app: &mut App, _: f64, _: &mut Tx) -> bool {
        selection::restore(app)
    }

    fn keyboard(app: &App) -> Option<Holds> {
        app.basket.open.then_some(Holds::Modal { field: false })
    }

    const COMMANDS: &'static [Action<App>] = &[
        Action::new("add-to-basket", add)
            .command(ADD_TO_BASKET)
            .keys(&[Keys::at(
                Stage::FileCommands,
                &[ADD_TO_BASKET.ignoring(Modifiers::empty())],
            )
            .when(|_, at| !at.text() && !at.within("preview"))]),
        Action::new("open-basket", |app, _, _| {
            open(app);
            Outcome::Ran
        })
        .command(OPEN_BASKET)
        .keys(&[Keys::at(
            Stage::FileCommands,
            &[OPEN_BASKET.ignoring(Modifiers::empty())],
        )
        .when(|_, at| !at.text())]),
    ];
}

fn add(app: &mut App, call: &Call<'_>, _: &mut Tx) -> Outcome {
    if app.browser.is_chooser_mode() || crate::shell::preferences(app).tenxer_mode {
        return Outcome::Declined;
    }
    let entries = transfer::selected_entries(app, &call.on);
    if entries.is_empty() {
        return Outcome::Declined;
    }
    app.basket.extend(entries);
    refresh_capabilities(app);
    Outcome::Ran
}

pub(crate) fn cached_capabilities_map(
    app: &App,
) -> HashMap<&Location, (Option<bool>, Option<bool>)> {
    app.basket
        .items
        .iter()
        .chain(&app.basket.stashed)
        .map(|item| (&item.entry.location, item.capabilities))
        .collect()
}

pub(crate) fn refresh_capabilities(app: &mut App) {
    if app.basket.items.is_empty() && app.basket.stashed.is_empty() {
        return;
    }
    let live = crate::trash::open_folder_capabilities(app);
    if live.is_empty() {
        return;
    }
    for item in app
        .basket
        .items
        .iter_mut()
        .chain(app.basket.stashed.iter_mut())
    {
        let Some((trash, delete)) =
            crate::trash::lookup_folder_capabilities(&live, &item.entry.location)
        else {
            continue;
        };
        if trash.is_some() {
            item.capabilities.0 = trash;
        }
        if delete.is_some() {
            item.capabilities.1 = delete;
        }
    }
}

pub(crate) fn defer_reconcile(app: &mut App) {
    app.basket.pane = None;
}

pub(crate) fn open(app: &mut App) {
    if app.browser.is_chooser_mode() {
        return;
    }
    selection::sync_pending(app);
    app.basket.open = true;
    app.basket.mounted = true;
    app.basket.invalidate_measurements();
    app.basket.measure();
}

/// Keeps Default-mode explicit staging separate from 10xer transient Space selection.
pub(crate) fn on_mode_change(app: &mut App, tenxer: bool) {
    if tenxer {
        if !app.basket.selecting && !app.basket.items.is_empty() {
            app.basket.stashed = std::mem::take(&mut app.basket.items);
            app.basket.open = false;
            app.basket.changed();
        }
        return;
    }
    selection::clear_selection(app);
    if !app.basket.stashed.is_empty() {
        app.basket.items = std::mem::take(&mut app.basket.stashed);
        app.basket.changed();
    }
}

fn close(app: &mut App) {
    app.basket.open = false;
    app.basket.stop_measurement();
}

fn clear(app: &mut App) {
    if app.basket.selecting {
        selection::clear_fills(app);
    }
    app.basket.items.clear();
    app.basket.changed();
}

pub(super) fn remove_exact(app: &mut App, location: &Location) -> bool {
    let before = app.basket.items.len();
    app.basket
        .items
        .retain(|item| item.entry.location != *location);
    if app.basket.items.len() == before {
        return false;
    }
    app.basket.pane = None;
    if app.basket.selecting {
        if app.basket.items.is_empty() {
            selection::clear_fills(app);
        } else {
            selection::sync_all_fills(app);
        }
    }
    app.basket.changed();
    true
}

pub(crate) fn forget_locations(app: &mut App, moved: &[Location]) -> bool {
    let was_selecting = app.basket.selecting;
    let active_changed = app.basket.remove_moved(moved);
    let stashed_changed = remove_moved_from(&mut app.basket.stashed, moved);
    if !active_changed {
        return stashed_changed;
    }
    if was_selecting {
        if app.basket.items.is_empty() {
            selection::clear_fills(app);
        } else {
            selection::sync_all_fills(app);
        }
    }
    app.basket.changed();
    true
}

thread_local! {
    static PENDING_FORGET: RefCell<Vec<Location>> = const { RefCell::new(Vec::new()) };
}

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
            let batch: std::rc::Rc<[Location]> = batch.into();
            crate::shell::for_each_window(|later| {
                let batch = std::rc::Rc::clone(&batch);
                later.then(move |app, _| forget_locations(app, &batch));
            });
        });
    }
}

pub(crate) fn broadcast_forget_trash() {
    crate::shell::for_each_window(|later| {
        later.then(|app, _| {
            let trash: Vec<Location> = app
                .basket
                .items
                .iter()
                .chain(&app.basket.stashed)
                .filter(|item| crate::clipboard::paths::is_trash(&item.entry.location))
                .map(|item| item.entry.location.clone())
                .collect();
            forget_locations(app, &trash)
        });
    });
}

pub(crate) fn broadcast_prune_missing_trash() {
    crate::shell::for_each_window(|later| {
        later.then(|app, _| {
            measure::prune_missing_trash(app);
            false
        });
    });
}

fn choose(app: &mut App, moving: bool) {
    let sources = app
        .basket
        .items
        .iter()
        .map(|item| item.entry.location.clone())
        .collect();
    close(app);
    floating::choose_transfer(app, sources, moving);
}

impl Basket {
    pub(crate) fn can_add(&self, entries: &[FileEntry]) -> bool {
        if self.selecting || entries.is_empty() {
            return false;
        }
        if self.items.is_empty() {
            return true;
        }
        let staged: HashSet<_> = self.items.iter().map(|item| &item.entry.location).collect();
        let folders = self.folders();
        entries.iter().any(|entry| {
            !staged.contains(&entry.location) && !has_ancestor(&entry.location, &folders)
        })
    }

    fn folders(&self) -> HashSet<Location> {
        self.items
            .iter()
            .filter(|item| item.folder)
            .map(|item| item.entry.location.clone())
            .collect()
    }

    fn extend(&mut self, entries: Vec<FileEntry>) -> Added {
        let added = self.add_entries(entries);
        if added.changed {
            self.changed();
        }
        added
    }

    fn add_entries(&mut self, entries: Vec<FileEntry>) -> Added {
        if entries.is_empty() {
            return Added::default();
        }
        let mut known: HashSet<_> = self
            .items
            .iter()
            .map(|i| i.entry.location.clone())
            .collect();
        let existing_folders = self.folders();
        let before = self.items.len();
        for entry in entries {
            if !has_ancestor(&entry.location, &existing_folders)
                && known.insert(entry.location.clone())
            {
                let id = self.next_item_id;
                self.next_item_id = self.next_item_id.wrapping_add(1);
                self.items.push(Item::new(id, entry));
            }
        }
        let after_add = self.items.len();
        if after_add == before {
            return Added::default();
        }
        // A transfer must never move a folder and then try to move one of its children.
        let folders = self.folders();
        if !folders.is_empty() {
            self.items
                .retain(|item| !has_ancestor(&item.entry.location, &folders));
        }
        Added {
            changed: true,
            evicted: self.items.len() < after_add,
        }
    }

    fn remove_moved(&mut self, moved: &[Location]) -> bool {
        if !remove_moved_from(&mut self.items, moved) {
            return false;
        }
        self.pane = None;
        true
    }

    fn changed(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        if self.items.is_empty() {
            self.open = false;
            self.selecting = false;
            self.pane = None;
            self.touched_panes.clear();
        }
        if self.open {
            self.measure();
        } else {
            self.stop_measurement();
        }
    }
}

fn remove_moved_from(items: &mut Vec<Item>, moved: &[Location]) -> bool {
    if items.is_empty() || moved.is_empty() {
        return false;
    }
    let before = items.len();
    let moved: HashSet<_> = moved.iter().cloned().collect();
    items.retain(|item| !location_removed(&item.entry, &moved));
    items.len() != before
}

fn location_removed(entry: &FileEntry, moved: &HashSet<Location>) -> bool {
    if moved.contains(&entry.location) || has_ancestor(&entry.location, moved) {
        return true;
    }
    if crate::clipboard::paths::is_trash(&entry.location)
        && let Some(native) = entry.thumbnail_path.as_ref().map(Location::local)
    {
        return moved.contains(&native) || has_ancestor(&native, moved);
    }
    false
}

fn has_ancestor(location: &Location, candidates: &HashSet<Location>) -> bool {
    !candidates.is_empty()
        && std::iter::successors(location.parent(), Location::parent)
            .any(|parent| candidates.contains(&parent))
}
