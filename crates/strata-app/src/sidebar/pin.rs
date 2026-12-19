// SPDX-License-Identifier: MIT

use rune::Tx;
use strata_core::model::{FileEntry, Location};
use strata_desktop::keys::{Map, Modifiers, bindings::PIN};
use strata_desktop::settings::Preferences;
use strata_fs::adapters::bookmarks;

use super::{PinState, places::Environment};
use crate::{
    App, clipboard,
    commands::{Action, Call, Keys, On, Outcome, Stage},
    filter, menus, shell,
    slots::Later,
};

pub(crate) fn pin_alias<'a>(settings: &'a Preferences, location: &Location) -> Option<&'a str> {
    if settings.pin_aliases.is_empty() {
        return None;
    }
    let alias = settings
        .pin_aliases
        .get(&super::places::pin_uri(location)?)?;
    crate::device_labels::is_shown_label(alias).then_some(alias.as_str())
}

/// A bookmark may have been removed by another app while Strata was closed.
pub(super) fn forget_missing_aliases(app: &mut App) {
    let aliases = &shell::preferences(app).pin_aliases;
    if aliases.is_empty() {
        return;
    }
    let pinned: std::collections::HashSet<_> = app
        .sidebar
        .pins
        .iter()
        .filter_map(|(location, _)| super::places::pin_uri(location))
        .collect();
    // KDE Solid bookmarks only resolve to an MTP address while the phone is connected.
    let keep = |uri: &str| uri.starts_with("mtp:") || pinned.contains(uri);
    if aliases.keys().any(|uri| !keep(uri)) {
        shell::saved(app).change(|settings| settings.pin_aliases.retain(|uri, _| keep(uri)));
    }
}

pub(crate) fn set_pin_alias(app: &mut App, location: &Location, text: &str) {
    let Some(uri) = super::places::pin_uri(location) else {
        return;
    };
    // Another window may have unpinned the folder while the dialog was open.
    if !bookmarks::current().iter().any(|(pin, _)| pin == location) {
        return;
    }
    let alias = text.trim().to_owned();
    shell::saved(app).change(move |settings| {
        if alias.is_empty() {
            settings.pin_aliases.remove(&uri);
        } else {
            settings.pin_aliases.insert(uri, alias);
        }
    });
    super::relist_if_started(app);
}

pub(super) const ACTION: Action<App> = Action::new("pin", run).command(PIN).keys(&[
    Keys::at(Stage::DirectCommands, &[PIN.in_map(Map::Tenxer)])
        .when(|app, at| shell::preferences(app).tenxer_mode && !at.text() && at.in_view()),
    Keys::at(Stage::ItemNavigation, &[PIN.in_map(Map::Default)]).when(|app, at| {
        !shell::preferences(app).tenxer_mode
            && !at.text()
            && filter::targets::selected(app).is_none()
    }),
]);

fn allowed_where_focused(app: &App, call: &Call<'_>, tx: &Tx) -> bool {
    let Some(press) = call.press else {
        return true;
    };
    if press
        .modifiers()
        .intersects(Modifiers::CONTROL_MASK | Modifiers::ALT_MASK)
    {
        return true;
    }
    tx.focused() == shell::view_focus(app)
}

fn can_pin_location(app: &App, location: &Location) -> bool {
    !clipboard::paths::is_trash(location)
        && !location.is_recent_location()
        && app.sidebar.pin_state(location) == PinState::Available
}

fn pin_entry(app: &App, entry: &FileEntry) {
    if !entry.is_directory() || !can_pin_location(app, &entry.location) {
        return;
    }
    save_pin(
        app.sidebar.later.clone(),
        entry.location.clone(),
        entry.display_name.clone(),
    );
}

fn save_pin(later: Later<App>, location: Location, name: String) {
    let edit = move |contents: &[u8]| {
        if Environment::directories().is_standard(&location) {
            return None;
        }
        let mut places = bookmarks::parse_pinned_places(contents);
        if places.iter().any(|(pinned, _)| *pinned == location) {
            return None;
        }
        places.push((location.clone(), name.clone()));
        Some(bookmarks::serialize_pinned_places(&places).into_bytes())
    };
    super::update_bookmarks_or_report(later, edit);
}

fn run(app: &mut App, call: &Call<'_>, tx: &mut Tx) -> Outcome {
    if app.browser.is_chooser_mode() || !allowed_where_focused(app, call, tx) {
        return Outcome::Declined;
    }
    match &call.on {
        On::Row((depth, id)) => {
            if let Some((entry, _)) = menus::context_entries(app, *depth, *id) {
                pin_entry(app, &entry);
            }
            Outcome::Ran
        }
        On::Place(location) => {
            if can_pin_location(app, location) {
                save_pin(
                    app.sidebar.later.clone(),
                    location.clone(),
                    location.display_name(),
                );
            }
            Outcome::Ran
        }
        On::Focus => {
            let entry = if shell::preferences(app).tenxer_mode {
                crate::tenxer::focused_target(app)
            } else {
                app.browser.focused_entry()
            };
            let Some(entry) = entry else {
                return if call.press.is_some() {
                    Outcome::Ran
                } else {
                    Outcome::Declined
                };
            };
            pin_entry(app, &entry);
            Outcome::Ran
        }
        On::Column(_) => Outcome::Declined,
    }
}

#[cfg(test)]
mod tests;
