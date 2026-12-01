// SPDX-License-Identifier: MIT

use rune::Tx;

use crate::{App, commands::Holds};

/// Whether a part held the keyboard as a modal at the last poll.
#[derive(Default)]
pub(super) struct Grab {
    modal: bool,
}

/// Ends the shown view's gestures when a modal layer has opened since the last poll.
pub(super) fn follow(app: &mut App, tx: &mut Tx) -> bool {
    let modal = super::parts(app)
        .active()
        .any(|part| matches!((part.keyboard)(app), Some(Holds::Modal { .. })));
    let opened = modal && !app.window.grab.modal;
    app.window.grab.modal = modal;
    if opened {
        if let Some(view) = super::shown_view(app) {
            (view.end_gestures)(app);
        }
        return super::tabs::release_any_pressed_location_hold(app, tx);
    }
    false
}

#[cfg(test)]
mod tests;
