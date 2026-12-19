// SPDX-License-Identifier: MIT

use rune::{Mods, Tx};
use strata_components::{
    contract::dnd::{Dnd, DropAction, DropOffer, Dropped},
    tabs::{Accepts, TabId, TabOpen},
};
use strata_core::model::Location;

use crate::{
    App, clipboard,
    dnd::{self, FileDrop},
    shell::{self, tabs as tabs_of},
    slots::{Setup, TabKey},
};

pub(super) struct Drops {
    pub(super) dnd: Option<Dnd<App>>,
    pub(super) open_drag: Option<TabOpen>,
}

impl Drops {
    pub(super) fn new(_: &Setup<'_>) -> Self {
        Self {
            dnd: None,
            open_drag: None,
        }
    }
}

/// Whether a modal layer is open in the window (`TabWindow::blocked`).
pub(super) fn blocked(app: &App) -> bool {
    shell::modal_open(app)
}

fn destination(app: &App, key: TabKey) -> Option<Location> {
    tabs_of::tab_browser(app, key)?
        .active_location()
        .filter(|loc| !clipboard::paths::is_trash(loc) && !loc.is_recent_location())
}

pub(super) fn accepts(app: &App, key: TabKey) -> Accepts {
    let Some(loc) = destination(app, key) else {
        return Accepts::NONE;
    };
    if loc.native_path().is_some() {
        Accepts::ALL
    } else {
        Accepts::FILES
    }
}

pub(super) fn tab_open(app: &App, offer: &DropOffer) -> Option<TabOpen> {
    if blocked(app) || !offer.local {
        return None;
    }
    match dnd::shelf_folder_offer(offer, |_| true) {
        Some(folders) => folders.then_some(TabOpen::AtEnd),
        None => app.tab_strip.drops.open_drag,
    }
}

pub(super) fn drop_action(
    app: &App,
    id: TabId,
    offer: &DropOffer,
    mods: Mods,
) -> Option<DropAction> {
    let dest = destination(app, super::key(id))?;
    dnd::tab_drop_action(app, &dest, offer, mods)
}

pub(super) fn drop_into(app: &mut App, id: TabId, dropped: Dropped, tx: &mut Tx) -> bool {
    let Some(dest) = destination(app, super::key(id)) else {
        return false;
    };
    let drop = FileDrop::to(dest)
        .allow_modal_image()
        .before(move |app: &mut App, tx: &mut Tx| {
            super::select(app, super::key(id), tx);
        });
    dnd::commit(app, drop, &dropped, tx)
}

pub(super) fn open_tabs(app: &mut App, at: usize, dropped: Dropped, tx: &mut Tx) -> bool {
    if blocked(app) {
        return false;
    }
    if dnd::shelf_sources(&dropped.data).is_some() {
        // Shelf folders always target the end of the strip, even if other tabs changed.
        return dnd::validate_shelf_folders(app, &dropped.data, |app, locations, tx| {
            open_folders(app, tabs_of::tabs(app).len(), locations, tx)
        });
    }
    let Some(locations) = dnd::dropped_locations(&dropped.data) else {
        return false;
    };
    open_folders(app, at, locations, tx)
}

fn open_folders(app: &mut App, at: usize, locations: Vec<Location>, tx: &mut Tx) -> bool {
    let last = locations.len().saturating_sub(1);
    for (offset, location) in locations.into_iter().enumerate() {
        if offset == last {
            super::open_at(app, Some(location), at + offset, tx);
        } else {
            super::open_in_background_tab(app, location, at + offset, tx);
        }
    }
    shell::settle(app, tx);
    true
}
