// SPDX-License-Identifier: MIT

use rune::{El, Tx};
use strata_components::header;
use strata_kit::icons::IconName;

use crate::App;

pub(super) fn present(app: &App, depth: usize) -> bool {
    !app.browser.column_leftovers(depth).is_empty()
}

/// The button over the column at `depth`, when it lists recoverable leftovers.
pub(super) fn built(app: &App, depth: usize) -> Option<El> {
    if !present(app, depth) {
        return None;
    }
    let look = &app.look;
    let built = header::action(look, IconName::Warning, &app.pane_header.labels.leftovers)
        .on_press_tx(move |app: &mut App, _: &mut Tx| {
            app.browser.request_leftover_review(depth);
        })
        .build(&look.accent_icon_kit());
    Some(built)
}
