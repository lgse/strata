// SPDX-License-Identifier: MIT

use rune::Tx;
use strata_desktop::keys::{Map, bindings::*};

use crate::{
    App,
    commands::{Action, Call, Keys, Outcome, Situation, Stage},
    shell, tenxer,
};

macro_rules! direct_sorts {
    ($($id:literal: $command:ident,)*) => {
        &[$(
            Action::new($id, sort)
                .command($command)
                .keys(&[
                    Keys::at(Stage::DirectCommands, &[$command.in_map(Map::Default)])
                        .when(from_default_listing),
                ]),
        )*]
    };
}

pub(super) const COMMANDS: &[Action<App>] = direct_sorts! {
    "sort-by-name": SORT_BY_NAME,
    "sort-by-modified": SORT_BY_MODIFIED,
    "sort-by-size": SORT_BY_SIZE,
    "sort-by-type": SORT_BY_TYPE,
    "sort-by-extension": SORT_BY_EXTENSION,
    "sort-by-created": SORT_BY_CREATED,
    "sort-by-unsorted": SORT_BY_UNSORTED,
    "sort-names-natural": SORT_BY_NATURAL,
    "sort-names-alphabetical": SORT_BY_ALPHABETICAL,
    "sort-names-case-sensitive": SORT_BY_CASE_SENSITIVE,
    "toggle-folders-first": SORT_BY_FOLDERS_FIRST,
    "toggle-hidden-last": SORT_BY_HIDDEN_LAST,
};

fn from_default_listing(app: &App, at: &Situation) -> bool {
    !shell::preferences(app).tenxer_mode && !app.chooser.is_active() && !at.text() && at.in_view()
}

fn sort(app: &mut App, call: &Call<'_>, _: &mut Tx) -> Outcome {
    match call.press {
        Some(press) if tenxer::complete_sort(app, press) => Outcome::Ran,
        _ => Outcome::Declined,
    }
}

#[cfg(test)]
mod tests;
