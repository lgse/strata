// SPDX-License-Identifier: MIT

use std::time::Duration;

use rune::{Key, KeyEvent, Tx};
use strata_desktop::keys::{Command, KeyPress, Match, Modifiers, bindings::*};

use super::{ChordKind, arm_default_chord, go, keys};
use crate::{
    App,
    commands::{self, On, Outcome, Situation},
    preview::{self, DocumentScroll},
};

/// Window-level commands that stay in the preview without moving focus to the listing.
const PASSES_THROUGH_PREVIEW: &[Command] = &[
    REFERENCE,
    REFRESH,
    SEARCH,
    JUMP_TO_FOLDER,
    ARROW_SCOPE,
    LOCATION,
    SETTINGS,
    SIDEBAR,
    VIEW_COLUMNS,
    VIEW_ICONS,
    VIEW_LIST,
    TEXT_LARGER,
    TEXT_SMALLER,
    TEXT_RESET,
    SIDEBAR_FOCUS,
    TENXER_MODE,
    OPEN_SHELF,
    UNDO,
    REDO,
    MEDIA_PLAY_PAUSE,
    MEDIA_SEEK_BACK,
    MEDIA_SEEK_FORWARD,
    MEDIA_VOLUME_UP,
    MEDIA_VOLUME_DOWN,
    MEDIA_MUTE,
    MEDIA_PREVIOUS,
    MEDIA_NEXT,
];

/// Listing commands handed back from a focused preview while keeping the drawer open.
const REACHES_LISTING: &[Command] = &[
    GO,
    JUMP_VISITED,
    FILTER,
    SEARCH_SUBFOLDERS,
    REPEAT_FIND,
    FIND,
    JUMP_RECENT,
    REPEAT_FIND_REVERSED,
    FIND_BACKWARD,
    HISTORY_BACK,
    HISTORY_FORWARD,
    PARENT_FOLDER,
    OPEN,
    YANK,
    YANK_CUT,
    PASTE_KEEP_BOTH,
    MOVE_TO_TRASH,
    CREATE,
    COPY_AS,
    RENAME,
    CONTEXT_MENU,
    UNYANK,
    PASTE_REPLACE,
    DELETE_PERMANENTLY,
    OPEN_WITH,
    MOVE_TO,
    COPY_TO,
    RESTORE,
    SORT_BY,
    ACTIONS,
    HIDDEN_FILES,
    PROPERTIES,
    COPY,
    CUT,
    PASTE,
    NEW_FOLDER,
];

pub(super) fn scroll(app: &mut App, press: &KeyPress, tx: &mut Tx) -> Option<Outcome> {
    let lines = if press.is(SCROLL_PREVIEW_DOWN) {
        1
    } else if press.is(SCROLL_PREVIEW_UP) {
        -1
    } else {
        return None;
    };
    if !preview::is_media_preview(app) {
        let _ = preview::scroll_lines(app, lines, tx);
    }
    Some(Outcome::Ran)
}

pub(super) fn media_step(app: &mut App, press: &KeyPress, tx: &mut Tx) -> Option<Outcome> {
    let next = if press.is(TENXER_MEDIA_PREVIOUS) {
        false
    } else if press.is(TENXER_MEDIA_NEXT) {
        true
    } else {
        return None;
    };
    preview::step_media(app, next, tx).then_some(Outcome::Ran)
}

/// A key press arriving from `Stage::TenxerKeys` alongside its raw Rune event for replay.
#[derive(Clone, Copy)]
pub(super) struct Input<'a> {
    pub(super) press: &'a KeyPress,
    pub(super) event: Option<&'a KeyEvent>,
}

/// The keys inside a focused preview.
pub(super) fn in_preview(
    app: &mut App,
    input: Input<'_>,
    at: &Situation,
    tx: &mut Tx,
) -> Option<Outcome> {
    let press = input.press;
    if let Some(outcome) = scroll(app, press, tx) {
        return Some(outcome);
    }
    if !preview::is_control_focus(at)
        && let Some(outcome) = media_step(app, press, tx)
    {
        return Some(outcome);
    }
    if press.is(GO) && preview::has_top(app) && !preview::is_control_focus(at) {
        arm_default_chord(app, ChordKind::PreviewTop);
        return Some(Outcome::Ran);
    }
    if shelf_chord(app, press) && !preview::is_control_focus(at) {
        crate::shelf::arm(app, tx);
        return Some(Outcome::Ran);
    }
    if let Some(outcome) = archive_key(app, press, at, tx)
        .or_else(|| message_key(app, press, at, tx))
        .or_else(|| document_key(app, press, at, tx))
        .or_else(|| preview_hidden_key(app, press, tx))
    {
        return Some(outcome);
    }
    if keeps_preview_key(app, press, at) {
        return Some(Outcome::Declined);
    }
    if app.is_preview_window() && !preview::is_control_focus(at) && press.is(LEFT.or_alternates()) {
        preview::return_to_files_now(app, tx);
        return Some(Outcome::Ran);
    }
    if reaches_listing(app, press) {
        return Some(handoff_to_listing(app, input, tx));
    }
    None
}

fn archive_key(app: &mut App, press: &KeyPress, at: &Situation, tx: &mut Tx) -> Option<Outcome> {
    if !preview::in_archive_tree(app, at) {
        return None;
    }
    if press.is(HOME_KEY) || press.is(FIRST_ITEM) {
        let _ = preview::select_archive_edge(app, false, tx);
        return Some(Outcome::Ran);
    }
    if press.is(END_KEY) || press.is(LAST_ITEM) {
        let _ = preview::select_archive_edge(app, true, tx);
        return Some(Outcome::Ran);
    }
    if press.is(LEFT.or_alternates()) {
        if !preview::archive_up(app, tx) {
            preview::return_to_files(app);
            tx.wake_after(Duration::ZERO);
        }
        return Some(Outcome::Ran);
    }
    if press.is_any(&[
        UP.or_alternates(),
        DOWN.or_alternates(),
        RIGHT.or_alternates(),
    ]) || press.is(ENTER)
    {
        return Some(Outcome::Left);
    }
    None
}

fn message_key(app: &mut App, press: &KeyPress, at: &Situation, tx: &mut Tx) -> Option<Outcome> {
    if preview::is_message_open_focused(app, at) {
        if press.is(LEFT.or_alternates()) {
            preview::return_to_files(app);
            tx.wake_after(Duration::ZERO);
            return Some(Outcome::Ran);
        }
        if press.is_any(&[
            UP.or_alternates(),
            DOWN.or_alternates(),
            RIGHT.or_alternates(),
        ]) {
            return Some(Outcome::Ran);
        }
        return None;
    }
    if !preview::in_message_body(app, at) {
        return None;
    }
    if press.is(LEFT.or_alternates()) {
        preview::return_to_files(app);
        tx.wake_after(Duration::ZERO);
        return Some(Outcome::Ran);
    }
    if (press.is(DOWN.or_alternates()) || press.is(RIGHT.or_alternates()))
        && preview::focus_message_open(app, tx)
    {
        return Some(Outcome::Ran);
    }
    None
}

fn document_key(app: &mut App, press: &KeyPress, at: &Situation, tx: &mut Tx) -> Option<Outcome> {
    if !preview::in_document_body(app, at) {
        return None;
    }
    if press.is(LEFT.or_alternates()) {
        preview::return_to_files(app);
        tx.wake_after(Duration::ZERO);
        return Some(Outcome::Ran);
    }
    let motion = document_motion(press)?;
    let _ = preview::scroll_document(app, motion, tx);
    Some(Outcome::Ran)
}

fn preview_hidden_key(app: &mut App, press: &KeyPress, tx: &mut Tx) -> Option<Outcome> {
    (press.is(HIDDEN_FILES) && press.binding().is_some_and(|binding| !binding.is_typed()))
        .then(|| commands::run(app, "hidden", On::Focus, tx))
}

fn passes_through_preview(press: &KeyPress) -> bool {
    press.is_any(PASSES_THROUGH_PREVIEW)
}

fn keeps_preview_key(app: &App, press: &KeyPress, at: &Situation) -> bool {
    if passes_through_preview(press) {
        return true;
    }
    // Non-media previews keep Ctrl+C and Ctrl+A for their own viewer surface.
    if press.is_any(&[COPY, SELECT_ALL]) && !preview::is_media_preview(app) {
        return true;
    }
    // Focused preview buttons, links, and sliders keep Enter.
    preview::is_control_focus(at) && press.is(ENTER_ANY)
}

fn reaches_listing(app: &App, press: &KeyPress) -> bool {
    if app.is_preview_window() {
        return false;
    }
    if preview::is_searchable(app) && press.is(FIND_IN_PREVIEW) {
        return false;
    }
    press.is_any(REACHES_LISTING)
        || press.is(BACKSPACE)
        || press.is(ENTER)
        || shelf_chord(app, press)
}

/// The shelf's `b`: it arms in the preview's body, and a control hands it to the listing.
fn shelf_chord(app: &App, press: &KeyPress) -> bool {
    !app.is_preview_window() && press.is(SHELF) && !app.chooser.is_active()
}

fn handoff_to_listing(app: &mut App, input: Input<'_>, tx: &mut Tx) -> Outcome {
    preview::return_to_files_now(app, tx);
    if let Some(outcome) = crate::chooser::handoff_in_view(app, input.press, tx) {
        return outcome;
    }
    if let Some(outcome) = keys::listing_keys(app, input.press, tx) {
        return outcome;
    }
    handed_off_command(app, input, tx)
}

fn handed_off_command(app: &mut App, input: Input<'_>, tx: &mut Tx) -> Outcome {
    let press = input.press;
    if press.is(CONTEXT_MENU) {
        let replay = input
            .event
            .cloned()
            .unwrap_or_else(|| KeyEvent::from(Key::ContextMenu));
        tx.send_key(replay);
        return Outcome::Ran;
    }
    if press.is(ENTER) && crate::filter::results_shown(app) {
        let replay = input
            .event
            .cloned()
            .unwrap_or_else(|| KeyEvent::from(Key::Enter));
        tx.send_key(replay);
        return Outcome::Ran;
    }
    let id = if press.is(ENTER) {
        "activate"
    } else if press.is(PROPERTIES) {
        "properties"
    } else if press.is(COPY) {
        "copy"
    } else if press.is(CUT) {
        "cut"
    } else if press.is(PASTE) {
        "paste"
    } else if press.is(NEW_FOLDER) {
        "new-folder"
    } else {
        return Outcome::Declined;
    };
    commands::run(app, id, On::Focus, tx)
}

fn document_motion(press: &KeyPress) -> Option<DocumentScroll> {
    let down_or_j = DOWN.or_alternates();
    let up_or_k = UP.or_alternates();
    let page_up_any_shift = PAGE_UP_KEY.ignoring(Modifiers::SHIFT_MASK);
    let page_down_any_shift = PAGE_DOWN_KEY.ignoring(Modifiers::SHIFT_MASK);
    let motions: [(&dyn Match, DocumentScroll); 14] = [
        (&HALF_PAGE_UP, DocumentScroll::HalfPage(-1)),
        (&HALF_PAGE_DOWN, DocumentScroll::HalfPage(1)),
        (&PAGE_UP, DocumentScroll::Page(-1)),
        (&PAGE_DOWN, DocumentScroll::Page(1)),
        (&FIRST_ITEM_UP, DocumentScroll::Start),
        (&LAST_ITEM_DOWN, DocumentScroll::End),
        (&down_or_j, DocumentScroll::Line(1)),
        (&up_or_k, DocumentScroll::Line(-1)),
        (&page_up_any_shift, DocumentScroll::Page(-1)),
        (&page_down_any_shift, DocumentScroll::Page(1)),
        (&HOME_KEY, DocumentScroll::Start),
        (&END_KEY, DocumentScroll::End),
        (&FIRST_ITEM, DocumentScroll::Start),
        (&LAST_ITEM, DocumentScroll::End),
    ];
    motions
        .into_iter()
        .find(|(key, _)| press.is(*key))
        .map(|(_, motion)| motion)
}

pub(super) fn complete_top(app: &mut App, press: &KeyPress, tx: &mut Tx) -> bool {
    if press.is(GO_FIRST) {
        preview::to_top(app, tx);
        return true;
    }
    if app.is_preview_window() || !go::is_target(app, press) {
        return false;
    }
    preview::return_to_files_now(app, tx);
    go::complete(app, press, tx)
}

#[cfg(test)]
mod tests;
