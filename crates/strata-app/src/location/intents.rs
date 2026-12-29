// SPDX-License-Identifier: MIT

use rune::{Mods, TextEdit, Tx};
use strata_components::{
    contract::dnd::{DropAction, DropOffer},
    location_bar::{LocationIntent, Polled, Via},
};
use strata_core::model::Location;
#[cfg(test)]
use strata_fs::services::LocationValidationError;

use crate::{
    App,
    commands::{self, On},
    mount_prompts::operation::credentials_from_location_input,
    open_failed, shell,
};

/// One of the bar's intents, or one a call into its state raised.
pub(super) fn heard(app: &mut App, intent: LocationIntent, tx: &mut Tx) {
    match intent {
        LocationIntent::Open { id, via } => open(app, &id, via, tx),
        LocationIntent::OpenInNewTab { id } => open_in_new(app, &id, "open-in-tab", tx),
        LocationIntent::OpenInNewWindow { id } => open_in_new(app, &id, "open-in-window", tx),
        LocationIntent::Submit { text } => submit(app, &text, tx),
        LocationIntent::Cancelled => {
            app.location.typed = None;
            give_back(app, tx);
        }
        LocationIntent::Complete(query) => {
            let later = app.location.later.clone();
            super::completion::complete(app, query, &later, tx);
        }
        LocationIntent::CancelCompletion => app.location.completing.cancel(),
        LocationIntent::CopyPath => {
            if let Some(folder) = app.location.shown.clone() {
                commands::run(app, "copy-path", On::Place(folder), tx);
            }
        }
        LocationIntent::DropInto { id, dropped } => {
            if let Some(folder) = crumb(app, &id) {
                crate::dnd::commit_file_drop(app, folder, &dropped, tx);
            }
        }
        LocationIntent::DropHover { .. } => {}
        other => tracing::debug!(?other, "the location bar asked for what is not ported yet"),
    }
}

pub(super) fn drop_action(
    app: &App,
    id: &str,
    offer: &DropOffer,
    mods: Mods,
) -> Option<DropAction> {
    let folder = crumb(app, id)?;
    crate::dnd::drop_action(app, &folder, offer, mods)
}

/// Routes what a call into the bar's state raised, as the bar routes its own.
pub(super) fn route(app: &mut App, polled: Polled, tx: &mut Tx) {
    for intent in polled.intents {
        heard(app, intent, tx);
    }
}

pub(super) fn route_ticked(app: &mut App, polled: Polled, tx: &mut Tx) {
    for intent in polled.intents {
        match intent {
            LocationIntent::Cancelled if tx.focused().is_some() => app.location.typed = None,
            intent => heard(app, intent, tx),
        }
    }
}

/// The folder of the crumb the bar calls `id`.
fn crumb(app: &App, id: &str) -> Option<Location> {
    let index = id.parse::<usize>().ok()?;
    app.location.crumbs.get(index).cloned()
}

fn open(app: &mut App, id: &str, via: Via, tx: &mut Tx) {
    if matches!(via, Via::Spring) && !shell::preferences(app).drag_hover_navigation {
        return;
    }
    let Some(folder) = crumb(app, id) else {
        return;
    };
    shell::publish(app);
    let browser = app.browser.clone();
    match via {
        Via::Click | Via::Menu => browser.navigate_to_ancestor(folder),
        Via::Spring => browser.navigate_location(folder, false),
    }
    shell::settle(app, tx);
}

/// A crumb's middle click: its folder in a new tab or window, by the command `command`.
fn open_in_new(app: &mut App, id: &str, command: &str, tx: &mut Tx) {
    if let Some(folder) = crumb(app, id) {
        commands::run(app, command, On::Place(folder), tx);
    }
}

fn submit(app: &mut App, text: &str, tx: &mut Tx) {
    app.location.state.edit = TextEdit::new("");
    shell::publish(app);
    let previous = app.browser.active_location();
    let browser = app.browser.clone();
    let opened = credentials_from_location_input(text).and_then(|(input, credentials)| {
        browser
            .navigate_input_located(&input, None)
            .map(|target| (input, target, credentials))
    });
    match opened {
        Ok((input, target, credentials)) => {
            let reopened = previous
                .as_ref()
                .is_some_and(|active| open_failed::same_location(active, &target));
            if reopened {
                open_failed::clear_pending_credentials(app);
                app.location.typed = None;
            } else {
                open_failed::set_pending_credentials(app, target, credentials);
                app.location.typed = Some(input);
            }
            shell::settle(app, tx);
            give_back(app, tx);
        }
        Err(error) => {
            open_failed::clear_pending_credentials(app);
            app.location.typed = None;
            shell::settle(app, tx);
            give_back(app, tx);
            open_failed::typed_refused(app, &error);
        }
    }
}

#[cfg(test)]
pub(super) fn typed(text: &str) -> Result<String, LocationValidationError> {
    credentials_from_location_input(text).map(|(sanitized, _)| sanitized)
}

/// The keyboard goes back to the shown view (`browser.focus_active()`).
fn give_back(app: &App, tx: &mut Tx) {
    if let Some(view) = shell::view_focus(app) {
        tx.focus(view, true);
    }
}
