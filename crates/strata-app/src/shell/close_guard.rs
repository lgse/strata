// SPDX-License-Identifier: MIT

use crate::{
    App, custom_actions, drive_dialogs, error_dialog,
    shell::{siblings, tabs},
};
use strata_core::i18n::tr;

/// Why a window may not close now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Refusal {
    Formatting,
    Operations,
    Jobs,
}

pub(crate) fn refusal(app: &App, last: bool) -> Option<Refusal> {
    if drive_dialogs::formatting_active(app) {
        return Some(Refusal::Formatting);
    }
    let busy = tabs::tabs(app).iter().any(|&key| tabs::is_busy(app, key));
    if busy {
        Some(Refusal::Operations)
    } else if last && custom_actions::jobs_active(app) {
        Some(Refusal::Jobs)
    } else {
        None
    }
}

/// Whether closing every open window (such as for a restart) is refused.
pub(crate) fn application_refusal(app: &App) -> Option<Refusal> {
    if drive_dialogs::formatting_active(app)
        || siblings::any_other_window_formatting(siblings::window_id(app))
    {
        return Some(Refusal::Formatting);
    }
    let busy_here = tabs::tabs(app).iter().any(|&key| tabs::is_busy(app, key));
    if busy_here || siblings::any_other_window_busy(siblings::window_id(app)) {
        Some(Refusal::Operations)
    } else if custom_actions::jobs_active(app) {
        Some(Refusal::Jobs)
    } else {
        None
    }
}

pub(crate) fn tell(app: &mut App, refusal: Refusal) {
    match refusal {
        Refusal::Formatting => error_dialog::show(
            app,
            error_dialog::Error::new(
                tr("Drive formatting is still active"),
                tr(
                    "Wait until formatting finishes before closing this window. Do not unplug the drive.",
                ),
            ),
        ),
        Refusal::Operations => tabs::operations_active(app),
        Refusal::Jobs => error_dialog::show(
            app,
            error_dialog::Error::new(
                tr("Background jobs are still active"),
                tr(
                    "Wait for Jobs to finish, or cancel them in the Jobs dashboard before closing the last window. Cancellation does not undo file changes.",
                ),
            ),
        ),
    }
}

#[cfg(test)]
mod tests;
