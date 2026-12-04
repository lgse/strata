// SPDX-License-Identifier: MIT

use strata_core::model::Location;

use super::{TransferRequest, begin_transfer_request};
use crate::{App, shell, slots::TabKey};

/// Copies or moves `sources` into the folder chosen in the floating chooser.
pub(crate) fn transfer_to_chosen(
    app: &mut App,
    destination: Location,
    sources: Vec<Location>,
    move_sources: bool,
) {
    forget_navigation(app, shell::tabs::shown_tab(app));
    let request =
        TransferRequest::new(destination, sources, move_sources).navigating_if_unrevealed();
    begin_transfer_request(app, request);
}

/// A reveal, a failure, a cancellation or a move to the dock: no navigation follows.
pub(super) fn forget_navigation(app: &mut App, tab: TabKey) {
    shell::tabs::with_tab_transfer(app, tab, |_, transfer| {
        transfer.pending_navigate = None;
    });
}

/// The foreground transfer completed: the browser goes to the destination it did not reveal.
pub(super) fn navigate_if_unrevealed(app: &mut App, tab: TabKey) {
    shell::tabs::with_tab_transfer(app, tab, |browser, transfer| {
        if let Some(destination) = transfer.pending_navigate.take() {
            browser.navigate(destination);
        }
    });
}
