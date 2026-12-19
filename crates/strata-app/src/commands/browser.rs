// SPDX-License-Identifier: MIT

use rune::Tx;
use strata_core::model::Location;
use strata_desktop::keys::{
    KeyPress, Map, Modifiers, SHORTCUT_MODIFIERS,
    bindings::{
        ARROW_SCOPE, BACKSPACE, ENTER, HIDDEN_FILES, HISTORY_BACK, HISTORY_FORWARD, HOME_FOLDER,
        MAKE_FIRST_COLUMN, PARENT_FOLDER, REFRESH, SELECT_ALL,
    },
};

use super::{Action, Call, Holds, Keys, On, Outcome, Reads, Situation, Stage};
use crate::{
    App,
    appearance::{text_size, views},
    shell,
};

const SHIFT: Modifiers = Modifiers::SHIFT_MASK;
const SUPER: Modifiers = Modifiers::SUPER_MASK;

/// The column a call is for: the row's, the folder's, or the browser's active one.
fn depth(app: &App, on: &On) -> Option<usize> {
    match *on {
        On::Row((depth, _)) | On::Column(depth) => Some(depth),
        On::Focus => app.browser.active_depth(),
        On::Place(_) => None,
    }
}

fn toggle_hidden(app: &mut App, _: &Call<'_>, _: &mut Tx) -> Outcome {
    app.browser.toggle_hidden();
    Outcome::Ran
}

fn refresh_depth_or_remount(app: &mut App, depth: usize, tx: &mut Tx) {
    if !crate::open_failed::retry_disconnected(app, depth, tx) {
        app.browser.retry_column(depth);
    }
}

fn refresh_all_columns(app: &mut App, tx: &mut Tx) {
    let depths: Vec<usize> = (0..)
        .take_while(|depth| app.browser.location_at(*depth).is_some())
        .collect();
    if depths.is_empty() {
        app.browser.reload_active();
        return;
    }
    let mut started_remount = false;
    for depth in depths {
        if !app.browser.column_disconnected(depth) {
            app.browser.retry_column(depth);
        } else if !started_remount {
            started_remount = crate::open_failed::retry_disconnected(app, depth, tx);
            if !started_remount {
                app.browser.retry_column(depth);
            }
        }
    }
}

/// F5 reloads every open column in Columns view and only the active pane in Icons and List;
/// the pane menu's row reloads its own column.
fn refresh(app: &mut App, call: &Call<'_>, tx: &mut Tx) -> Outcome {
    let column = match call.on {
        On::Row((depth, _)) | On::Column(depth) => Some(depth),
        On::Focus => None,
        On::Place(_) => return Outcome::Declined,
    };
    strata_fs::adapters::trash_support::forget_all();
    match column {
        Some(depth) => refresh_depth_or_remount(app, depth, tx),
        None if shell::shown_view(app).is_some_and(|view| (view.shows)("columns")) => {
            refresh_all_columns(app, tx);
        }
        None => match app.browser.active_depth() {
            Some(depth) => refresh_depth_or_remount(app, depth, tx),
            None => app.browser.reload_active(),
        },
    }
    Outcome::Ran
}

fn open(app: &mut App, call: &Call<'_>, tx: &mut Tx) -> Outcome {
    let On::Row(row) = call.on else {
        return Outcome::Declined;
    };
    if app.browser.column_disconnected(row.0) {
        crate::open_failed::report_disconnected(app);
        return Outcome::Ran;
    }
    if crate::open_with::open_selection_default(app, row.0, row.1) {
        return Outcome::Ran;
    }
    let Some(view) = shell::shown_view(app) else {
        return Outcome::Declined;
    };
    (view.rows.activate)(app, row, tx);
    Outcome::Ran
}

fn open_file_location(app: &mut App, call: &Call<'_>, tx: &mut Tx) -> Outcome {
    let On::Row((depth, id)) = call.on else {
        return Outcome::Declined;
    };
    let Some((entry, _)) = crate::menus::context_entries(app, depth, id) else {
        return Outcome::Declined;
    };
    if entry.is_directory() {
        return Outcome::Declined;
    }
    let Some(folder) = entry.location.parent() else {
        return Outcome::Declined;
    };
    if let Some(open) = app.browser.open_depth(&folder) {
        crate::filter::clear_for_reveal(app, open, tx);
    }
    shell::publish(app);
    app.browser.reveal_locations(folder, vec![entry.location]);
    if shell::shown_view(app).is_some_and(|view| (view.shows)("columns")) {
        app.columns
            .follow_active(app.browser.active_depth(), &app.look, tx);
    }
    if let Some(view) = shell::view_focus(app) {
        tx.focus(view, false);
    }
    Outcome::Ran
}

fn remove_from_recent(app: &mut App, call: &Call<'_>, _: &mut Tx) -> Outcome {
    if app.browser.is_chooser_mode() {
        return Outcome::Declined;
    }
    let (depth, entries) = match call.on {
        On::Row((depth, id)) => {
            let Some((_, entries)) = crate::menus::context_entries(app, depth, id) else {
                return Outcome::Declined;
            };
            (depth, entries)
        }
        On::Focus => {
            let Some(depth) = app.browser.active_depth() else {
                return Outcome::Declined;
            };
            let entries = match crate::filter::targets::selected_with_depth(app) {
                Some((hits, at)) if at == depth => hits,
                _ => app.browser.selected_entries(),
            };
            (depth, entries)
        }
        On::Column(_) | On::Place(_) => return Outcome::Declined,
    };
    if !app
        .browser
        .location_at(depth)
        .is_some_and(|location| location.is_recent_location())
    {
        return Outcome::Declined;
    }
    let uris: Vec<String> = entries
        .into_iter()
        .filter_map(|entry| entry.recent_uri)
        .collect();
    if uris.is_empty() {
        return Outcome::Declined;
    }
    strata_fs::adapters::recent_remove_entries(shell::recent_removal(app), uris);
    Outcome::Ran
}

/// The pane menu's Select All. Ctrl+A in a view is the view's own key.
fn select_all(app: &mut App, call: &Call<'_>, _: &mut Tx) -> Outcome {
    let (Some(depth), Some(view)) = (depth(app, &call.on), shell::shown_view(app)) else {
        return Outcome::Declined;
    };
    (view.rows.select_all)(app, depth);
    Outcome::Ran
}

fn back(app: &mut App, _: &Call<'_>, _: &mut Tx) -> Outcome {
    app.browser.back();
    Outcome::Ran
}

fn forward(app: &mut App, _: &Call<'_>, _: &mut Tx) -> Outcome {
    app.browser.forward();
    Outcome::Ran
}

fn parent(app: &mut App, _: &Call<'_>, _: &mut Tx) -> Outcome {
    app.browser.parent();
    Outcome::Ran
}

fn open_as_administrator(app: &mut App, call: &Call<'_>, tx: &mut Tx) -> Outcome {
    let On::Column(depth) = call.on else {
        return Outcome::Declined;
    };
    let Some(administrator) = app
        .browser
        .location_at(depth)
        .and_then(|location| location.as_administrator())
    else {
        return Outcome::Declined;
    };
    shell::publish(app);
    app.browser.navigate_location(administrator, true);
    shell::settle(app, tx);
    Outcome::Ran
}

fn up(app: &mut App, _: &Call<'_>, _: &mut Tx) -> Outcome {
    let columns = shell::shown_view(app).is_some_and(|view| (view.shows)("columns"));
    let browser = app.browser.clone();
    if !columns {
        browser.parent();
        return Outcome::Ran;
    }
    match browser.active_depth() {
        Some(0) => {
            if let Some(parent) = browser.location_at(0).and_then(|first| first.parent()) {
                browser.navigate_to_ancestor(parent);
            }
        }
        Some(depth) => browser.close_column(depth),
        None => {}
    }
    Outcome::Ran
}

fn backspace(press: &KeyPress) -> bool {
    press.is(BACKSPACE.ignoring(SHIFT.union(SUPER)))
}

fn default_mode(app: &App, _: &Situation) -> bool {
    !shell::preferences(app).tenxer_mode
}

fn from_the_listing(_: &App, at: &Situation) -> bool {
    at.in_view()
}

fn no_text(_: &App, at: &Situation) -> bool {
    !at.text()
}

fn outside_menu(_: &App, at: &Situation) -> bool {
    at.holds() != Some(Holds::Menu)
}

fn toggle_arrow_scope(app: &mut App, _: &Call<'_>, _: &mut Tx) -> Outcome {
    shell::saved(app).change(|settings| {
        settings.arrow_navigation_scoped = !settings.arrow_navigation_scoped;
    });
    Outcome::Ran
}

fn make_first_column(app: &mut App, _: &Call<'_>, _: &mut Tx) -> Outcome {
    if !shell::shown_view(app).is_some_and(|view| (view.shows)("columns"))
        || app.browser.is_chooser_mode()
    {
        return Outcome::Declined;
    }
    let Some(depth) = app.browser.active_depth().filter(|depth| *depth > 0) else {
        return Outcome::Declined;
    };
    if app.browser.make_first_column(depth) {
        Outcome::Ran
    } else {
        Outcome::Declined
    }
}

fn home(app: &mut App, _: &Call<'_>, _: &mut Tx) -> Outcome {
    app.browser
        .navigate(Location::local(crate::launch::home_directory()));
    Outcome::Ran
}

/// The ids are the menu rows' where a row runs the command (`menus::ROWS`).
pub(super) const ACTIONS: &[Action<App>] = &[
    Action::new("toggle-arrow-scope", toggle_arrow_scope)
        .command(ARROW_SCOPE)
        .keys(&[
            Keys::at(
                Stage::DirectCommands,
                &[ARROW_SCOPE.ignoring(Modifiers::empty())],
            )
            .when(no_text),
            Keys::at(
                Stage::AfterYield,
                &[ARROW_SCOPE.ignoring(Modifiers::empty())],
            )
            .when(outside_menu),
        ]),
    Action::new("hidden", toggle_hidden)
        .command(HIDDEN_FILES)
        .keys(&[
            Keys::at(Stage::FileCommands, &[HIDDEN_FILES.in_map(Map::Default)]).when(default_mode),
        ]),
    Action::new("refresh", refresh).command(REFRESH).keys(&[
        Keys::at(Stage::FileCommands, &[REFRESH.ignoring(SHORTCUT_MODIFIERS)]),
        Keys::at(Stage::AfterYield, &[REFRESH.ignoring(Modifiers::empty())]),
    ]),
    Action::new("open", open).command(ENTER),
    Action::new("open-file-location", open_file_location),
    Action::new("open-as-administrator", open_as_administrator),
    Action::new("remove-from-recent", remove_from_recent),
    Action::new("select-all", select_all).command(SELECT_ALL),
    Action::new("make-first-column", make_first_column)
        .command(MAKE_FIRST_COLUMN)
        .keys(&[Keys::at(
            Stage::ItemNavigation,
            &[MAKE_FIRST_COLUMN.ignoring(Modifiers::empty())],
        )
        .when(from_the_listing)]),
    Action::new("history-back", back)
        .command(HISTORY_BACK)
        .keys(&[Keys::at(
            Stage::ItemNavigation,
            &[HISTORY_BACK.in_map(Map::Default).ignoring_defaults(SHIFT)],
        )
        .when(default_mode)]),
    Action::new("history-forward", forward)
        .command(HISTORY_FORWARD)
        .keys(&[Keys::at(
            Stage::ItemNavigation,
            &[HISTORY_FORWARD
                .in_map(Map::Default)
                .ignoring_defaults(SHIFT)],
        )
        .when(default_mode)]),
    Action::new("parent-folder", parent)
        .command(PARENT_FOLDER)
        .keys(&[Keys::at(
            Stage::ItemNavigation,
            &[PARENT_FOLDER.ignoring_defaults(SHIFT)],
        )]),
    Action::new("navigate-up", up).keys(&[Keys {
        stage: Stage::ItemNavigation,
        reads: Reads::Press(backspace),
        when: from_the_listing,
    }]),
    Action::new("home-folder", home)
        .command(HOME_FOLDER)
        .keys(&[Keys::at(
            Stage::ItemNavigation,
            &[HOME_FOLDER.ignoring_defaults(SHIFT)],
        )]),
    views::SHOW_COLUMNS,
    views::SHOW_ICONS,
    views::SHOW_LIST,
    text_size::LARGER,
    text_size::SMALLER,
    text_size::RESET,
];
