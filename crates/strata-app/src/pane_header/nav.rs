// SPDX-License-Identifier: MIT

use rune::{Key, KeyEvent, Mods, Tx};
use strata_desktop::keys::{
    Modifiers,
    bindings::{DOWN, FOCUS_NEXT, FOCUS_PREVIOUS, LEFT, RIGHT},
};

use super::{BUTTONS, actions, empty_trash, leftovers, thumbnail_size};
use crate::{
    App,
    commands::{Action, Call, Keys, Outcome, Situation, Stage},
    filter, shell,
};

const FOCUS_MODIFIERS: Modifiers = Modifiers::SHIFT_MASK.union(Modifiers::SUPER_MASK);
const LIST_COLUMNS_BUTTON: &str = "list-columns-button";

macro_rules! arrow {
    ($id:literal, $command:expr, $run:expr) => {
        Action::new($id, $run).command($command).keys(&[Keys::at(
            Stage::FocusNavigation,
            &[$command.ignoring(FOCUS_MODIFIERS), $command.alternates()],
        )
        .when(in_pane_header)])
    };
}

pub(super) const TO_LEFT: Action<App> = arrow!("pane-header-left", LEFT, left);
pub(super) const TO_RIGHT: Action<App> = arrow!("pane-header-right", RIGHT, right);
pub(super) const TO_DOWN: Action<App> = arrow!("pane-header-down", DOWN, down);

pub(super) const COLUMNS_TAB_NEXT: Action<App> = Action::new("columns-tab-next", columns_tab_next)
    .command(FOCUS_NEXT)
    .keys(&[Keys::at(
        Stage::DefaultTabNavigation,
        &[FOCUS_NEXT.ignoring(Modifiers::empty())],
    )
    .when(in_columns_tab_scope)]);

pub(super) const COLUMNS_TAB_PREV: Action<App> =
    Action::new("columns-tab-previous", columns_tab_prev)
        .command(FOCUS_PREVIOUS)
        .keys(&[Keys::at(
            Stage::DefaultTabNavigation,
            &[FOCUS_PREVIOUS.ignoring(Modifiers::empty())],
        )
        .when(in_columns_tab_scope)]);

enum FocusedControl {
    Pane {
        view: &'static str,
        controls: Vec<String>,
        index: usize,
    },
    Column {
        depth: usize,
        controls: Vec<String>,
        index: usize,
    },
}

/// Enabled controls in the single-pane header of `view`, in left-to-right visual order.
fn pane_controls(app: &App, view: &str) -> Vec<String> {
    let mut keys = Vec::new();
    for button in &BUTTONS {
        if (button.able)(app) {
            keys.push(format!("{view}-{}", button.suffix));
        }
    }
    let depth = app.browser.active_depth();
    if view == crate::list::VIEW {
        push_list_actions(app, depth, &mut keys);
    } else if view == crate::icons::VIEW {
        push_icons_actions(app, depth, &mut keys);
    }
    keys.push(format!("{view}-filter"));
    keys
}

fn push_list_actions(app: &App, depth: Option<usize>, keys: &mut Vec<String>) {
    if let Some(depth) = depth {
        keys.push("list-sort".to_owned());
        if leftovers::present(app, depth) {
            keys.push("list-leftovers".to_owned());
        }
        if empty_trash::enabled(app, depth) {
            keys.push("list-empty-trash".to_owned());
        }
        if actions::chooser_new_folder_shown(app) {
            keys.push("list-new-folder".to_owned());
        }
        keys.push("list-refresh".to_owned());
        if crate::sort::recent_direction_enabled(app, depth) {
            keys.push("list-sort-direction".to_owned());
        }
    }
    keys.push(LIST_COLUMNS_BUTTON.to_owned());
}

fn push_icons_actions(app: &App, depth: Option<usize>, keys: &mut Vec<String>) {
    if let Some(depth) = depth {
        if actions::chooser_new_folder_shown(app) {
            keys.push("icons-new-folder".to_owned());
        }
        if leftovers::present(app, depth) {
            keys.push("icons-leftovers".to_owned());
        }
        if empty_trash::enabled(app, depth) {
            keys.push("icons-empty-trash".to_owned());
        }
        keys.push("icons-refresh".to_owned());
    }
    keys.push(thumbnail_size::BUTTON.to_owned());
    if let Some(depth) = depth {
        if crate::sort::direction_enabled(app, depth) {
            keys.push("icons-sort-direction".to_owned());
        }
        keys.push("icons-sort".to_owned());
    }
}

/// Enabled controls in column `depth`'s header, in left-to-right visual order.
fn column_controls(app: &App, depth: usize) -> Vec<String> {
    if depth >= app.columns.open_count() {
        return Vec::new();
    }
    let tenxer = shell::preferences(app).tenxer_mode;
    let mut keys = Vec::new();
    if leftovers::present(app, depth) {
        keys.push(format!("columns-leftovers-{depth}"));
    }
    if empty_trash::enabled(app, depth) {
        keys.push(format!("columns-empty-trash-{depth}"));
    }
    if tenxer {
        return keys;
    }
    if actions::chooser_new_folder_shown(app) {
        keys.push(format!("columns-new-folder-{depth}"));
    }
    keys.push(format!("columns-refresh-{depth}"));
    if crate::sort::direction_enabled(app, depth) {
        keys.push(format!("columns-sort-direction-{depth}"));
    }
    keys.push(format!("columns-sort-{depth}"));
    keys.push(format!("columns-filter-{depth}"));
    if depth > 0
        && let Some(col_key) = app.columns.column_key(depth)
    {
        keys.push(strata_components::columns::keys::close(&col_key));
    }
    keys
}

pub(crate) fn is_column_control(app: &App, depth: usize, key: &str) -> bool {
    column_controls(app, depth).iter().any(|k| k == key)
}

fn focused_control(app: &App, focused: Option<&str>) -> Option<FocusedControl> {
    let focused = focused?;
    let view = shell::view_focus(app)?;
    if view == crate::columns::VIEW {
        for depth in 0..app.columns.open_count() {
            let controls = column_controls(app, depth);
            if let Some(index) = controls.iter().position(|key| key == focused) {
                return Some(FocusedControl::Column {
                    depth,
                    controls,
                    index,
                });
            }
        }
        return None;
    }
    let controls = pane_controls(app, view);
    let index = controls.iter().position(|key| key == focused)?;
    Some(FocusedControl::Pane {
        view,
        controls,
        index,
    })
}

/// Up from the top entry (or an empty folder) of a single-pane view moves into its header.
pub(crate) fn focus_from_listing(app: &mut App, view: &str, tx: &mut Tx) -> bool {
    if shell::arrows_scoped(app) {
        return false;
    }
    let Some(first) = pane_controls(app, view).into_iter().next() else {
        return false;
    };
    tx.focus(first, true);
    true
}

/// Up from the top entry (or an empty folder) of a Columns column moves into its header.
pub(crate) fn focus_column_from_listing(app: &mut App, depth: usize, tx: &mut Tx) -> bool {
    if shell::arrows_scoped(app) {
        return false;
    }
    focus_column_header(app, depth, false, tx)
}

fn focus_column_header(app: &mut App, depth: usize, from_right: bool, tx: &mut Tx) -> bool {
    let controls = column_controls(app, depth);
    let target = match from_right {
        true => controls.last().cloned(),
        false => controls.first().cloned(),
    };
    let Some(key) = target else {
        return false;
    };
    if app.columns.targeted_depth() != depth {
        app.columns.hold_header(None);
        app.columns.target_header(depth, &app.look, tx);
    }
    tx.focus_when_shown(key, true);
    true
}

fn in_pane_header(app: &App, at: &Situation) -> bool {
    !shell::preferences(app).tenxer_mode
        && !at.text()
        && focused_control(app, at.focused()).is_some()
}

fn in_columns_tab_scope(app: &App, at: &Situation) -> bool {
    !shell::preferences(app).tenxer_mode
        && shell::view_focus(app) == Some(crate::columns::VIEW)
        && at.holds().is_none()
        && (at.in_view()
            || matches!(
                focused_control(app, at.focused()),
                Some(FocusedControl::Column { .. })
            ))
}

fn left(app: &mut App, _: &Call<'_>, tx: &mut Tx) -> Outcome {
    match focused_control(app, tx.focused()) {
        Some(FocusedControl::Pane {
            controls, index, ..
        }) => {
            if index > 0 {
                tx.focus(&controls[index - 1], true);
            } else {
                let _ = shell::focus_sidebar(app, tx);
            }
            Outcome::Ran
        }
        Some(FocusedControl::Column {
            depth,
            controls,
            index,
        }) => {
            if index > 0 {
                tx.focus(&controls[index - 1], true);
            } else if let Some(prev) = depth.checked_sub(1) {
                focus_column_header(app, prev, true, tx);
            } else {
                let _ = shell::leave_view_at_start(app, tx);
            }
            Outcome::Ran
        }
        None => Outcome::Declined,
    }
}

fn right(app: &mut App, _: &Call<'_>, tx: &mut Tx) -> Outcome {
    match focused_control(app, tx.focused()) {
        Some(FocusedControl::Pane {
            controls, index, ..
        }) => {
            if index + 1 < controls.len() {
                tx.focus(&controls[index + 1], true);
            }
            Outcome::Ran
        }
        Some(FocusedControl::Column {
            depth,
            controls,
            index,
        }) => {
            if index + 1 < controls.len() {
                tx.focus(&controls[index + 1], true);
            } else if depth + 1 < app.columns.open_count() {
                focus_column_header(app, depth + 1, false, tx);
            }
            Outcome::Ran
        }
        None => Outcome::Declined,
    }
}

fn down(app: &mut App, _: &Call<'_>, tx: &mut Tx) -> Outcome {
    match focused_control(app, tx.focused()) {
        Some(FocusedControl::Pane { view, .. }) => {
            if !filter::is_open_in_pane(app, view) || !filter::focus_open_field(app, tx) {
                tx.focus(view, true);
            }
            Outcome::Ran
        }
        Some(FocusedControl::Column { depth, .. }) => {
            if !filter::is_open_in_column(app, depth) || !filter::focus_open_field(app, tx) {
                app.columns.focus_column(depth, &app.look, tx);
                tx.focus(crate::columns::VIEW, true);
            }
            Outcome::Ran
        }
        None => Outcome::Declined,
    }
}

fn columns_tab_next(app: &mut App, _: &Call<'_>, tx: &mut Tx) -> Outcome {
    if std::mem::take(&mut app.pane_header.pass_through_tab) {
        return Outcome::Declined;
    }
    let focused = tx.focused();
    if focused == Some(crate::columns::VIEW) {
        return Outcome::Declined;
    }
    let Some(FocusedControl::Column {
        depth,
        controls,
        index,
    }) = focused_control(app, focused)
    else {
        return Outcome::Declined;
    };
    if index + 1 < controls.len() {
        tx.focus(&controls[index + 1], true);
    } else if filter::is_open_in_column(app, depth) {
        let _ = filter::focus_open_field(app, tx);
    } else {
        app.columns.focus_column(depth, &app.look, tx);
        tx.focus(crate::columns::VIEW, true);
    }
    Outcome::Ran
}

fn columns_tab_prev(app: &mut App, _: &Call<'_>, tx: &mut Tx) -> Outcome {
    if std::mem::take(&mut app.pane_header.pass_through_tab) {
        return Outcome::Declined;
    }
    let focused = tx.focused();
    if focused == Some(crate::columns::VIEW) {
        let depth = app.columns.active();
        if filter::is_open_in_column(app, depth) && filter::focus_open_field(app, tx) {
            return Outcome::Ran;
        }
        return match focus_column_header(app, depth, true, tx) {
            true => Outcome::Ran,
            false => Outcome::Declined,
        };
    }
    let Some(FocusedControl::Column {
        controls, index, ..
    }) = focused_control(app, focused)
    else {
        return Outcome::Declined;
    };
    if index > 0 {
        tx.focus(&controls[index - 1], true);
    } else {
        leave_columns_backward(app, tx);
    }
    Outcome::Ran
}

/// Handles `Tab` and `Shift+Tab` while a Columns filter field owns focus (before Rune's built-in Tab).
pub(crate) fn column_filter_tab(app: &mut App, backward: bool, tx: &mut Tx) -> bool {
    if shell::preferences(app).tenxer_mode {
        return false;
    }
    let Some(depth) = filter::column_field_has_focus(app, tx.focused()) else {
        return false;
    };
    filter::blur_field(app);
    if backward {
        if !focus_column_header(app, depth, true, tx) {
            leave_columns_backward(app, tx);
        }
    } else {
        app.columns.focus_column(depth, &app.look, tx);
        tx.focus(crate::columns::VIEW, true);
    }
    true
}

fn leave_columns_backward(app: &mut App, tx: &mut Tx) {
    app.pane_header.pass_through_tab = true;
    tx.focus(crate::columns::VIEW, false);
    tx.send_key(KeyEvent {
        key: Key::Tab,
        mods: Mods {
            shift: true,
            ..Mods::default()
        },
    });
}

#[cfg(test)]
mod tests;
