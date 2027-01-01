// SPDX-License-Identifier: MIT

use rune::{KeyEvent, Tx};
use strata_components::contract::EntryId;
use strata_components::preview_drawer::HostedPreview;
use strata_core::model::FileEntry;
use strata_desktop::keys::{
    Active, Binding, Key as DesktopKey, KeyPress, Map, Matcher, Modifiers,
    bindings::{
        DOWN, ENTER, ESCAPE, ESCAPE_ANY_SHIFT, EXTRACT_PICKED, FIND_IN_PREVIEW, FIRST_ITEM,
        FOCUS_PREVIOUS, LAST_ITEM, LEFT, PDF_ZOOM_RESET, PREVIEW, RIGHT, SPACE, UP,
    },
};

use super::{ContentFocus, archive, session, viewer::Viewer, window};
use crate::{
    App,
    commands::{Action, Call, Keys, On, Outcome, Reads, Situation, Stage},
    filter, shell,
};

const DIVIDER_KEY: Binding = Binding::plain(DesktopKey::F8);
const PREVIEW_IGNORED: Modifiers = Modifiers::SHIFT_MASK.union(Modifiers::SUPER_MASK);
/// What 10xer's Shift+Tab out of the preview ignores (`leave_or_close_preview`).
const RETURN_IGNORED: Modifiers = Modifiers::CONTROL_MASK
    .union(Modifiers::ALT_MASK)
    .union(Modifiers::SUPER_MASK);
/// 10xer's Shift+Tab: the keys go back to the listing, the drawer stays.
pub(super) const TENXER_RETURN: Matcher = FOCUS_PREVIOUS.ignoring(RETURN_IGNORED);

/// The key map's zoom reset on a focused picture or PDF, read ahead of the window's text size.
const ZOOM_RESET: Action<App> = Action::new("preview-zoom-reset", reset_zoom)
    .command(PDF_ZOOM_RESET)
    .keys(&[Keys::at(
        Stage::ZoomShortcut,
        &[PDF_ZOOM_RESET.ignoring(Modifiers::empty())],
    )
    .when(in_zoomable)]);

fn in_zoomable(app: &App, at: &Situation) -> bool {
    app.preview
        .viewer
        .zoom_key()
        .is_some_and(|key| at.within(key))
}

fn reset_zoom(app: &mut App, _: &Call<'_>, tx: &mut Tx) -> Outcome {
    if !app.preview.viewer.reset_zoom(tx) {
        return Outcome::Declined;
    }
    Outcome::Ran
}

pub(super) const COMMANDS: &[Action<App>] = &[
    ZOOM_RESET,
    super::transport::PLAY_PAUSE,
    super::transport::SEEK_BACK,
    super::transport::SEEK_FORWARD,
    super::transport::VOLUME_UP,
    super::transport::VOLUME_DOWN,
    super::transport::MUTE,
    super::transport::PREVIOUS,
    super::transport::NEXT,
    Action::new("preview-panel", toggle_panel),
    Action::new("preview-window-find", open_standalone_find)
        .command(FIND_IN_PREVIEW)
        .keys(&[
            Keys::at(
                Stage::DirectCommands,
                &[FIND_IN_PREVIEW.in_map(Map::Default)],
            )
            .when(can_open_standalone_find),
            Keys::at(
                Stage::DirectCommands,
                &[FIND_IN_PREVIEW.in_map(Map::Tenxer)],
            )
            .when(can_open_standalone_tenxer_find),
        ]),
    Action::new("preview-close", close_from_preview)
        .command(PREVIEW)
        .keys(&[
            Keys::at(Stage::DirectCommands, &[PREVIEW.in_map(Map::Tenxer)])
                .when(in_tenxer_preview_outside_find),
            Keys::at(Stage::DirectCommands, &[PREVIEW.in_map(Map::Tenxer)])
                .when(in_standalone_tenxer_close),
            Keys::at(
                Stage::FilterAndLocationCommands,
                &[PREVIEW.in_map(Map::Default)],
            )
            .when(on_preview_grip),
            Keys::at(
                Stage::FilterAndLocationCommands,
                &[PREVIEW.in_map(Map::Default)],
            )
            .when(on_archive_tree),
            Keys::at(Stage::ItemNavigation, &[PREVIEW.in_map(Map::Default)])
                .when(in_standalone_default_close),
        ]),
    Action::new("preview", space_preview)
        .command(PREVIEW)
        .keys(&[
            Keys::at(
                Stage::FilterAndLocationCommands,
                &[PREVIEW.in_map(Map::Default).ignoring(PREVIEW_IGNORED)],
            )
            .when(on_filtered_result),
            Keys::at(
                Stage::ItemNavigation,
                &[PREVIEW.in_map(Map::Default).ignoring(PREVIEW_IGNORED)],
            )
            .when(in_listing_for_preview),
        ]),
    // Read at the password field's last stage, so the field hands it over too.
    Action::new("preview-tenxer-return", return_to_files)
        .command(FOCUS_PREVIOUS)
        .keys(&[Keys::at(Stage::PreviewPasswordEscape, &[TENXER_RETURN]).when(in_tenxer_preview)]),
    Action::new("preview-password-escape", close_from_preview)
        .command(ESCAPE)
        .keys(
            &[Keys::at(Stage::PreviewPasswordEscape, &[ESCAPE_ANY_SHIFT])
                .when(password_prompt_focused)],
        ),
    Action::new("preview-open-archive", open_archive_in_columns).keys(&[
        Keys {
            stage: Stage::PreviewNavigation,
            reads: Reads::Press(opens_archive_key),
            when: opens_archive_in_columns_panel,
        },
        Keys {
            stage: Stage::PreviewNavigation,
            reads: Reads::Press(opens_archive_right_key),
            when: opens_archive_in_columns_window,
        },
        Keys {
            stage: Stage::PreviewNavigation,
            reads: Reads::Press(opens_archive_enter_key),
            when: opens_archive_on_enter_in_columns,
        },
    ]),
    Action::new("preview-enter", enter_preview)
        .command(RIGHT)
        .keys(&[Keys::at(
            Stage::PreviewNavigation,
            &[RIGHT.ignoring(Modifiers::empty())],
        )
        .when(can_enter_preview)]),
    Action::new("preview-leave", leave_preview)
        .command(LEFT)
        .keys(&[Keys::at(
            Stage::PreviewNavigation,
            &[LEFT.ignoring(Modifiers::empty())],
        )
        .when(in_preview_body_outside_find)]),
    Action::new("preview-extract-picked", extract_picked)
        .command(EXTRACT_PICKED)
        .keys(&[Keys::at(
            Stage::PreviewNavigation,
            &[EXTRACT_PICKED.ignoring(Modifiers::empty())],
        )
        .when(super::in_archive_tree)]),
    Action::new("preview-archive-first", archive_first)
        .command(FIRST_ITEM)
        .keys(&[Keys::at(
            Stage::PreviewNavigation,
            &[FIRST_ITEM.ignoring(Modifiers::empty())],
        )
        .when(super::in_archive_tree)]),
    Action::new("preview-archive-last", archive_last)
        .command(LAST_ITEM)
        .keys(&[Keys::at(
            Stage::PreviewNavigation,
            &[LAST_ITEM.ignoring(Modifiers::empty())],
        )
        .when(super::in_archive_tree)]),
    Action::new("preview-message-open-focus", focus_message_open).keys(&[Keys {
        stage: Stage::PreviewNavigation,
        reads: Reads::Press(focuses_message_open_key),
        when: super::in_message_body,
    }]),
    Action::new("preview-message-open-trap", trap_message_open).keys(&[Keys {
        stage: Stage::PreviewNavigation,
        reads: Reads::Press(traps_message_open_key),
        when: super::is_message_open_focused,
    }]),
    Action::new("preview-divider", focus_divider).keys(&[Keys {
        stage: Stage::FocusNavigation,
        reads: Reads::Press(|press| press.is(DIVIDER_KEY)),
        when: divider_focusable,
    }]),
];

fn on_filtered_result(app: &App, at: &Situation) -> bool {
    !shell::preferences(app).tenxer_mode && at.in_view() && filter::targets::showing_results(app)
}

fn password_prompt_focused(app: &App, _: &Situation) -> bool {
    app.preview.enabled && app.preview.viewer.is_prompt_focused()
}

fn opens_archive_key(press: &KeyPress) -> bool {
    press.is(RIGHT) || press.is(SPACE)
}

fn opens_archive_right_key(press: &KeyPress) -> bool {
    press.is(RIGHT)
}

fn opens_archive_enter_key(press: &KeyPress) -> bool {
    press.is(ENTER)
}

fn focuses_message_open_key(press: &KeyPress) -> bool {
    press.is(DOWN) || press.is(RIGHT)
}

fn traps_message_open_key(press: &KeyPress) -> bool {
    press.is(UP) || press.is(DOWN) || press.is(RIGHT)
}

fn opens_archive_in_columns(app: &App, at: &Situation) -> bool {
    at.in_view()
        && !shell::preferences(app).tenxer_mode
        && session::browsing_columns(app)
        && !filter::search_active(app)
        && app
            .browser
            .focused_entry()
            .is_some_and(|entry| archive::is_previewable_archive(&entry))
}

fn opens_archive_in_columns_panel(app: &App, at: &Situation) -> bool {
    !window::uses_window(app) && opens_archive_in_columns(app, at)
}

fn opens_archive_in_columns_window(app: &App, at: &Situation) -> bool {
    window::uses_window(app) && opens_archive_in_columns(app, at)
}

fn opens_archive_on_enter_in_columns(app: &App, at: &Situation) -> bool {
    !app.browser.is_chooser_mode() && opens_archive_in_columns(app, at)
}

fn can_open_standalone_find(app: &App, at: &Situation) -> bool {
    app.is_preview_window()
        && !shell::preferences(app).tenxer_mode
        && super::is_searchable(app)
        && !at.text()
}

fn can_open_standalone_tenxer_find(app: &App, at: &Situation) -> bool {
    app.is_preview_window()
        && shell::preferences(app).tenxer_mode
        && super::is_searchable(app)
        && !at.text()
}

fn open_standalone_find(app: &mut App, _: &Call<'_>, tx: &mut Tx) -> Outcome {
    app.preview.drawer.open_find_bar(tx);
    let query = app.preview.drawer.find_query().to_owned();
    if !query.is_empty() {
        app.preview.viewer.find(&query);
        tx.wake_after(std::time::Duration::ZERO);
    }
    Outcome::Ran
}

fn in_preview_outside_find(app: &App, at: &Situation) -> bool {
    let in_drawer = at.within("preview") || app.preview.viewer.owns_plugin_focus(at.focused());
    app.preview.enabled
        && in_drawer
        && !app.preview.drawer.is_find_focused()
        && !app.preview.viewer.is_prompt_focused()
        && !app.preview.viewer.is_page_input_focused()
        && !app.preview.viewer.is_plugin_text_focused()
}

fn in_tenxer_preview(app: &App, at: &Situation) -> bool {
    let in_drawer = at.within("preview")
        || app.preview.viewer.is_prompt_focused()
        || app.preview.viewer.owns_plugin_focus(at.focused());
    shell::preferences(app).tenxer_mode && app.preview.enabled && in_drawer
}

/// `return_from_preview`: the listing takes the keys, the drawer stays open.
fn return_to_files(app: &mut App, _: &Call<'_>, tx: &mut Tx) -> Outcome {
    super::return_to_files(app);
    tx.wake_after(std::time::Duration::ZERO);
    Outcome::Ran
}

fn in_tenxer_preview_outside_find(app: &App, at: &Situation) -> bool {
    shell::preferences(app).tenxer_mode && in_preview_outside_find(app, at)
}

fn in_standalone_tenxer_close(app: &App, at: &Situation) -> bool {
    app.is_preview_window() && shell::preferences(app).tenxer_mode && !at.text()
}

fn in_standalone_default_close(app: &App, at: &Situation) -> bool {
    app.is_preview_window()
        && !shell::preferences(app).tenxer_mode
        && !at.text()
        && !matches!(app.preview.viewer, Viewer::Media(_) | Viewer::Route(_))
        && !super::is_control_focus(at)
}

fn on_preview_grip(app: &App, at: &Situation) -> bool {
    app.preview.enabled && at.within("preview-grip")
}

fn on_archive_tree(app: &App, at: &Situation) -> bool {
    app.preview.enabled
        && at.focused() == Some(archive::ARCHIVE_KEY)
        && !shell::preferences(app).tenxer_mode
}

fn in_preview_body_outside_find(app: &App, at: &Situation) -> bool {
    in_preview_outside_find(app, at)
        && !at.within("preview-grip")
        && app.preview.viewer.leaves_on_left()
}

fn in_listing_for_preview(_: &App, at: &Situation) -> bool {
    at.in_view()
}

pub(super) fn media_keys_reach(app: &App, at: &Situation) -> bool {
    if app.is_preview_window() {
        return !at.text();
    }
    if window::uses_window(app) {
        return window::is_transport_for(shell::window_id(app))
            && !at.text()
            && !at.within("sidebar")
            && !at.in_top_bar();
    }
    let showing = app.preview.drawer.is_open() && !app.preview.drawer.is_suspended();
    showing && !at.text() && !at.within("sidebar") && !at.in_top_bar()
}

fn can_enter_preview(app: &App, at: &Situation) -> bool {
    if !at.in_view() || session::browsing_icons(app) {
        return false;
    }
    if window::uses_window(app) {
        if !window::is_open_for(shell::window_id(app)) {
            return false;
        }
        let (_, entry) = session::selected_entry(app);
        return entry.is_some_and(|entry| !entry.is_directory());
    }
    if !app.preview.drawer.is_open() || app.preview.drawer.is_suspended() {
        return false;
    }
    if app.preview.viewer.is_empty() && !app.preview.loader.is_active() {
        return false;
    }
    let (_, entry) = session::selected_entry(app);
    entry.is_some_and(|entry| !entry.is_directory())
}

fn divider_focusable(app: &App, _: &Situation) -> bool {
    !app.is_preview_window()
        && app.preview.drawer.is_open()
        && !app.preview.drawer.is_suspended()
        && (!app.preview.viewer.is_empty() || app.preview.reserves_empty_preview(app))
}

fn toggle_panel(app: &mut App, _: &Call<'_>, tx: &mut Tx) -> Outcome {
    shell::publish(app);
    let (depth, entry) = session::selected_entry(app);
    let target = if crate::remote_status::out_of_reach(app, depth, &[]) {
        None
    } else {
        super::preview_target(entry)
    };
    session::toggle_panel(app, target, depth, tx);
    Outcome::Ran
}

fn close_from_preview(app: &mut App, _: &Call<'_>, tx: &mut Tx) -> Outcome {
    if app.is_preview_window() {
        window::close_self(app, true, tx);
        return Outcome::Ran;
    }
    session::close(app, tx);
    if let Some(view) = shell::view_focus(app) {
        tx.focus(view, true);
    }
    Outcome::Ran
}

fn space_preview(app: &mut App, call: &Call<'_>, tx: &mut Tx) -> Outcome {
    if let On::Row((depth, id)) = call.on {
        return preview_context_row(app, depth, id, tx);
    }
    if let Some(press) = call.press
        && is_plain_letter_with_type_to_search(app, press)
    {
        return Outcome::Declined;
    }
    let plain_space = call
        .press
        .is_none_or(|press| press.is(PREVIEW.in_map(Map::Default)));
    shell::publish(app);
    if filter::targets::showing_results(app) {
        return toggle_filtered_from_space(app, plain_space, tx);
    }
    toggle_focused_from_space(app, plain_space, tx);
    Outcome::Ran
}

fn close_active_preview(app: &mut App, tx: &mut Tx) {
    if window::uses_window(app) {
        window::close_for_browser(shell::window_id(app));
    } else {
        session::close(app, tx);
    }
}

fn toggle_filtered_from_space(app: &mut App, plain_space: bool, tx: &mut Tx) -> Outcome {
    let Some(target) = filter::targets::focused_or_selected(app) else {
        if super::is_open(app) {
            close_active_preview(app, tx);
        }
        return Outcome::Ran;
    };
    preview_or_enter_filtered(app, target, plain_space, tx)
}

fn toggle_focused_from_space(app: &mut App, plain_space: bool, tx: &mut Tx) {
    let Some((depth, pos, entry)) = app.browser.focused_item() else {
        if super::is_open(app) {
            close_active_preview(app, tx);
        }
        return;
    };
    if entry.is_directory() {
        if plain_space {
            enter_folder_from_space(app, depth, pos, tx);
        } else if super::is_open(app) {
            close_active_preview(app, tx);
        }
        return;
    }
    toggle_file_from_space(app, (depth, entry), plain_space, tx);
}

fn toggle_file_from_space(
    app: &mut App,
    (depth, entry): (usize, FileEntry),
    plain_space: bool,
    tx: &mut Tx,
) {
    if !super::is_open(app) && crate::remote_status::refuse(app, Some(depth), &[]) {
        return;
    }
    if !window::uses_window(app) && plain_space && !app.preview.enabled {
        app.preview.loader.focus_archive_on_ready = true;
    }
    session::toggle(app, Some(entry), Some(depth), tx);
}

fn preview_context_row(app: &mut App, depth: usize, id: EntryId, tx: &mut Tx) -> Outcome {
    shell::publish(app);
    if crate::remote_status::refuse(app, Some(depth), &[]) {
        return Outcome::Ran;
    }
    // Quick preview takes the slot back from the shelf in Panel mode; Window mode uses its own window.
    if !window::uses_window(app) {
        session::uncover(app, tx);
    }
    if let Some(entry) = filter::targets::at(app, depth, id) {
        app.browser.request_preview(entry);
    } else if let Some(view) = shell::shown_view(app)
        && let Some(position) = (view.rows.position)(app, (depth, id))
    {
        app.browser.preview(depth, position);
    }
    shell::settle(app, tx);
    Outcome::Ran
}

pub(crate) fn is_plain_letter_with_type_to_search(app: &App, press: &KeyPress) -> bool {
    shell::live_keys(app).type_to_search_active()
        && press
            .text()
            .is_some_and(|ch| !ch.is_whitespace() && !ch.is_control())
}

fn preview_or_enter_filtered(
    app: &mut App,
    (depth, entry): (usize, FileEntry),
    plain_space: bool,
    tx: &mut Tx,
) -> Outcome {
    if entry.is_directory() {
        if plain_space {
            if crate::remote_status::refuse(app, Some(depth), &[]) {
                return Outcome::Ran;
            }
            app.browser.navigate(entry.location);
            shell::settle(app, tx);
        } else if super::is_open(app) {
            close_active_preview(app, tx);
        }
    } else {
        toggle_file_from_space(app, (depth, entry), plain_space, tx);
    }
    Outcome::Ran
}

fn enter_folder_from_space(app: &mut App, depth: usize, position: usize, tx: &mut Tx) {
    if session::browsing_columns(app) {
        let _ = (depth, position);
        app.browser.activate_focused();
    } else {
        app.browser.activate_focused_in_place();
    }
    shell::settle(app, tx);
}

fn open_archive_in_columns(app: &mut App, call: &Call<'_>, tx: &mut Tx) -> Outcome {
    if let Some(press) = call.press
        && is_plain_letter_with_type_to_search(app, press)
    {
        return Outcome::Declined;
    }
    shell::publish(app);
    let Some((depth, _, entry)) = app.browser.focused_item() else {
        return Outcome::Declined;
    };
    if crate::remote_status::refuse(app, Some(depth), &[]) {
        return Outcome::Ran;
    }
    enter_entry(app, entry, Some(depth), tx);
    Outcome::Ran
}

pub(super) fn enter_entry(app: &mut App, entry: FileEntry, depth: Option<usize>, tx: &mut Tx) {
    if window::uses_window(app) {
        let target = window::classify_entry(Some(entry), depth);
        window::open_or_update(app, target, true, tx);
        return;
    }
    // Entering a file shows it whatever the slot held: the shelf's drawer gives the slot up.
    let _ = session::uncover(app, tx);
    app.preview.loader.focus_archive_on_ready = true;
    session::show(app, entry, depth, tx);
    let _ = focus_loaded_or_pending(app, tx);
}

pub(super) fn focus_loaded_or_pending(app: &mut App, tx: &mut Tx) -> bool {
    if app.preview.viewer.focus_into(tx) {
        super::arm_focus_handoff(app, tx);
        return true;
    }
    if app.preview.viewer.can_focus() {
        if app.preview.drawer.is_suspended() {
            app.preview.drawer.focus_content_when_shown(tx);
        } else {
            app.preview.drawer.focus_content();
        }
        super::arm_focus_handoff(app, tx);
        return true;
    }
    if app.preview.viewer.needs_body_focus_owner() {
        app.preview.content_focus = ContentFocus::Pending;
        app.preview.drawer.focus_content_when_shown(tx);
        super::arm_focus_handoff(app, tx);
        return true;
    }
    if let Some(request_id) = app.preview.loader.current_request {
        app.preview.loader.focus_archive_request = Some(request_id);
        app.preview.drawer.focus_content_when_shown(tx);
        super::arm_focus_handoff(app, tx);
        return true;
    }
    if app.preview.loader.defer_on_resume {
        app.preview.drawer.focus_content_when_shown(tx);
        super::arm_focus_handoff(app, tx);
        return true;
    }
    false
}

fn enter_preview(app: &mut App, call: &Call<'_>, tx: &mut Tx) -> Outcome {
    if let Some(press) = call.press
        && is_plain_letter_with_type_to_search(app, press)
    {
        return Outcome::Declined;
    }
    if window::uses_window(app) {
        return if window::focus_for_browser(app, tx) {
            Outcome::Ran
        } else {
            Outcome::Declined
        };
    }
    if focus_loaded_or_pending(app, tx) {
        Outcome::Ran
    } else {
        Outcome::Declined
    }
}

fn focus_divider(app: &mut App, _: &Call<'_>, tx: &mut Tx) -> Outcome {
    super::clear_focus_handoff(app);
    app.preview.drawer.focus_divider();
    tx.wake_after(std::time::Duration::ZERO);
    Outcome::Ran
}

fn leave_preview(app: &mut App, call: &Call<'_>, tx: &mut Tx) -> Outcome {
    if let Some(press) = call.press
        && is_plain_letter_with_type_to_search(app, press)
    {
        return Outcome::Declined;
    }
    super::return_to_files(app);
    tx.wake_after(std::time::Duration::ZERO);
    Outcome::Ran
}

fn extract_picked(app: &mut App, _: &Call<'_>, _: &mut Tx) -> Outcome {
    crate::archive::members::extract_to(app);
    Outcome::Ran
}

fn archive_first(app: &mut App, _: &Call<'_>, tx: &mut Tx) -> Outcome {
    let _ = super::select_archive_edge(app, false, tx);
    Outcome::Ran
}

fn archive_last(app: &mut App, _: &Call<'_>, tx: &mut Tx) -> Outcome {
    let _ = super::select_archive_edge(app, true, tx);
    Outcome::Ran
}

fn focus_message_open(app: &mut App, call: &Call<'_>, tx: &mut Tx) -> Outcome {
    if let Some(press) = call.press
        && is_plain_letter_with_type_to_search(app, press)
    {
        return Outcome::Declined;
    }
    if super::focus_message_open(app, tx) {
        Outcome::Ran
    } else {
        Outcome::Declined
    }
}

fn trap_message_open(app: &mut App, call: &Call<'_>, _: &mut Tx) -> Outcome {
    if let Some(press) = call.press
        && is_plain_letter_with_type_to_search(app, press)
    {
        return Outcome::Declined;
    }
    Outcome::Ran
}

pub(super) fn find_keys_for(tenxer: bool, text_focused: bool) -> fn(&KeyEvent) -> bool {
    if tenxer && text_focused {
        tenxer_find_key_in_text
    } else {
        find_keys_in(tenxer)
    }
}

pub(super) fn find_keys_in(tenxer: bool) -> fn(&KeyEvent) -> bool {
    match tenxer {
        false => default_find_key,
        true => tenxer_find_key,
    }
}

fn default_find_key(ev: &KeyEvent) -> bool {
    crate::commands::read_pressed_logically(ev).is(FIND_IN_PREVIEW.in_map(Map::Default))
}

fn tenxer_find_key(ev: &KeyEvent) -> bool {
    crate::commands::read_pressed_logically(ev).is(FIND_IN_PREVIEW.in_map(Map::Tenxer))
}

fn tenxer_find_key_in_text(ev: &KeyEvent) -> bool {
    (ev.mods.ctrl || ev.mods.cmd || ev.mods.alt) && tenxer_find_key(ev)
}
