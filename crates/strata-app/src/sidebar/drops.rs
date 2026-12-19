// SPDX-License-Identifier: MIT

use std::{collections::HashSet, time::Duration};

use rune::{Mods, Tx};
use strata_components::{
    contract::dnd::{DropAction, DropOffer, Dropped},
    sidebar::{Gap, ItemId, PinVerdict, Section, SidebarIntent},
};
use strata_core::model::Location;
use strata_fs::adapters::{bookmarks, directory_validation::folder_names};

use super::{KEY, places::Environment, reorder, sections};
use crate::{App, dnd, shell};

const VALIDATION_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) enum ForeignPinCache {
    #[default]
    Idle,
    Probing(u64),
    Ready(u64, Option<Vec<(Location, String)>>),
}

impl ForeignPinCache {
    fn started_for(&self, serial: u64) -> bool {
        matches!(self, Self::Probing(s) | Self::Ready(s, _) if *s == serial)
    }

    fn ready_for(&self, serial: u64) -> Option<Option<Vec<(Location, String)>>> {
        match self {
            Self::Ready(s, cached) if *s == serial => Some(cached.clone()),
            _ => None,
        }
    }
}

pub(super) fn drop_action(
    app: &App,
    item: &ItemId,
    offer: &DropOffer,
    mods: Mods,
) -> Option<DropAction> {
    match item {
        ItemId::Place(id) if id == "trash" => dnd::trash_action(app, offer),
        _ => {
            let row = app.sidebar.location_of(item)?;
            row.location.native_path()?;
            dnd::drop_action(app, &row.location, offer, mods)
        }
    }
}

pub(super) fn drop_into(app: &mut App, item: &ItemId, dropped: Dropped, tx: &mut Tx) {
    if matches!(item, ItemId::Place(id) if id == "trash") {
        dnd::commit_trash_drop(app, &dropped, tx);
        return;
    }
    let Some(destination) = app
        .sidebar
        .location_of(item)
        .map(|row| row.location.clone())
        .filter(|loc| loc.native_path().is_some())
    else {
        return;
    };
    dnd::commit_file_drop(app, destination, &dropped, tx);
}

pub(super) fn pin_verdict(app: &App, offer: &DropOffer) -> Option<PinVerdict> {
    let local_only = app.browser.is_chooser_mode();
    dnd::shelf_folder_offer(offer, |loc| dnd::can_pin_location(loc, local_only)).map(|folders| {
        if folders {
            PinVerdict::Folders
        } else {
            PinVerdict::Refused
        }
    })
}

pub(super) struct PinHover {
    pub(super) serial: u64,
    pub(super) uris: Option<Vec<String>>,
    pub(super) local: bool,
}

pub(super) fn pin_hover(app: &mut App, hover: PinHover, tx: &mut Tx) {
    let PinHover {
        serial,
        uris,
        local,
    } = hover;
    if local || app.sidebar.foreign_pins.started_for(serial) {
        return;
    }
    let Some(uris) = uris else {
        app.sidebar.foreign_pins = ForeignPinCache::Idle;
        app.sidebar.state.pin_check.foreign = Some((serial, PinVerdict::Checking));
        return;
    };
    let local_only = app.browser.is_chooser_mode();
    let Some(locations) = valid_pin_locations(&uris, local_only) else {
        app.sidebar.foreign_pins = ForeignPinCache::Ready(serial, None);
        app.sidebar.state.pin_check.foreign = Some((serial, PinVerdict::Refused));
        dnd::repick(app, tx);
        return;
    };
    app.sidebar.foreign_pins = ForeignPinCache::Probing(serial);
    app.sidebar.state.pin_check.foreign = Some((serial, PinVerdict::Checking));
    let later = app.sidebar.later.clone();
    glib::MainContext::default().spawn_local(async move {
        let checked = glib::future_with_timeout(VALIDATION_TIMEOUT, folder_names(locations))
            .await
            .ok()
            .flatten();
        later.then(move |app, tx| {
            if app.sidebar.foreign_pins != ForeignPinCache::Probing(serial) {
                return false;
            }
            let verdict = if checked.is_some() {
                PinVerdict::Folders
            } else {
                PinVerdict::Refused
            };
            app.sidebar.foreign_pins = ForeignPinCache::Ready(serial, checked);
            app.sidebar.state.pin_check.foreign = Some((serial, verdict));
            dnd::repick(app, tx);
            true
        });
    });
}

/// Where dropped folders are pinned: a section, and the pins on either side there.
struct PinSpot {
    section: Section,
    around: (Option<Location>, Option<Location>),
}

pub(super) fn pin_drop(app: &mut App, gap: Gap, dropped: Dropped, _tx: &mut Tx) {
    if shell::modal_open(app) || dnd::is_sidebar_drag(app) {
        return;
    }
    let shown = app.sidebar.listed.locations_in(gap.section);
    let after = gap.index.checked_sub(1).and_then(|i| shown.get(i)).cloned();
    let before = shown.get(gap.index).cloned();
    let spot = PinSpot {
        section: gap.section,
        around: (after, before),
    };
    if let Some(expected) = dnd::shelf_sources(&dropped.data) {
        let local_only = app.browser.is_chooser_mode();
        if !expected
            .keys()
            .all(|loc| dnd::can_pin_location(loc, local_only))
        {
            return;
        }
        dnd::validate_shelf_folders(app, &dropped.data, move |app, locations, _| {
            if let Section::Custom(id) = spot.section
                && !shell::preferences(app)
                    .sidebar_sections
                    .iter()
                    .any(|s| s.id == id)
            {
                return false;
            }
            let folders = locations
                .into_iter()
                .map(|loc| {
                    let name = loc.display_name();
                    (loc, name)
                })
                .collect();
            save_pinned_folders(app, folders, spot)
        });
        return;
    }
    match known_pin_folders(app, &dropped) {
        Some(Some(folders)) => {
            save_pinned_folders(app, folders, spot);
        }
        Some(None) => {}
        None => validate_and_pin(app, &dropped, spot),
    }
}

fn known_pin_folders(app: &App, dropped: &Dropped) -> Option<Option<Vec<(Location, String)>>> {
    let local_only = app.browser.is_chooser_mode();
    if dropped.offer.local {
        let folders = dnd::local_pin_folders(app)
            .filter(|folders| pinnable_folders(folders, local_only))
            .map(<[(Location, String)]>::to_vec);
        return Some(folders);
    }
    let cached = app.sidebar.foreign_pins.ready_for(dropped.offer.serial)?;
    let cached = cached.filter(|folders| pinnable_folders(folders, local_only));
    Some(cached)
}

/// Checks a foreign drop's folders, then pins them at `spot`.
fn validate_and_pin(app: &App, dropped: &Dropped, spot: PinSpot) {
    let uris = dropped.data.uris();
    let Some(locations) = valid_pin_locations(&uris, app.browser.is_chooser_mode()) else {
        return;
    };
    let later = app.sidebar.later.clone();
    glib::MainContext::default().spawn_local(async move {
        let checked = glib::future_with_timeout(VALIDATION_TIMEOUT, folder_names(locations))
            .await
            .ok()
            .flatten();
        if let Some(folders) = checked {
            later.then(move |app, _| save_pinned_folders(app, folders, spot));
        }
    });
}

fn pinnable_folders(folders: &[(Location, String)], local_only: bool) -> bool {
    !folders.is_empty()
        && folders
            .iter()
            .all(|(location, _)| dnd::can_pin_location(location, local_only))
}

fn valid_pin_locations(uris: &[String], local_only: bool) -> Option<Vec<Location>> {
    let locations = dnd::locations_from_uris(uris)?;
    (locations.len() == uris.len()
        && locations
            .iter()
            .all(|location| dnd::can_pin_location(location, local_only)))
    .then_some(locations)
}

pub(super) fn pin_locations_at(
    places: &mut Vec<(Location, String)>,
    sources: &[(Location, String)],
    target_index: usize,
    env: &Environment,
) -> bool {
    let mut seen: HashSet<Location> = places.iter().map(|(loc, _)| loc.clone()).collect();
    let additions: Vec<(Location, String)> = sources
        .iter()
        .filter(|(loc, _)| !env.is_standard(loc) && seen.insert(loc.clone()))
        .cloned()
        .collect();
    if additions.is_empty() {
        return false;
    }
    let index = target_index.min(places.len());
    places.splice(index..index, additions);
    true
}

/// Pins `folders` at `spot`, and lists them under its section: one pinned already moves there
/// and keeps its place among the bookmarks. Whether the sidebar changed before the bookmarks did.
fn save_pinned_folders(app: &mut App, folders: Vec<(Location, String)>, spot: PinSpot) -> bool {
    let PinSpot {
        section,
        around: (after, before),
    } = spot;
    let env = Environment::directories();
    let listed: Vec<Location> = folders
        .iter()
        .map(|(location, _)| location.clone())
        .filter(|location| !env.is_standard(location))
        .collect();
    let relisted = sections::list_under(app, &listed, section);
    let edit = move |contents: &[u8]| {
        let env = Environment::directories();
        let mut places = bookmarks::parse_pinned_places(contents);
        let at = reorder::pin_gap_index(&places, (after.as_ref(), before.as_ref()))?;
        pin_locations_at(&mut places, &folders, at, &env)
            .then(|| bookmarks::serialize_pinned_places(&places).into_bytes())
    };
    super::update_bookmarks_or_report(app.sidebar.later.clone(), edit);
    relisted
}

/// A place or pin row is dragged. Among its own block's rows or another section's pins it lands
/// in the sidebar itself, and anywhere else as a drag of its folder.
pub(super) fn row_drag(app: &mut App, intent: SidebarIntent, tx: &mut Tx) {
    match intent {
        SidebarIntent::RowDragStart { item } => {
            if let Some(row) = app.sidebar.location_of(&item) {
                let location = row.location.clone();
                dnd::sidebar_drag_start(app, location);
            }
        }
        SidebarIntent::RowDragMove {
            landing,
            across,
            at,
            ..
        } => {
            let inside_sidebar = landing.is_some() || across.is_some();
            dnd::sidebar_drag_move(app, inside_sidebar, at, tx);
        }
        SidebarIntent::RowDragEnd {
            dropped_outside, ..
        } => dnd::sidebar_drag_end(app, dropped_outside, tx),
        _ => {}
    }
}

pub(crate) fn spring_open(app: &mut App, item: &ItemId, tx: &mut Tx) {
    let Some(row) = app.sidebar.location_of(item).cloned() else {
        return;
    };
    if row.location.native_path().is_none() {
        return;
    }
    app.sidebar.current = Some(row.item.clone());
    shell::publish(app);
    app.browser.navigate_location(row.location, false);
    shell::settle(app, tx);
    tx.focus(row.item.key(KEY), false);
}

#[cfg(test)]
mod tests;
