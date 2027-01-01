// SPDX-License-Identifier: MIT

use rune::{Key, KeyEvent, Mods, Tx};
use strata_components::{
    collection::keyboard::{Command as Nav, RangeKind, Target, Vertical},
    context_menu::menu_chord,
    contract::Direction,
};
use strata_core::{i18n::tr, model::FileEntry};
use strata_desktop::keys::{self as key_catalog, KeyPress, Map, Modifiers, bindings::*};

use super::{
    ChordKind, arm_default_chord, bookmarks, chords, end_active_range, preview_keys, prompts::find,
    run_collection_command, shows, verbs,
};
use crate::{
    App,
    commands::{self, Action, Call, Holds, Keys, On, Outcome, Reads, Situation, Stage},
    filter, preview, shell,
};

pub(super) fn reads_press(press: &KeyPress) -> bool {
    !press.is_modifier() && !press.is_void()
}

const HEADER_FIRST: &str = "header-sidebar-toggle";

pub(super) const COMMANDS: &[Action<App>] = &[
    Action::new("tenxer-entry", bookmarks::on_entry_key).keys(&[Keys {
        stage: Stage::Entry,
        reads: Reads::Press(reads_press),
        when: |_, _| true,
    }]),
    Action::new("tenxer-mode", toggle_mode)
        .command(TENXER_MODE)
        .keys(&[
            Keys::at(
                Stage::TenxerKeys,
                &[TENXER_MODE.ignoring(Modifiers::empty())],
            )
            .when(outside_modal),
            Keys::at(
                Stage::DirectCommands,
                &[TENXER_MODE.ignoring(Modifiers::empty())],
            )
            .when(outside_modal),
            Keys::at(
                Stage::AfterYield,
                &[TENXER_MODE.ignoring(Modifiers::empty())],
            ),
        ]),
    Action::new("tenxer-keys", tenxer_stage).keys(&[Keys {
        stage: Stage::TenxerKeys,
        reads: Reads::Press(reads_press),
        when: tenxer_active,
    }]),
    Action::new("tenxer-tab-next", tenxer_tab_next)
        .command(FOCUS_NEXT)
        .keys(&[Keys::at(
            Stage::FocusNavigation,
            &[FOCUS_NEXT.ignoring(Modifiers::empty())],
        )
        .when(in_tenxer_browser_tab)]),
    Action::new("tenxer-tab-previous", tenxer_tab_previous)
        .command(FOCUS_PREVIOUS)
        .keys(&[Keys::at(
            Stage::FocusNavigation,
            &[FOCUS_PREVIOUS.ignoring(Modifiers::empty())],
        )
        .when(in_tenxer_browser_tab)]),
    Action::new("tenxer-swallow-typing", swallow_unclaimed_typing).keys(&[Keys {
        stage: Stage::ItemNavigation,
        reads: Reads::Press(claims_file_list_typing),
        when: in_tenxer_listing,
    }]),
];

fn in_tenxer_browser_tab(app: &App, at: &Situation) -> bool {
    !app.chooser.is_active()
        && !app.is_preview_window()
        && shell::preferences(app).tenxer_mode
        && at.holds().is_none()
        && !at.beside_files()
}

fn tenxer_tab_next(app: &mut App, _: &Call<'_>, tx: &mut Tx) -> Outcome {
    tenxer_tab_step(app, true, tx);
    Outcome::Ran
}

fn tenxer_tab_previous(app: &mut App, _: &Call<'_>, tx: &mut Tx) -> Outcome {
    tenxer_tab_step(app, false, tx);
    Outcome::Ran
}

fn tenxer_tab_step(app: &mut App, forward: bool, tx: &mut Tx) {
    let at = Situation::of(app, tx);
    if at.in_view() {
        if forward {
            tx.focus(HEADER_FIRST, true);
        }
        return;
    }
    if let Some(view) = shell::view_focus(app) {
        tx.focus(view, true);
    }
}

fn outside_modal(_: &App, at: &Situation) -> bool {
    !matches!(at.holds(), Some(Holds::Modal { .. }))
}

fn tenxer_active(app: &App, at: &Situation) -> bool {
    shell::preferences(app).tenxer_mode
        && !matches!(
            at.holds(),
            Some(Holds::Modal { .. } | Holds::Menu | Holds::Popover)
        )
}

fn in_tenxer_listing(app: &App, at: &Situation) -> bool {
    shell::preferences(app).tenxer_mode && at.in_view()
}

fn claims_file_list_typing(press: &KeyPress) -> bool {
    (press.is(SPACE.ignoring(Modifiers::SHIFT_MASK)) || filter::is_typing_key(press))
        && !press.is_any(key_catalog::direct_commands(Map::Tenxer))
}

fn swallow_unclaimed_typing(_: &mut App, _: &Call<'_>, _: &mut Tx) -> Outcome {
    Outcome::Ran
}

fn toggle_mode(app: &mut App, _: &Call<'_>, tx: &mut Tx) -> Outcome {
    let in_view = Situation::of(app, tx).in_view();
    let enabled = !shell::preferences(app).tenxer_mode;
    super::set_mode(app, enabled, tx);
    if in_view && let Some(view) = shell::view_focus(app) {
        tx.focus_when_shown(view, true);
    }
    Outcome::Ran
}

fn tenxer_stage(app: &mut App, call: &Call<'_>, tx: &mut Tx) -> Outcome {
    let Some(press) = call.press else {
        return Outcome::Declined;
    };
    let at = Situation::of(app, tx);
    if at.text() {
        return Outcome::Declined;
    }
    let input = preview_keys::Input {
        press,
        event: call.event,
    };
    window_or_chord(app, press, &at, tx)
        .or_else(|| chrome_or_escape(app, input, &at, tx))
        .or_else(|| listing_or_unbound(app, input, &at, tx))
        .unwrap_or(Outcome::Declined)
}

fn window_or_chord(
    app: &mut App,
    press: &KeyPress,
    at: &Situation,
    tx: &mut Tx,
) -> Option<Outcome> {
    if app.tenxer.armed.is_some() {
        return Some(chords::handle_armed_chord(app, press, tx));
    }
    if let Some(outcome) = crate::chooser::refuse_key(app, press, at, tx) {
        return Some(outcome);
    }
    if press.is(CLOSE_WINDOW) {
        shell::close_window(app, tx);
        return Some(Outcome::Ran);
    }
    None
}

fn chrome_or_escape(
    app: &mut App,
    input: preview_keys::Input<'_>,
    at: &Situation,
    tx: &mut Tx,
) -> Option<Outcome> {
    if at.within("sidebar")
        && let Some(outcome) = tenxer_sidebar(app, input, tx)
    {
        return Some(outcome);
    }
    if in_tenxer_header(at)
        && let Some(outcome) = tenxer_header(app, input.press, tx)
    {
        return Some(outcome);
    }
    if at.within(crate::shelf::PART)
        && let Some(outcome) = crate::shelf::in_drawer(app, input.press, tx)
    {
        return Some(outcome);
    }
    if input.press.is(ESCAPE_ANY_SHIFT) && at.holds() != Some(Holds::Edit) {
        escape_ladder(app, tx);
        return Some(Outcome::Ran);
    }
    None
}

fn in_tenxer_header(at: &Situation) -> bool {
    if at.in_top_bar()
        || at.within("tabs")
        || ["window-minimize", "window-maximize", "window-close"]
            .iter()
            .any(|key| at.within(key))
    {
        return true;
    }
    if at.in_view() {
        return false;
    }
    at.within(crate::columns::VIEW)
        || at.within(crate::list::VIEW)
        || at.within(crate::icons::VIEW)
        || at.within("head")
        || at.within("surface")
}

fn tenxer_header(app: &mut App, press: &KeyPress, tx: &mut Tx) -> Option<Outcome> {
    let held = press.modifiers();
    if held.intersects(Modifiers::CONTROL_MASK | Modifiers::ALT_MASK | Modifiers::SUPER_MASK) {
        return None;
    }
    // The held Shift, including one that typed a symbol, swallows the key.
    if held.contains(Modifiers::SHIFT_MASK) && !press.is(FOCUS_PREVIOUS) {
        return Some(Outcome::Ran);
    }
    if press.is_any(&[LEFT.alternates(), DOWN.alternates()]) {
        if let Some(view) = shell::view_focus(app) {
            tx.focus(view, true);
        }
        Some(Outcome::Ran)
    } else if press.is(ENTER) || press.is(SPACE) {
        Some(Outcome::Left)
    } else if press.is(MOVE_TO_TRASH.in_map(Map::Default)) {
        Some(Outcome::Ran)
    } else {
        None
    }
}

fn open_sidebar_context_menu(app: &mut App, press: &KeyPress, tx: &mut Tx) -> Option<Outcome> {
    if !press.is(CONTEXT_MENU) {
        return None;
    }
    crate::sidebar::open_focused_context_menu(app, tx).then_some(Outcome::Ran)
}

fn tenxer_sidebar(app: &mut App, input: preview_keys::Input<'_>, tx: &mut Tx) -> Option<Outcome> {
    let press = input.press;
    if let Some(outcome) = open_sidebar_context_menu(app, press, tx) {
        return Some(outcome);
    }
    if press.is(SIDEBAR_FOCUS) {
        return None;
    }
    let held = press.modifiers();
    if held.intersects(Modifiers::CONTROL_MASK | Modifiers::ALT_MASK | Modifiers::SUPER_MASK) {
        return None;
    }
    if held.contains(Modifiers::SHIFT_MASK) && !press.is(FOCUS_PREVIOUS) {
        return Some(Outcome::Ran);
    }
    sidebar_chord_outcome(app, press, tx)
        .or_else(|| sidebar_swallows(input).then_some(Outcome::Ran))
}

fn sidebar_swallows(input: preview_keys::Input<'_>) -> bool {
    let press = input.press;
    press.is(RIGHT)
        || press.is(MOVE_TO_TRASH.in_map(Map::Default))
        || input.event.is_some_and(|event| menu_chord(event).is_some())
}

fn sidebar_chord_outcome(app: &mut App, press: &KeyPress, tx: &mut Tx) -> Option<Outcome> {
    if press.is(LEFT.or_alternates()) || press.is(BACKSPACE) {
        crate::sidebar::restore_focus(app, tx);
        return Some(Outcome::Ran);
    }
    if press.is(ENTER) || press.is(SPACE) {
        return Some(Outcome::Declined);
    }
    if press.is(RIGHT.alternates()) {
        send_plain(tx, Key::Enter);
        return Some(Outcome::Ran);
    }
    sidebar_step_outcome(press, tx)
}

fn sidebar_step_outcome(press: &KeyPress, tx: &mut Tx) -> Option<Outcome> {
    if press.is(DOWN.or_alternates()) {
        return Some(step_or_yield(press, DOWN, Key::Down, tx));
    }
    if press.is(UP.or_alternates()) {
        return Some(step_or_yield(press, UP, Key::Up, tx));
    }
    None
}

fn step_or_yield(press: &KeyPress, arrow: key_catalog::Command, key: Key, tx: &mut Tx) -> Outcome {
    if !press.is(arrow.alternates()) {
        return Outcome::Declined;
    }
    send_plain(tx, key);
    Outcome::Ran
}

fn send_plain(tx: &mut Tx, key: Key) {
    tx.send_key(KeyEvent {
        key,
        mods: Mods::default(),
    });
}

fn listing_or_unbound(
    app: &mut App,
    input: preview_keys::Input<'_>,
    at: &Situation,
    tx: &mut Tx,
) -> Option<Outcome> {
    if (at.within("preview") || app.is_preview_window())
        && let Some(outcome) = preview_keys::in_preview(app, input, at, tx)
    {
        return Some(outcome);
    }
    if app.is_preview_window() {
        return None;
    }
    let press = input.press;
    let mut in_view = at.in_view();
    if routes_typing_to_listing(in_view, at, press)
        && let Some(view) = shell::view_focus(app)
    {
        tx.focus(view, true);
        in_view = true;
    }
    if in_view && let Some(outcome) = listing_keys(app, press, tx) {
        return Some(outcome);
    }
    if !in_view
        && !at.beside_files()
        && let Some(outcome) = chrome_browser_keys(app, press, tx)
    {
        return Some(outcome);
    }
    claims_unbound_command(press).then_some(Outcome::Ran)
}

fn chrome_browser_keys(app: &mut App, press: &KeyPress, tx: &mut Tx) -> Option<Outcome> {
    if press.binding().is_none_or(|binding| binding.is_typed()) {
        return None;
    }
    let id = if press.is(HIDDEN_FILES) {
        "hidden"
    } else if press.is(HISTORY_BACK) {
        "history-back"
    } else if press.is(HISTORY_FORWARD) {
        "history-forward"
    } else {
        return None;
    };
    Some(commands::run(app, id, On::Focus, tx))
}

fn routes_typing_to_listing(in_view: bool, at: &Situation, press: &KeyPress) -> bool {
    !in_view && !at.beside_files() && filter::is_typing_key(press)
}

fn escape_ladder(app: &mut App, tx: &mut Tx) {
    if crate::peek::close(app) {
        return;
    }
    let dismissed = if filter::search_active(app) {
        escape_in_search(app, tx)
    } else {
        escape_in_listing(app, tx)
    };
    if !dismissed {
        crate::chooser::tenxer::cancel_on_escape(app, tx);
    }
}

fn escape_in_search(app: &mut App, tx: &mut Tx) -> bool {
    end_active_range(app)
        || find::dismiss_highlight(app)
        || preview::dismiss_escape(app, tx)
        || filter::dismiss_search_only(app, tx)
}

fn escape_in_listing(app: &mut App, tx: &mut Tx) -> bool {
    end_results_range(app)
        || filter::dismiss_filter_only(app, tx)
        || find::dismiss_highlight(app)
        || end_active_range(app)
        || preview::dismiss_escape(app, tx)
        || clear_selection(app)
}

fn clear_selection(app: &App) -> bool {
    !crate::chooser::tenxer::keeps_load_cursor(app) && app.browser.clear_active_selection()
}

fn end_results_range(app: &App) -> bool {
    filter::results_shown(app) && end_active_range(app)
}

pub(super) fn listing_keys(app: &mut App, press: &KeyPress, tx: &mut Tx) -> Option<Outcome> {
    if press.is(PREVIEW) {
        preview_at_cursor(app, tx);
        return Some(Outcome::Ran);
    }
    let outcome = preview_keys::scroll(app, press, tx)
        .or_else(|| preview_keys::media_step(app, press, tx))
        .or_else(|| verbs::prompt_keys(app, press, tx))
        .or_else(|| file_keys(app, press, tx))
        .or_else(|| verbs::file_verbs(app, press, tx))
        .or_else(|| alt_navigation(app, press, tx))
        .or_else(|| thumbnail_keys(app, press, tx));
    if outcome.is_some() {
        return outcome;
    }
    if shows(app, "icons") {
        icons_keys(app, press, tx)
    } else {
        rows_keys(app, press, tx)
    }
}

fn file_keys(app: &mut App, press: &KeyPress, tx: &mut Tx) -> Option<Outcome> {
    if press.is(HIDDEN_FILES) {
        return Some(commands::run(app, "hidden", On::Focus, tx));
    }
    if press.is(BOOKMARK_SET) {
        arm_default_chord(app, ChordKind::BookmarkSet);
    } else if press.is(BOOKMARK_GO) {
        bookmarks::arm_go(app);
    } else if press.is(SORT_BY) {
        arm_default_chord(app, ChordKind::Sort);
    } else if press.is(ACTIONS) {
        chords::arm_actions(app, false);
    } else if press.is(COPY_AS) {
        arm_default_chord(app, ChordKind::Copy);
    } else if arms_tab_chord(app, press) {
        arm_default_chord(app, ChordKind::Tabs);
    } else if arms_shelf_chord(app, press) {
        crate::shelf::arm(app, tx);
    } else {
        return None;
    }
    Some(Outcome::Ran)
}

/// `b` arms the shelf chord outside a chooser, which has no shelf.
fn arms_shelf_chord(app: &App, press: &KeyPress) -> bool {
    press.is(SHELF) && !app.chooser.is_active()
}

/// `t` arms the tab chord outside a chooser, which has no tabs (`tenxer_file_keys`).
fn arms_tab_chord(app: &App, press: &KeyPress) -> bool {
    press.is(TAB_CHORD) && !app.chooser.is_active()
}

fn alt_navigation(app: &mut App, press: &KeyPress, tx: &mut Tx) -> Option<Outcome> {
    if press.is(HISTORY_BACK) {
        Some(commands::run(app, "history-back", On::Focus, tx))
    } else if press.is(HISTORY_FORWARD) {
        Some(commands::run(app, "history-forward", On::Focus, tx))
    } else if press.is(PARENT_FOLDER) {
        Some(commands::run(app, "parent-folder", On::Focus, tx))
    } else {
        None
    }
}

fn thumbnail_keys(app: &mut App, press: &KeyPress, tx: &mut Tx) -> Option<Outcome> {
    let command = if press.is(THUMBNAILS_LARGER) {
        "thumbnails-larger"
    } else if press.is(THUMBNAILS_SMALLER) {
        "thumbnails-smaller"
    } else {
        return None;
    };
    Some(commands::run(app, command, On::Focus, tx))
}

fn icons_keys(app: &mut App, press: &KeyPress, tx: &mut Tx) -> Option<Outcome> {
    if press.is(BACKSPACE) {
        return Some(commands::run(app, "navigate-up", On::Focus, tx));
    }
    if press.is(GO) {
        arm_default_chord(app, ChordKind::Go);
        return Some(Outcome::Ran);
    }
    run_collection(app, press, true, tx)
}

fn rows_keys(app: &mut App, press: &KeyPress, tx: &mut Tx) -> Option<Outcome> {
    if let Some(outcome) = rows_navigation_keys(app, press, tx) {
        return Some(outcome);
    }
    if press.is(GO) {
        arm_default_chord(app, ChordKind::Go);
        return Some(Outcome::Ran);
    }
    run_collection(app, press, false, tx)
}

fn rows_navigation_keys(app: &mut App, press: &KeyPress, tx: &mut Tx) -> Option<Outcome> {
    let left = press.is(LEFT.or_alternates());
    if left && filter::dismiss_search_only(app, tx) {
        return Some(Outcome::Ran);
    }
    if left || press.is(BACKSPACE) {
        return Some(commands::run(app, "navigate-up", On::Focus, tx));
    }
    if press.is(RIGHT.or_alternates()) {
        enter_or_open_folder(app, tx);
        return Some(Outcome::Ran);
    }
    if enter_open_column_folder(app, press) {
        return Some(Outcome::Ran);
    }
    None
}

fn enters_open_column_key(app: &App, press: &KeyPress) -> bool {
    let enter = press.is(ENTER) && !app.chooser.is_save();
    enter || press.is(OPEN)
}

/// Enters an already-open child column through `Browser::activate_focused` so
/// 10xer gets a provisional load cursor rather than the view's committed `select_only`.
fn enter_open_column_folder(app: &App, press: &KeyPress) -> bool {
    if !enters_open_column_key(app, press)
        || !shows(app, "columns")
        || filter::targets::selected(app).is_some()
    {
        return false;
    }
    let Some((depth, _, entry)) = app.browser.focused_item() else {
        return false;
    };
    if !entry.is_directory() || !app.browser.is_open_child(depth, &entry.location) {
        return false;
    }
    end_active_range(app);
    app.browser.activate_focused();
    true
}

fn cursor_for_preview(app: &App) -> Option<(usize, FileEntry)> {
    let depth = super::focused_listing_depth(app)?;
    if filter::targets::selected_with_depth(app).is_some_and(|(_, hits_depth)| hits_depth == depth)
    {
        return filter::targets::under_cursor(app);
    }
    app.browser.cursor_entry(depth).map(|entry| (depth, entry))
}

fn preview_at_cursor(app: &mut App, tx: &mut Tx) {
    shell::publish(app);
    if let Some((depth, entry)) = cursor_for_preview(app) {
        if crate::remote_status::refuse(app, Some(depth), &[]) {
            return;
        }
        if !entry.is_directory() {
            if !preview::toggle_file_without_focus(app, entry, Some(depth), tx) {
                app.tenxer.flash.show(tr("Nothing to preview"), tx);
            }
            return;
        }
        if shows(app, "columns") {
            app.browser.show_child(depth, entry.location);
            shell::settle(app, tx);
            return;
        }
    }
    if !shows(app, "columns") {
        let _ = crate::peek::toggle_at_cursor(app);
    }
}

fn enter_or_open_folder(app: &mut App, tx: &mut Tx) {
    shell::publish(app);
    let search = filter::targets::selected(app).is_some();
    let (depth, entry) = if search {
        match filter::targets::under_cursor(app) {
            Some((depth, entry)) => (Some(depth), Some(entry)),
            None => (app.browser.active_depth(), None),
        }
    } else {
        (app.browser.active_depth(), app.browser.focused_entry())
    };
    if entry.is_some() && crate::remote_status::refuse(app, depth, &[]) {
        return;
    }
    if let Some(dir) = entry.as_ref().filter(|entry| entry.is_directory()) {
        end_active_range(app);
        if search {
            app.browser.navigate(dir.location.clone());
        } else if shows(app, "columns") {
            app.browser.activate_focused();
        } else {
            app.browser.activate_focused_in_place();
        }
        return;
    }
    match preview::preview_target(entry) {
        Some(target) => preview::show_entry(app, target, app.browser.active_depth(), tx),
        None => app.tenxer.flash.show(tr("Nothing to preview"), tx),
    }
}

fn run_collection(app: &mut App, press: &KeyPress, icons: bool, tx: &mut Tx) -> Option<Outcome> {
    if swallowed_on_hits(app, press) {
        return Some(Outcome::Ran);
    }
    let command = non_native_step(press, icons)
        .map(|dir| Nav::Cursor(Target::Step(dir)))
        .or_else(|| mapped_collection_command(app, press))?;
    run_collection_command(app, command, tx).then_some(Outcome::Ran)
}

fn non_native_step(press: &KeyPress, icons: bool) -> Option<Direction> {
    if !press.used_fallback() && !press.aliased() {
        return None;
    }
    step_direction(press, icons)
}

const SWALLOWED_COMMANDS_ON_HITS: [key_catalog::Command; 6] = [
    FIRST_ITEM,
    PAGE_UP,
    PAGE_DOWN,
    HALF_PAGE_UP,
    HALF_PAGE_DOWN,
    INVERT_SELECTION,
];

const SWALLOWED_KEYS_ON_HITS: [key_catalog::Binding; 3] = [END_KEY, PAGE_UP_KEY, PAGE_DOWN_KEY];

fn swallowed_on_hits(app: &App, press: &KeyPress) -> bool {
    filter::search_active(app)
        && (press.is_any(&SWALLOWED_COMMANDS_ON_HITS) || press.is_any(&SWALLOWED_KEYS_ON_HITS))
}

fn mapped_collection_command(app: &App, press: &KeyPress) -> Option<Nav> {
    if press.is(SELECT_ALL) {
        return filter::targets::selected(app)
            .is_none()
            .then_some(Nav::SelectAll);
    }
    const MAPPED: [(key_catalog::Command, Nav); 12] = [
        (VISUAL_SELECT, Nav::Range(RangeKind::Select)),
        (VISUAL_UNSET, Nav::Range(RangeKind::Unset)),
        (FIRST_ITEM, Nav::Cursor(Target::First)),
        (FIRST_ITEM_UP, Nav::Cursor(Target::First)),
        (LAST_ITEM, Nav::Cursor(Target::Last)),
        (LAST_ITEM_DOWN, Nav::Cursor(Target::Last)),
        (PAGE_UP, Nav::Cursor(Target::Page(Vertical::Up))),
        (PAGE_DOWN, Nav::Cursor(Target::Page(Vertical::Down))),
        (HALF_PAGE_UP, Nav::Cursor(Target::HalfPage(Vertical::Up))),
        (
            HALF_PAGE_DOWN,
            Nav::Cursor(Target::HalfPage(Vertical::Down)),
        ),
        (INVERT_SELECTION, Nav::Invert),
        (OPEN, Nav::Activate),
    ];
    MAPPED
        .into_iter()
        .find(|(command, _)| press.is(*command))
        .map(|(_, nav)| nav)
}

fn step_direction(press: &KeyPress, icons: bool) -> Option<Direction> {
    if press.is(DOWN.or_alternates()) {
        Some(Direction::Down)
    } else if press.is(UP.or_alternates()) {
        Some(Direction::Up)
    } else if icons && press.is(LEFT.or_alternates()) {
        Some(Direction::Left)
    } else if icons && press.is(RIGHT.or_alternates()) {
        Some(Direction::Right)
    } else {
        None
    }
}

fn claims_unbound_command(press: &KeyPress) -> bool {
    press.is(TAB_NEW)
        || [
            DUPLICATE,
            FILTER,
            SIDEBAR,
            RENAME,
            ARROW_SCOPE,
            JUMP_TO_FOLDER,
        ]
        .into_iter()
        .any(|command| {
            press.is(command.in_map(Map::Default)) && !press.is(command.in_map(Map::Tenxer))
        })
}

#[cfg(test)]
mod tests;
