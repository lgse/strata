// SPDX-License-Identifier: MIT

use rune::Tx;
use strata_core::model::FileEntry;
use strata_desktop::keys::{Map, Modifiers, bindings::OPEN_IN_NEW_TAB};

use super::{open_in_background_tab, open_in_new_tab};
use crate::{
    App,
    commands::{self, Action, Call, Keys, On, Outcome, Situation, Stage},
    menus,
    shell::{self, tabs::tabs},
};

/// `item_view_has_focus() && !text_has_focus()`.
pub(crate) fn from_the_listing(_: &App, at: &Situation) -> bool {
    at.in_view() && !at.text()
}

pub(crate) enum Focused {
    /// The result under the results' cursor, with its column depth.
    Result(usize, FileEntry),
    /// The browser's cursor entry, with its column depth.
    Entry(usize, FileEntry),
}

pub(crate) fn focused(app: &App) -> Option<Focused> {
    let result = crate::filter::targets::under_cursor(app)
        .map(|(depth, entry)| Focused::Result(depth, entry));
    result.or_else(|| {
        app.browser
            .focused_item()
            .map(|(depth, _, entry)| Focused::Entry(depth, entry))
    })
}

fn open_focused(app: &mut App, tx: &mut Tx) -> Outcome {
    match focused(app) {
        None => Outcome::Declined,
        Some(Focused::Result(depth, _) | Focused::Entry(depth, _))
            if app.browser.column_disconnected(depth) =>
        {
            crate::open_failed::report_disconnected(app);
            Outcome::Ran
        }
        Some(Focused::Result(_, entry) | Focused::Entry(_, entry)) if entry.is_directory() => {
            open_in_new_tab(app, entry.location, tx);
            Outcome::Ran
        }
        Some(Focused::Result(_, file)) => {
            app.browser.open_location(file.location);
            Outcome::Ran
        }
        Some(Focused::Entry(..)) => {
            commands::run(app, "activate", On::Focus, tx);
            Outcome::Ran
        }
    }
}

fn opened(app: &mut App, call: &Call<'_>, tx: &mut Tx) -> Outcome {
    if app.browser.is_chooser_mode() {
        return Outcome::Declined;
    }
    match &call.on {
        On::Place(location) => open_in_new_tab(app, location.clone(), tx),
        On::Row((depth, id)) => {
            if app.browser.column_disconnected(*depth) {
                crate::open_failed::report_disconnected(app);
                return Outcome::Ran;
            }
            let Some((_, entries)) = menus::context_entries(app, *depth, *id) else {
                return Outcome::Declined;
            };
            let folders: Vec<_> = entries
                .into_iter()
                .filter(FileEntry::is_directory)
                .collect();
            let last = folders.len().saturating_sub(1);
            for (index, folder) in folders.into_iter().enumerate() {
                if index == last {
                    open_in_new_tab(app, folder.location, tx);
                } else {
                    open_in_background_tab(app, folder.location, tabs(app).len(), tx);
                }
            }
        }
        On::Focus => return open_focused(app, tx),
        On::Column(depth) => {
            let Some(location) = app.browser.location_at(*depth) else {
                return Outcome::Declined;
            };
            open_in_new_tab(app, location, tx);
        }
    }
    Outcome::Ran
}

fn in_default_listing(app: &App, at: &Situation) -> bool {
    !shell::preferences(app).tenxer_mode && from_the_listing(app, at)
}

fn in_tenxer_listing(app: &App, at: &Situation) -> bool {
    shell::preferences(app).tenxer_mode && from_the_listing(app, at)
}

/// In default mode Ctrl wins over Shift, so Ctrl+Shift+Enter opens a tab, not a window.
/// In 10xer mode `OPEN_IN_NEW_TAB` matches exact modifiers so Ctrl+Shift+Enter is a no-op.
pub(super) const OPEN_IN_TAB: Action<App> = Action::new("open-in-tab", opened)
    .command(OPEN_IN_NEW_TAB)
    .keys(&[
        Keys::at(
            Stage::ItemNavigation,
            &[OPEN_IN_NEW_TAB
                .in_map(Map::Default)
                .ignoring(Modifiers::SHIFT_MASK)],
        )
        .when(in_default_listing),
        Keys::at(
            Stage::ItemNavigation,
            &[OPEN_IN_NEW_TAB.in_map(Map::Tenxer)],
        )
        .when(in_tenxer_listing),
    ]);
