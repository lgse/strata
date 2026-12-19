// SPDX-License-Identifier: MIT

use std::rc::Rc;

use rune::Tx;
use strata_fs::app::{Browser, FreshnessInput, Presence};

use super::Window;
use crate::App;

/// The presence `window` gives its active tab's browser.
pub(super) fn of(window: &Window) -> Presence {
    match (window.on_screen, window.active) {
        (false, _) => Presence::Hidden,
        (true, true) => Presence::Focused,
        (true, false) => Presence::Visible,
    }
}

/// Gives `browser` the presence, and keeps the rest of what it rechecks by.
pub(super) fn give(browser: &Rc<Browser>, presence: Presence) {
    let current = browser.freshness_input();
    if current.presence != presence {
        browser.set_freshness(FreshnessInput {
            presence,
            ..current
        });
    }
}

/// Gives the active tab's browser the window's presence and parks every other tab as hidden.
pub(super) fn follow(app: &App) {
    super::sync_freshness_hold(app);
    let prev = app.browser.freshness_input().presence;
    let next = of(&app.window);
    give(&app.browser, next);
    app.window
        .tabs
        .for_each_parked(|browser, _| give(browser, Presence::Hidden));
    if prev != Presence::Focused && next == Presence::Focused {
        app.plugins.on_window_focused();
    }
}

/// Rune's visibility hook: the window went off screen, or came back.
pub(crate) fn window_shown(app: &mut App, shown: bool, _: &mut Tx) {
    app.window.on_screen = shown;
    app.window.settings.set_window_on_screen(shown);
    follow(app);
}

#[cfg(test)]
mod tests;
