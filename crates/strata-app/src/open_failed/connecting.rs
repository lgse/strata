// SPDX-License-Identifier: MIT

//! The card over the files while a location opened in this tab keeps the user waiting.

use std::time::Duration;

use rune::{El, Tx};

use crate::{App, application, shell};

#[derive(Default)]
pub(super) struct Wait {
    since: Option<f64>,
    announced: bool,
}

impl Wait {
    fn watch(&mut self, waiting: bool, clock: f64, tx: &mut Tx) -> bool {
        if !waiting {
            return std::mem::take(self).announced;
        }
        if self.announced {
            return false;
        }
        let since = *self.since.get_or_insert(clock);
        let left = application::CONNECTING_DELAY.as_secs_f64() - (clock - since);
        if left > 1e-6 {
            tx.wake_after(Duration::from_secs_f64(left));
            return false;
        }
        self.announced = true;
        true
    }
}

/// The address is being checked, or its mount is under way and still wanted. Connect to Server
/// reports its own progress, and a sign-in to repeat is waiting for the user.
fn waiting(app: &App) -> bool {
    if app.connect_server.is_open() {
        return false;
    }
    let mounting = app.open_failed.active_mount.as_ref().is_some_and(|active| {
        active.retry_prompt.is_none() && active.scope.is_current(&app.browser)
    });
    mounting || app.browser.pending_navigation_generation().is_some()
}

pub(super) fn poll(app: &mut App, clock: f64, tx: &mut Tx) -> bool {
    let waiting = waiting(app);
    app.open_failed.wait.watch(waiting, clock, tx)
}

pub(crate) fn overlay(app: &App) -> Option<El> {
    (app.open_failed.wait.announced && waiting(app))
        .then(|| application::connecting_card(&app.look, cancel))
}

/// The tab stays on the folder it shows; one that shows none yet opens Home.
fn cancel(app: &mut App, tx: &mut Tx) {
    super::cancel_active_mount(app);
    super::clear_pending_credentials(app);
    app.browser.cancel_deferred_reveal();
    crate::properties::clear_pending_reveal(app);
    crate::location::clear_typed(app);
    if app.browser.active_location().is_none() {
        application::cancel_argument(app, tx);
        return;
    }
    app.browser.bump_navigation_generation();
    if let Some(view) = shell::view_focus(app) {
        tx.focus(view, true);
    }
    shell::settle(app, tx);
}

#[cfg(test)]
mod tests;
