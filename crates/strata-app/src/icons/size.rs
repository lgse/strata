// SPDX-License-Identifier: MIT

use rune::Tx;
use strata_components::icons_grid::{IconsGrid, SizeCommand, SizeRequest};
use strata_core::model::Location;
use strata_desktop::settings::{
    DEFAULT_ICONS_THUMBNAIL_SIZE, Preferences,
    folder_view_policy::{self as policy, IconsSizeKept},
};

use super::view;
use crate::{
    App,
    appearance::thumbnail_size::{self, Source, points, saved},
    folder_views, shell,
};

fn active_grid(app: &App) -> IconsGrid<App> {
    if app.filter.pane.shows() {
        view::results()
    } else {
        view::grid()
    }
}

/// C3 works the step out and lays the grid out again; [`resized`] keeps the size.
pub(crate) fn apply(app: &mut App, command: SizeCommand, tx: &mut Tx) {
    active_grid(app).apply_size(app, command, tx);
}

pub(super) fn resized(app: &mut App, request: SizeRequest, tx: &mut Tx) {
    let shown = shown_folder(app).cloned();
    let size = match request {
        SizeRequest::Step { to, .. } => {
            keep(app, shown.as_ref(), saved(to), tx);
            to
        }
        SizeRequest::Reset => reset_to(app, shown.as_ref(), tx),
    };
    sync_resolved(app, shown);
    app.icons.size = size;
    thumbnail_size::notify(app, saved(size), tx);
}

/// The folder the Icons view shows.
pub(crate) fn shown_location(app: &App) -> Option<&Location> {
    shown_folder(app)
}

/// The shown size, for the Appearance popover's slider.
pub(crate) fn shown(app: &App) -> i32 {
    saved(app.icons.size)
}

pub(crate) fn set(app: &mut App, size: i32, tx: &mut Tx) {
    let shown = shown_folder(app).cloned();
    keep(app, shown.as_ref(), size, tx);
    let next = points(size);
    let changed = app.icons.size != next;
    sync_resolved(app, shown);
    app.icons.size = next;
    if changed {
        active_grid(app).size_changed(app, tx);
    }
}

fn keep(app: &mut App, location: Option<&Location>, size: i32, tx: &mut Tx) {
    match policy::keep_icons_size(shell::preferences(app), location, size) {
        IconsSizeKept::Default(size) => {
            shell::saved(app).change(|settings| settings.icons_thumbnail_size = size);
        }
        IconsSizeKept::Folder(key, size) => folder_views::change(
            app,
            |views| views.update(&key, |view| view.icons_size = size),
            tx,
        ),
        IconsSizeKept::Shown => {}
    }
}

fn reset_to(app: &mut App, location: Option<&Location>, tx: &mut Tx) -> f32 {
    let settings = shell::preferences(app);
    let remembered = location.and_then(|location| policy::remembered_key(settings, location));
    if let Some(key) = remembered {
        folder_views::change(
            app,
            |views| views.update(&key, |view| view.icons_size = None),
            tx,
        );
        return folder_size(app, location);
    }
    if settings.remember_folder_views {
        return points(settings.icons_thumbnail_size);
    }
    let size = DEFAULT_ICONS_THUMBNAIL_SIZE;
    keep(app, location, size, tx);
    points(size)
}

pub(super) fn source(settings: &Preferences, revision: u64) -> Source<f32> {
    Source {
        revision,
        remember: settings.remember_folder_views,
        default: points(settings.icons_thumbnail_size),
    }
}

fn sync_resolved(app: &mut App, shown: Option<Location>) {
    let source = source(shell::preferences(app), folder_views::revision(app));
    let size = folder_size(app, shown.as_ref());
    app.icons.resolved.record(shown, source, size);
}

pub(super) fn follow_folder(app: &mut App) -> bool {
    let source = source(shell::preferences(app), folder_views::revision(app));
    let shown = shown_folder(app);
    if app.icons.resolved.is_current(shown, source) {
        return false;
    }
    let shown = shown.cloned();
    let size = folder_size(app, shown.as_ref());
    app.icons.resolved.record(shown, source, size)
        && std::mem::replace(&mut app.icons.size, size) != size
}

fn shown_folder(app: &App) -> Option<&Location> {
    app.icons
        .single
        .pane
        .listing()
        .map(|listing| listing.location())
}

fn folder_size(app: &App, location: Option<&Location>) -> f32 {
    let views = folder_views::views(app);
    let size = policy::icons_size_for(shell::preferences(app), location, |key| {
        views.view(key).icons_size
    });
    points(size)
}

#[cfg(test)]
mod tests;
