// SPDX-License-Identifier: MIT

use rune::Tx;
use strata_core::{
    i18n::tr,
    model::{FileEntry, Location},
};
use strata_desktop::keys::{Map, Modifiers, bindings::PIN};
use strata_fs::{adapters::bookmarks, services::io_error_message};

use super::{PinState, places::Environment};
use crate::{
    App, clipboard,
    commands::{Action, Call, Keys, On, Outcome, Stage},
    error_dialog::{self, Error},
    filter, menus, shell,
    slots::Later,
};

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
    glib::MainContext::default().spawn_local(async move {
        if let Err(error) = bookmarks::update(edit).await {
            let detail = io_error_message(&error);
            later.then(move |app, _| {
                error_dialog::show(
                    app,
                    Error::new(tr("Unable to update pinned folders"), detail),
                );
                true
            });
        }
    });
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
