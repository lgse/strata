// SPDX-License-Identifier: MIT

use rune::Tx;

use super::{bar, place::Where, route};
use crate::{
    App,
    commands::{Holds, Situation},
};

/// Whether focus is currently inside the filtered column (its field, header buttons, or rows).
fn in_filtered_column(app: &App, depth: usize, focused: Option<&str>) -> bool {
    let field = bar(app).field_key();
    focused == Some(field.as_str())
        || (focused == Some(crate::columns::VIEW) && app.columns.active() == depth)
        || focused.is_some_and(|key| crate::pane_header::is_column_control(app, depth, key))
}

fn filter_holds_itself_open(app: &App) -> bool {
    app.filter.refocus_field || app.filter.state.tenxer()
}

fn overlay_holds_focus(app: &App, tx: &Tx) -> bool {
    app.sort.holds_focus()
        || app.menu.holds_focus(tx.clock())
        || app.settings_dialog.holds_focus_until_unmount()
}

fn situation_holds_focus(app: &App, tx: &Tx) -> bool {
    matches!(
        Situation::of(app, tx).holds(),
        Some(Holds::Modal { .. } | Holds::Menu | Holds::Edit | Holds::Prompt)
    )
}

/// Overlays and transitions that keep a Columns filter open while focus is outside its column.
fn keeps_filter_open(app: &App, depth: usize, tx: &Tx) -> bool {
    filter_holds_itself_open(app)
        || overlay_holds_focus(app, tx)
        || situation_holds_focus(app, tx)
        || crate::preview::owns_focus_for_depth(app, depth, tx)
}

pub(super) fn follow(app: &mut App, tx: &mut Tx) -> bool {
    let Some(depth) = app
        .filter
        .open_in
        .as_ref()
        .filter(|open| open.place == Where::Columns && app.filter.state.is_open())
        .map(|open| open.depth)
    else {
        app.filter.seen_in_column = false;
        return false;
    };
    let focused = tx.focused();
    if in_filtered_column(app, depth, focused) {
        app.filter.seen_in_column = true;
        return false;
    }
    if !app.filter.seen_in_column || focused.is_none() {
        return false;
    }
    if keeps_filter_open(app, depth, tx) {
        return false;
    }
    let polled = app.filter.state.close();
    route(app, polled, tx);
    true
}
