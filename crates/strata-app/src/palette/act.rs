// SPDX-License-Identifier: MIT

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use rune::Tx;
use strata_components::preview_drawer::PreviewTarget;
use strata_core::model::Location;
use strata_plugin_ir::{SearchResult, SearchTarget};

use crate::{App, filter, preview, shell};

pub(super) fn open(app: &mut App, id: &str, tx: &mut Tx) {
    if let Some(result) = app.palette.provider_found.get(id).cloned() {
        open_provider(app, &result, tx);
        return;
    }
    let Some(found) = app.palette.found.get(id).cloned() else {
        return;
    };
    if app.browser.is_chooser_mode() {
        chooser_result(app, &found, true, tx);
        return;
    }
    let location = found.location();
    shell::publish(app);
    if found.is_directory {
        preview::clear_search_target(app, tx);
        app.browser.navigate(location);
    } else {
        // Turn the drawer on before revealing so the revealed selection re-targets it.
        if shell::preferences(app).search_open_files_directly {
            app.browser.open_location(location.clone());
        } else {
            preview::show_search_file(app, location.clone(), found.name, tx);
        }
        reveal_location(app, location, tx);
    }
    shell::settle(app, tx);
}

pub(super) fn reveal(app: &mut App, id: &str, tx: &mut Tx) {
    if let Some(result) = app.palette.provider_found.get(id).cloned() {
        reveal_provider(app, &result, tx);
        return;
    }
    let Some(found) = app.palette.found.get(id).cloned() else {
        return;
    };
    if app.browser.is_chooser_mode() {
        chooser_result(app, &found, false, tx);
        return;
    }
    shell::publish(app);
    preview::clear_search_target(app, tx);
    reveal_location(app, found.location(), tx);
    shell::settle(app, tx);
}

fn result_name(result: &SearchResult) -> String {
    Path::new(&result.path)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| result.path.clone())
}

fn preview_target(target: SearchTarget) -> PreviewTarget {
    match target {
        SearchTarget::Page { page } => PreviewTarget::Page(page),
        SearchTarget::Line { line, column } => PreviewTarget::Line { line, column },
        SearchTarget::Time { time } => PreviewTarget::Time(Duration::from_secs_f64(time)),
    }
}

fn open_provider(app: &mut App, result: &SearchResult, tx: &mut Tx) {
    if app.browser.is_chooser_mode() {
        return;
    }
    let location = Location::local(PathBuf::from(&result.path));
    let target = result.target.map(preview_target);
    shell::publish(app);
    if result.is_directory {
        preview::clear_search_target(app, tx);
        app.browser.navigate(location);
    } else {
        let name = result_name(result);
        if shell::preferences(app).search_open_files_directly {
            if let Some(PreviewTarget::Time(at)) = target {
                crate::open_with::open_location_at(app, &location, Some(at));
            } else {
                app.browser.open_location(location.clone());
            }
        } else {
            preview::show_search_file_at(app, location.clone(), name, target, tx);
        }
        reveal_location(app, location, tx);
    }
    shell::settle(app, tx);
}

fn reveal_provider(app: &mut App, result: &SearchResult, tx: &mut Tx) {
    if app.browser.is_chooser_mode() {
        return;
    }
    shell::publish(app);
    preview::clear_search_target(app, tx);
    reveal_location(app, Location::local(PathBuf::from(&result.path)), tx);
    shell::settle(app, tx);
}

fn chooser_result(
    app: &mut App,
    found: &strata_fs::services::SearchItem,
    enter_folders: bool,
    tx: &mut Tx,
) {
    let entry = filter::entry_of(found);
    if !app.browser.allows_entry(&entry) {
        return;
    }
    let location = entry.location;
    shell::publish(app);
    preview::clear_search_target(app, tx);
    if enter_folders && found.is_directory {
        app.browser.navigate(location);
    } else {
        reveal_location(app, location, tx);
    }
    shell::settle(app, tx);
}

fn reveal_location(app: &mut App, location: Location, tx: &mut Tx) {
    let Some(folder) = location.parent() else {
        return;
    };
    if let Some(depth) = app.browser.open_depth(&folder) {
        filter::clear_for_reveal(app, depth, tx);
    }
    app.browser.reveal_locations(folder, vec![location]);
}

#[cfg(test)]
mod tests;
