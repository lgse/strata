// SPDX-License-Identifier: MIT

use strata_fs::adapters::RevealRequest;

use crate::{App, properties};

/// Reveals `request` in the window's browser.
pub(crate) fn open(app: &mut App, request: RevealRequest) {
    let RevealRequest {
        directory,
        selection,
        properties,
    } = request;
    properties::clear_pending_reveal(app);
    if selection.is_empty() {
        app.browser.navigate_location(directory, true);
        return;
    }
    if app.browser.reveal_locations(directory.clone(), selection) {
        if properties {
            // Revealed in place: no load is coming.
            properties::show_in_place_reveal(app, &directory);
        }
        return;
    }
    if properties {
        properties::arm_pending_reveal(app, directory);
    }
}
