// SPDX-License-Identifier: MIT

mod measure;
mod selection;
#[cfg(test)]
mod tests;
mod view;

use std::collections::HashSet;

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

pub(crate) use selection::{clear_selection, targets, toggle};
pub(crate) use view::{counter, indicator};

struct Item {
    entry: FileEntry,
    folder: bool,
    size: Option<measure::Size>,
}

impl From<FileEntry> for Item {
    fn from(entry: FileEntry) -> Self {
        let folder = entry.is_directory() && !entry.is_symbolic_link();
        let size = match entry.size {
            MetadataValue::Known(bytes) if !folder => Some(measure::Size::known(bytes)),
            _ => None,
        };
        Self {
            entry,
            folder,
            size,
        }
    }
}

pub(crate) struct Basket {
    items: Vec<Item>,
    open: bool,
    mounted: bool,
    selecting: bool,
    pane: Option<selection::Pane>,
    touched_tabs: HashSet<TabKey>,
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
            open: false,
            mounted: false,
            selecting: false,
            pane: None,
            touched_tabs: HashSet::new(),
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
        .when(|_, at| !at.text() && !at.within("preview"))]),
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
    Outcome::Ran
}

pub(crate) fn open(app: &mut App) {
    if app.browser.is_chooser_mode() {
        return;
    }
    app.basket.open = true;
    app.basket.mounted = true;
    if app.basket.selecting {
        app.basket.measure();
    }
}

fn close(app: &mut App) {
    app.basket.open = false;
    if app.basket.selecting {
        app.basket.stop_measurement();
    }
}

fn clear(app: &mut App) {
    if app.basket.selecting {
        selection::clear_fills(app);
    }
    app.basket.items.clear();
    app.basket.changed();
}

pub(crate) fn forget_locations(app: &mut App, moved: &[Location]) -> bool {
    let was_selecting = app.basket.selecting;
    if !app.basket.remove_moved(moved) {
        return false;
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

pub(crate) fn broadcast_forget_locations(moved: &[Location]) {
    if moved.is_empty() {
        return;
    }
    let moved: std::rc::Rc<[Location]> = moved.into();
    crate::shell::for_each_window(|later| {
        let moved = std::rc::Rc::clone(&moved);
        later.then(move |app, _| forget_locations(app, &moved));
    });
}

pub(crate) fn broadcast_forget_trash() {
    crate::shell::for_each_window(|later| {
        later.then(|app, _| {
            let trash: Vec<Location> = app
                .basket
                .items
                .iter()
                .filter(|item| crate::clipboard::paths::is_trash(&item.entry.location))
                .map(|item| item.entry.location.clone())
                .collect();
            forget_locations(app, &trash)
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

    fn extend(&mut self, entries: Vec<FileEntry>) {
        if self.add_entries(entries) {
            self.changed();
        }
    }

    fn add_entries(&mut self, entries: Vec<FileEntry>) -> bool {
        let mut known: HashSet<_> = self
            .items
            .iter()
            .map(|i| i.entry.location.clone())
            .collect();
        let existing_folders = self.folders();
        let before = self.items.len();
        self.items.extend(
            entries
                .into_iter()
                .filter(|entry| {
                    !has_ancestor(&entry.location, &existing_folders)
                        && known.insert(entry.location.clone())
                })
                .map(Item::from),
        );
        if self.items.len() == before {
            return false;
        }
        // A transfer must never move a folder and then try to move one of its children.
        let folders = self.folders();
        if !folders.is_empty() {
            self.items
                .retain(|item| !has_ancestor(&item.entry.location, &folders));
        }
        true
    }

    fn remove_moved(&mut self, moved: &[Location]) -> bool {
        if self.items.is_empty() {
            return false;
        }
        let before = self.items.len();
        let moved: HashSet<_> = moved.iter().cloned().collect();
        self.items.retain(|item| {
            !moved.contains(&item.entry.location) && !has_ancestor(&item.entry.location, &moved)
        });
        if self.items.len() == before {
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
            self.touched_tabs.clear();
        }
        // A quick Space selection should never start a recursive directory scan.
        if self.selecting && !self.open {
            self.stop_measurement();
        } else {
            self.measure();
        }
    }
}

fn has_ancestor(location: &Location, candidates: &HashSet<Location>) -> bool {
    !candidates.is_empty()
        && std::iter::successors(location.parent(), Location::parent)
            .any(|parent| candidates.contains(&parent))
}
