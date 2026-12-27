// SPDX-License-Identifier: MIT

//! Which view a window shows: the default, or each folder's own while those are remembered.

use rune::Tx;
use strata_core::model::Location;
use strata_desktop::settings::folder_view_policy::{self, ViewModeKept};

use super::{preferences, saved, settle, show_view, shown_view};
use crate::{App, folder_views};

#[cfg(test)]
mod tests;

/// What a tab last took its view from.
pub(super) struct Followed {
    location: Location,
    default: String,
}

/// The view every window shows; `None` while folders have their own.
pub(super) fn shared(app: &App) -> Option<String> {
    let saved = preferences(app);
    (!saved.remember_folder_view_modes).then(|| saved.browser_mode.clone())
}

/// Shows `mode` unless it is shown already. Says whether the view changed.
pub(crate) fn show(app: &mut App, mode: &str, tx: &mut Tx) -> bool {
    let shown = shown_view(app);
    if shown.is_some_and(|view| (view.shows)(mode)) || !app.window.here.parts.clone().show(mode) {
        return false;
    }
    if let Some(leaving) = shown {
        (leaving.end_gestures)(app);
    }
    crate::rename::cancel(app, tx);
    show_view(app, mode, tx)
}

/// Saves the view chosen for the folder shown: its own, or the default.
pub(crate) fn keep(app: &mut App, mode: &'static str, tx: &mut Tx) {
    let location = app.browser.active_location();
    match folder_view_policy::keep_view_mode(preferences(app), location.as_ref(), mode) {
        ViewModeKept::Default => {
            saved(app).change(|settings| settings.browser_mode = mode.to_owned());
        }
        ViewModeKept::Folder(key, own) => {
            folder_views::change(
                app,
                |views| views.update(&key, |view| view.view_mode = own),
                tx,
            );
        }
        ViewModeKept::Shown => {}
    }
}

/// Shows a newly opened folder in its own view, and a changed default where the old one was
/// shown. Stepping through columns never leaves Columns.
pub(super) fn follow(app: &mut App, tx: &mut Tx) -> bool {
    if !preferences(app).remember_folder_view_modes {
        app.window.here.followed_view = None;
        return false;
    }
    let Some(location) = app.browser.active_location() else {
        return false;
    };
    let default = &preferences(app).browser_mode;
    let last = app.window.here.followed_view.as_ref();
    let stayed = last.filter(|last| last.location == location);
    if stayed.is_some_and(|last| last.default == *default) {
        return false;
    }
    let shows = |mode: &str| shown_view(app).is_some_and(|view| (view.shows)(mode));
    let keeps = match stayed {
        Some(last) => !shows(&last.default),
        None => shows("columns") && app.browser.location_at(1).is_some(),
    };
    let mode = folder_view_policy::view_mode_for(preferences(app), &location, |key| {
        folder_views::views(app).view(key).view_mode
    })
    .to_owned();
    let default = default.clone();
    app.window.here.followed_view = Some(Followed { location, default });
    !keeps && show(app, &mode, tx)
}

/// The folder shown takes its view anew: the saved views changed under it.
pub(crate) fn follow_again(app: &mut App) {
    app.window.here.followed_view = None;
}

pub(crate) fn set_remember(app: &mut App, enabled: bool, tx: &mut Tx) {
    saved(app).change(|settings| settings.remember_folder_view_modes = enabled);
    apply(app, tx);
}

pub(crate) fn set_default(app: &mut App, mode: &'static str, tx: &mut Tx) {
    saved(app).change(|settings| settings.browser_mode = mode.to_owned());
    apply(app, tx);
}

fn apply(app: &mut App, tx: &mut Tx) {
    let saved = preferences(app);
    if saved.remember_folder_view_modes {
        let default = saved.browser_mode.clone();
        folder_views::change(app, |views| views.prune_default_view_mode(&default), tx);
    }
    super::preferences::sync_view_and_grouping(app, tx);
    settle(app, tx);
}
