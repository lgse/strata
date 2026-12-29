// SPDX-License-Identifier: MIT
//! Remote folders whose server says they take no changes. A folder that is not open, or whose
//! server does not say, stays allowed and reports its own failure.

use strata_core::{
    i18n::tr,
    model::{FileEntry, Location},
};

use crate::{
    App,
    error_dialog::{self, Error},
};

pub(crate) fn read_only(app: &App, folder: &Location) -> bool {
    app.browser.can_write_to(folder) == Some(false)
}

/// The read-only folder that holds one of `items`, which can then not be renamed or taken out.
pub(crate) fn holder<'a>(
    app: &App,
    items: impl IntoIterator<Item = &'a Location>,
) -> Option<Location> {
    items
        .into_iter()
        .filter_map(Location::parent)
        .find(|folder| read_only(app, folder))
}

pub(crate) fn holds(app: &App, entries: &[FileEntry]) -> bool {
    holder(app, entries.iter().map(|entry| &entry.location)).is_some()
}

/// [`read_only`], telling the user why nothing happened.
pub(crate) fn refuse(app: &mut App, folder: &Location) -> bool {
    let refused = read_only(app, folder);
    if refused {
        report(app, folder);
    }
    refused
}

/// [`holder`], telling the user why nothing happened.
pub(crate) fn refuse_changing<'a>(
    app: &mut App,
    items: impl IntoIterator<Item = &'a Location>,
) -> bool {
    let holder = holder(app, items);
    if let Some(folder) = &holder {
        report(app, folder);
    }
    holder.is_some()
}

pub(crate) fn explanation(folder: &Location) -> String {
    rust_i18n::t!(
        "%{name}: This location is read-only.",
        name = folder.display_name()
    )
    .into_owned()
}

fn report(app: &mut App, folder: &Location) {
    let view = crate::shell::view_focus(app);
    error_dialog::show(
        app,
        Error::new(tr("Unable to complete operation"), explanation(folder)).returning_to(view),
    );
}

#[cfg(test)]
mod tests;
