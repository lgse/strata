// SPDX-License-Identifier: MIT

//! The List view's icon and thumbnail size: a folder's own, else the default.

use rune::Tx;
use strata_components::{icons_grid::SizeCommand, list_table::ROW_GAP_Y};
use strata_core::model::Location;
use strata_desktop::settings::{
    Preferences,
    folder_view_policy::{self as policy, ListSizeKept},
};
use strata_kit::{
    look::Look,
    slots::{
        collection::{row_icon_points, zoomed_row_height},
        list,
    },
};

use super::VIEW;
use crate::{
    App,
    appearance::thumbnail_size::{self, Resolved, Source, points, saved},
    folder_views, shell,
};

/// The size without a chosen one, in points at the default text size.
pub(crate) const BASE_ICON: f32 = 18.0;

/// The size shown and what it was resolved from. `None` follows the text size.
pub(super) struct Size {
    pub(super) chosen: Option<f32>,
    resolved: Resolved<Option<f32>>,
}

impl Size {
    pub(super) fn new(settings: &Preferences) -> Self {
        let source = source(settings, 0);
        Self {
            chosen: source.default,
            resolved: Resolved::new(source),
        }
    }
}

fn source(settings: &Preferences, revision: u64) -> Source<Option<f32>> {
    Source {
        revision,
        remember: settings.remember_folder_views,
        default: settings.list_thumbnail_size.map(points),
    }
}

/// GTK's 1.384615 rem list file icon, [`BASE_ICON`] at 13 point text, or the `chosen` size. Both
/// grow with the text.
pub(super) fn icon_points(look: &Look, chosen: Option<f32>) -> f32 {
    row_icon_points(look, list::row_height(look), list::icon_size(look), chosen)
}

/// A row's height without its gaps.
pub(super) fn row_height(look: &Look, chosen: Option<f32>) -> f32 {
    zoomed_row_height(look, list::row_height(look), chosen)
}

/// A filter result's height with its gaps; `paths` are shown under the names.
pub(super) fn result_height(look: &Look, chosen: Option<f32>, paths: bool) -> f32 {
    let base = match paths {
        true => (look.row.list + look.kit.ty.small.line_height + 2.0).round(),
        false => look.row.list,
    };
    let gaps = 2.0 * ROW_GAP_Y;
    zoomed_row_height(look, base - gaps, chosen) + gaps
}

/// The folder the List view shows.
pub(crate) fn shown_location(app: &App) -> Option<&Location> {
    app.list
        .single
        .pane
        .listing()
        .map(|listing| listing.location())
}

/// The size the slider and the notice say, in points at the default text size.
pub(crate) fn shown(app: &App) -> i32 {
    saved(app.list.size.chosen.unwrap_or(BASE_ICON))
}

/// The size chosen for the folder shown, its own or the default. `None` follows the text size.
pub(crate) fn chosen(app: &App) -> Option<i32> {
    app.list.size.chosen.map(saved)
}

pub(crate) fn apply(app: &mut App, command: SizeCommand, tx: &mut Tx) {
    match command {
        SizeCommand::Step(steps) => {
            let chosen = app.list.size.chosen;
            let from = chosen.unwrap_or(BASE_ICON);
            let size = app.look.row_icons.step(from, steps);
            if chosen != Some(size) {
                set(app, Some(saved(size)), tx);
            }
        }
        SizeCommand::Reset => set(app, None, tx),
    }
    thumbnail_size::notify(app, shown(app), tx);
}

/// Shows the size without a chosen one. A folder that would follow a chosen default instead keeps
/// [`BASE_ICON`] as its own.
pub(crate) fn reset(app: &mut App, tx: &mut Tx) {
    let settings = shell::preferences(app);
    let has_default = settings.remember_folder_views && settings.list_thumbnail_size.is_some();
    set(app, has_default.then_some(saved(BASE_ICON)), tx);
}

/// Keeps and shows `size`; `None` drops the kept one, and the size it resolves to then shows.
pub(crate) fn set(app: &mut App, size: Option<i32>, tx: &mut Tx) {
    let folder = shown_location(app).cloned();
    match policy::keep_list_size(shell::preferences(app), folder.as_ref(), size) {
        ListSizeKept::Default(size) => {
            shell::saved(app).change(|settings| settings.list_thumbnail_size = size);
        }
        ListSizeKept::Folder(key, size) => folder_views::change(
            app,
            |views| views.update(&key, |view| view.list_size = size),
            tx,
        ),
        ListSizeKept::Shown => {}
    }
    let resolved = folder_size(app, folder.as_ref());
    let source = source(shell::preferences(app), folder_views::revision(app));
    app.list.size.resolved.record(folder, source, resolved);
    show(app, size.map(points).or(resolved), tx);
}

/// Follows the folder shown, its saved size and the default, wherever they changed.
pub(super) fn follow_folder(app: &mut App, tx: &mut Tx) -> bool {
    let source = source(shell::preferences(app), folder_views::revision(app));
    let folder = shown_location(app);
    if app.list.size.resolved.is_current(folder, source) {
        return false;
    }
    let folder = folder.cloned();
    let size = folder_size(app, folder.as_ref());
    app.list.size.resolved.record(folder, source, size) && show(app, size, tx)
}

fn folder_size(app: &App, location: Option<&Location>) -> Option<f32> {
    let views = folder_views::views(app);
    policy::list_size_for(shell::preferences(app), location, |key| {
        views.view(key).list_size
    })
    .map(points)
}

fn show(app: &mut App, size: Option<f32>, tx: &mut Tx) -> bool {
    if app.list.size.chosen == size {
        return false;
    }
    app.list.size.chosen = size;
    let (filter, pane) = (&app.filter.pane, &app.list.single.pane);
    let (source, collection) = match filter.shows() {
        true => (filter.source(), filter.collection()),
        false => (pane.source(), pane.collection()),
    };
    thumbnail_size::keep_cursor_shown(VIEW, source, collection, tx);
    true
}

#[cfg(test)]
mod tests;
