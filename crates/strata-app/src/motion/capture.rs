// SPDX-License-Identifier: MIT

use std::collections::HashSet;

use rune::Icon;
use strata_components::collection::element::{
    ICON, entry_path, part_path, row_path, viewport_path,
};
use strata_components::contract::{EntryId, EntrySource};
use strata_components::list_table::cell_key;
use strata_core::model::{FileEntry, Location};
use strata_kit::icons::IconName;
use strata_kit::look::Look;

use crate::{App, entry_icon, icons, list, listing::Column, shell};

/// One captured row or tile to measure via `Tx::read_layout` before it leaves the listing.
#[derive(Clone, Debug)]
pub(super) struct CapturedRow {
    pub(super) id: EntryId,
    pub(super) key: String,
    pub(super) rect: Option<[f32; 4]>,
    pub(super) name: String,
    pub(super) icon: &'static str,
    pub(super) tile: bool,
    pub(super) cells: Vec<CapturedCell>,
}

/// A List-view cell beside the name: measured for its place, drawn by the ghost.
#[derive(Clone, Debug)]
pub(super) struct CapturedCell {
    pub(super) key: String,
    pub(super) rect: Option<[f32; 4]>,
    pub(super) text: String,
}

/// Measured source metadata for a pending delete dissolve or inbound/release Trash flight.
#[derive(Clone, Debug)]
pub(super) struct CapturedSource {
    pub(super) depth: Option<usize>,
    pub(super) viewport_key: String,
    pub(super) viewport_rect: Option<[f32; 4]>,
    pub(super) rows: Vec<CapturedRow>,
}

/// Active view description used to build element key paths.
struct ViewListing<'a> {
    depth: Option<usize>,
    scope: String,
    listing: &'a Column,
    per_line: usize,
    list_table: bool,
    tile: bool,
}

impl ViewListing<'_> {
    fn key_for(&self, id: EntryId, index: usize, icons_only: bool) -> String {
        if !icons_only {
            return entry_path(&self.scope, self.listing, index, self.per_line);
        }
        if self.list_table {
            return format!("{}/cell-name/{ICON}", row_path(&self.scope, id));
        }
        if self.per_line > 1 {
            return format!(
                "{}/{ICON}",
                entry_path(&self.scope, self.listing, index, self.per_line)
            );
        }
        part_path(&self.scope, id, ICON)
    }
}

fn is_trash_location(location: &Location) -> bool {
    location
        .uri_value()
        .is_some_and(|uri| uri.starts_with("trash:"))
}

fn active_view_mode(app: &App) -> Option<&'static str> {
    let view = shell::shown_view(app)?;
    if (view.shows)("columns") {
        Some("columns")
    } else if (view.shows)("list") {
        Some("list")
    } else if (view.shows)("icons") {
        Some("icons")
    } else {
        None
    }
}

fn columns_listing_for<'a>(app: &'a App, ids: &[EntryId]) -> Option<ViewListing<'a>> {
    let preferred = app.browser.active_depth();
    let matches_any = |depth: usize| {
        app.columns
            .shown(depth)
            .is_some_and(|column| ids.iter().any(|&id| column.index_of(id).is_some()))
    };
    let depth = preferred
        .filter(|&d| matches_any(d))
        .or_else(|| (0..app.columns.column_count()).find(|&d| matches_any(d)))?;
    let scope = app.columns.scope(depth)?;
    let listing = app.columns.shown(depth)?;
    Some(ViewListing {
        depth: Some(depth),
        scope,
        listing,
        per_line: 1,
        list_table: false,
        tile: false,
    })
}

fn list_listing<'a>(app: &'a App) -> Option<ViewListing<'a>> {
    if app.filter.pane.shows() {
        let listing = app.filter.pane.hits()?;
        return Some(ViewListing {
            depth: app.list.single.pane.depth(),
            scope: list::VIEW.to_owned(),
            listing,
            per_line: 1,
            list_table: false,
            tile: false,
        });
    }
    let listing = app.list.single.pane.listing()?;
    Some(ViewListing {
        depth: app.list.single.pane.depth(),
        scope: list::VIEW.to_owned(),
        listing,
        per_line: 1,
        list_table: true,
        tile: false,
    })
}

fn icons_listing<'a>(app: &'a App) -> Option<ViewListing<'a>> {
    if app.filter.pane.shows() {
        let listing = app.filter.pane.hits()?;
        let per_line = app.filter.pane.collection().per_line().max(1);
        return Some(ViewListing {
            depth: app.icons.single.pane.depth(),
            scope: icons::VIEW.to_owned(),
            listing,
            per_line,
            list_table: false,
            tile: true,
        });
    }
    let listing = app.icons.single.pane.listing()?;
    let per_line = app.icons.single.pane.collection().per_line().max(1);
    Some(ViewListing {
        depth: app.icons.single.pane.depth(),
        scope: icons::VIEW.to_owned(),
        listing,
        per_line,
        list_table: false,
        tile: true,
    })
}

fn active_listing_for<'a>(app: &'a App, ids: &[EntryId]) -> Option<ViewListing<'a>> {
    match active_view_mode(app)? {
        "columns" => columns_listing_for(app, ids),
        "list" => list_listing(app),
        "icons" => icons_listing(app),
        _ => None,
    }
}

/// Captures element keys and display metadata for `entries` in the currently shown view.
pub(super) fn capture_source(
    app: &App,
    entries: &[FileEntry],
    icons_only: bool,
) -> Option<CapturedSource> {
    if entries.is_empty() {
        return None;
    }
    let ids: Vec<EntryId> = entries
        .iter()
        .map(|entry| shell::id_of(app, &entry.location))
        .collect();
    let view = active_listing_for(app, &ids)?;
    let rows: Vec<CapturedRow> = entries
        .iter()
        .zip(ids)
        .filter_map(|(entry, id)| {
            let index = view.listing.index_of(id)?;
            let key = view.key_for(id, index, icons_only);
            let cells = if view.list_table && !icons_only {
                list::cell_texts(app, view.listing, index, &entry.display_name)
                    .into_iter()
                    .map(|(column, text)| CapturedCell {
                        key: format!("{key}/{}", cell_key(&column)),
                        rect: None,
                        text,
                    })
                    .collect()
            } else {
                Vec::new()
            };
            Some(CapturedRow {
                id,
                key,
                rect: None,
                name: entry.display_name.clone(),
                icon: entry_icon::entry_icon(entry),
                tile: view.tile,
                cells,
            })
        })
        .collect();
    if rows.is_empty() {
        return None;
    }
    Some(CapturedSource {
        depth: view.depth,
        viewport_key: viewport_path(&view.scope),
        viewport_rect: None,
        rows,
    })
}

/// One mounted destination row for an outbound Trash restore flight.
pub(super) struct OutboundLeg {
    pub(super) key: String,
    pub(super) id: EntryId,
    pub(super) icon: &'static Icon,
}

/// Viewport and mounted destination rows for an outbound Trash restore flight.
pub(super) struct OutboundTargets {
    pub(super) viewport: String,
    pub(super) legs: Vec<OutboundLeg>,
}

/// Resolves mounted destination rows in the shown view for an outbound Trash restore flight.
pub(super) fn resolve_outbound(
    app: &App,
    locations: &[Location],
    look: &Look,
) -> Option<OutboundTargets> {
    if locations.is_empty() {
        return None;
    }
    let ids: Vec<EntryId> = locations.iter().map(|loc| shell::id_of(app, loc)).collect();
    let view = active_listing_for(app, &ids)?;
    let legs: Vec<OutboundLeg> = ids
        .into_iter()
        .filter_map(|id| {
            let index = view.listing.index_of(id)?;
            let entry = view.listing.entry(index);
            Some(OutboundLeg {
                key: view.key_for(id, index, false),
                id,
                icon: resolve_icon(look, entry.icon),
            })
        })
        .collect();
    if legs.is_empty() {
        return None;
    }
    Some(OutboundTargets {
        viewport: viewport_path(&view.scope),
        legs,
    })
}

/// When Trash is open, resolves the currently listed Trash entries that a Trash undo will release.
pub(super) fn trash_entries_for_undo(app: &App, locations: &[Location]) -> Option<Vec<FileEntry>> {
    let in_trash = app
        .browser
        .active_location()
        .as_ref()
        .is_some_and(is_trash_location);
    if !in_trash {
        return None;
    }
    let names: HashSet<String> = locations
        .iter()
        .filter_map(|loc| loc.file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .collect();
    let entries = app.browser.entries_named(&names);
    (!entries.is_empty()).then_some(entries)
}

/// Whether every entry lives inside `trash:///` (triggers a release burst instead of outbound).
pub(super) fn all_in_trash(entries: &[FileEntry]) -> bool {
    !entries.is_empty()
        && entries
            .iter()
            .all(|entry| is_trash_location(&entry.location))
}

pub(super) fn resolve_icon(look: &Look, name: &str) -> &'static Icon {
    look.icon_named(name)
        .unwrap_or_else(|| look.icon(IconName::File))
}
