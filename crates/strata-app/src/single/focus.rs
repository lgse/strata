// SPDX-License-Identifier: MIT

use rune::Tx;

use super::SinglePane;
use crate::{App, commands::Holds, filter, shell};

/// Whether an in-flight navigation may hand keyboard focus to the listing on arrival.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum NavigationFocus {
    /// No `NavigationStarting` preceded this folder change (launch, view switch, or regroup).
    #[default]
    Idle,
    /// Explicit visit, or history/parent navigation started from inside the pane or nowhere.
    Take,
    /// History/parent navigation started while focus belonged outside the pane.
    Keep,
}

/// Records whether the navigation starting now may move keyboard focus to `V::KEY`.
pub(super) fn leave<V: SinglePane>(app: &mut App, history: bool, tx: &Tx) {
    let focus = if !history || pane_or_none_has_focus::<V>(app, tx) {
        NavigationFocus::Take
    } else {
        NavigationFocus::Keep
    };
    V::single_mut(app).navigation_focus = focus;
}

/// Focuses `V::KEY` after a folder arrives, when `V` is the active view, no modal, popover,
/// menu, prompt, location edit, inline rename, or chooser name holds the keyboard, and the
/// route permits it.
pub(super) fn arrive<V: SinglePane>(app: &mut App, tx: &mut Tx) {
    let policy = std::mem::take(&mut V::single_mut(app).navigation_focus);
    if !can_take_focus::<V>(app) {
        return;
    }
    let allowed = match policy {
        NavigationFocus::Take => true,
        NavigationFocus::Keep => false,
        NavigationFocus::Idle => view_or_pane_or_none_has_focus::<V>(app, tx),
    };
    if allowed {
        tx.focus(V::KEY, false);
    }
}

fn can_take_focus<V: SinglePane>(app: &App) -> bool {
    shell::view_focus(app) == Some(V::KEY)
        && !overlay_or_edit_holds_keyboard(app)
        && !app.chooser.name_focused()
}

fn overlay_or_edit_holds_keyboard(app: &App) -> bool {
    shell::parts(app).active().any(|part| {
        matches!(
            (part.keyboard)(app),
            Some(
                Holds::Location
                    | Holds::Edit
                    | Holds::Prompt
                    | Holds::Menu
                    | Holds::Modal { .. }
                    | Holds::Popover
            )
        )
    })
}

fn pane_or_none_has_focus<V: SinglePane>(app: &App, tx: &Tx) -> bool {
    match tx.focused() {
        None => true,
        Some(key) => {
            key == V::KEY
                || key.starts_with("surface-")
                || filter::pane_field_has_focus(app, V::KEY, Some(key))
        }
    }
}

fn view_or_pane_or_none_has_focus<V: SinglePane>(app: &App, tx: &Tx) -> bool {
    pane_or_none_has_focus::<V>(app, tx) || tx.focused().is_some_and(is_view_focus)
}

fn is_view_focus(key: &str) -> bool {
    matches!(
        key,
        crate::columns::VIEW | crate::icons::VIEW | crate::list::VIEW
    )
}
