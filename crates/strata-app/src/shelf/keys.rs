// SPDX-License-Identifier: MIT

//! The shelf's 10xer keys: the `b` chord, and the keys of its drawer.

use rune::Tx;
use strata_core::i18n::{count, tr};
use strata_desktop::keys::{
    self as key_catalog, Command, KeyPress, Keys, Map, Modifiers, SHORTCUT_MODIFIERS,
    bindings::{
        BACKSPACE, DOWN, ENTER_ANY_SHIFT, ESCAPE_ANY_SHIFT, FOCUS_NEXT, FOCUS_PREVIOUS, LEFT,
        MOVE_TO_TRASH, REFRESH, SHELF, SHELF_ADD, SHELF_COPY_HERE, SHELF_COPY_TO, SHELF_EMPTY,
        SHELF_ENTER, SHELF_MOVE_HERE, SHELF_MOVE_TO, SPACE, UP,
    },
};

use super::{Added, add, empty, escape, leave, take_out_targets, toggle, toggle_closes};
use crate::{
    App,
    commands::Outcome,
    tenxer::{self, ChordKind},
};

/// Arms the `b` chord, listing what it can do with the shelf as it stands.
pub(crate) fn arm(app: &mut App, tx: &Tx) {
    if !crate::commands::Situation::of(app, tx).allows_shelf_chord(app) {
        return;
    }
    let rows = chord_rows(app, tx);
    tenxer::arm_chord(app, ChordKind::Shelf, rows);
}

fn chord_rows(app: &App, tx: &Tx) -> Vec<(String, String)> {
    let step = |command: Command, action: &str| {
        (key_catalog::label(&Keys::One(command.shown())), tr(action))
    };
    let mut rows = vec![step(SHELF_ADD, "Add to shelf")];
    if !app.shelf.items.is_empty() {
        rows.extend([
            step(SHELF_COPY_HERE, "Copy shelf here"),
            step(SHELF_MOVE_HERE, "Move shelf here"),
            step(SHELF_COPY_TO, "Copy shelf to…"),
            step(SHELF_MOVE_TO, "Move shelf to…"),
        ]);
    }
    if !app.shelf.items.is_empty() || app.shelf.pending.any() {
        rows.push(step(SHELF_EMPTY, "Empty the shelf"));
    }
    let drawer_action = if toggle_closes(app, tx) {
        "Close the shelf"
    } else {
        "Show the shelf"
    };
    rows.push(step(SHELF_ENTER, drawer_action));
    rows
}

type Step = fn(&mut App, &mut Tx);

/// The chord's steps and what each runs.
const STEPS: &[(Command, Step)] = &[
    (SHELF_ADD, add_targets),
    (SHELF_COPY_HERE, |app, tx| transfer(app, false, tx)),
    (SHELF_MOVE_HERE, |app, tx| transfer(app, true, tx)),
    (SHELF_COPY_TO, |app, tx| choose(app, false, tx)),
    (SHELF_MOVE_TO, |app, tx| choose(app, true, tx)),
    (SHELF_ENTER, toggle),
    (SHELF_EMPTY, empty_all),
];

/// What the `b` chord's second key does. `false` for a key the chord does not have.
pub(crate) fn complete(app: &mut App, press: &KeyPress, tx: &mut Tx) -> bool {
    let Some((_, run)) = STEPS.iter().find(|(step, _)| press.is(*step)) else {
        return false;
    };
    run(app, tx);
    true
}

fn empty_all(app: &mut App, tx: &mut Tx) {
    let here = crate::commands::Situation::of(app, tx).within(super::PART);
    if empty(app) {
        if here {
            super::drawer::keep_keys(app, tx);
        }
        app.tenxer.flash.show(tr("Shelf emptied"), tx);
    } else {
        flash_empty(app, tx);
    }
}

/// `b b`: the listing's fill, or the item under its cursor, goes on the shelf.
fn add_targets(app: &mut App, tx: &mut Tx) {
    let entries = tenxer::command_targets(app);
    if entries.is_empty() {
        app.tenxer.flash.show(tr("Nothing to add"), tx);
        return;
    }
    add(app, entries, tx);
}

/// Says what adding did, where 10xer mode has somewhere to say it.
pub(super) fn flash_added(app: &mut App, added: Added, tx: &mut Tx) {
    if !crate::shell::preferences(app).tenxer_mode {
        return;
    }
    let said = match added {
        Added { added: 0, refused } if refused > 0 => tr("Items in Trash can’t go on the shelf"),
        Added { added: 0, .. } => tr("Already on the shelf"),
        Added { added, .. } => {
            rust_i18n::t!("Added to shelf: %{items}", items = count("items", added)).into_owned()
        }
    };
    app.tenxer.flash.show(said, tx);
}

fn flash_empty(app: &mut App, tx: &mut Tx) {
    app.tenxer.flash.show(tr("The shelf is empty"), tx);
}

fn transfer(app: &mut App, moving: bool, tx: &mut Tx) {
    if app.shelf.pending.any() {
        app.tenxer.flash.show(tr("Checking…"), tx);
    } else if app.shelf.items.is_empty() {
        flash_empty(app, tx);
    } else if !super::transfer_here(app, moving) {
        app.tenxer
            .flash
            .show(tr("The shelf can’t be copied or moved here"), tx);
    }
}

fn choose(app: &mut App, moving: bool, tx: &mut Tx) {
    if app.shelf.pending.any() {
        app.tenxer.flash.show(tr("Checking…"), tx);
    } else if !super::transfer_to(app, moving, tx) {
        flash_empty(app, tx);
    }
}

/// A 10xer key while the drawer has the keyboard. `None` leaves the key to the window's own
/// shortcuts; `Declined` lets later commands or the focused widget handle it.
pub(crate) fn in_drawer(app: &mut App, press: &KeyPress, tx: &mut Tx) -> Option<Outcome> {
    // The browser's Refresh command also rechecks every shelf source.
    if press.is(REFRESH.ignoring(SHORTCUT_MODIFIERS)) {
        return Some(Outcome::Declined);
    }
    let held = press.modifiers();
    if held.intersects(Modifiers::CONTROL_MASK | Modifiers::ALT_MASK | Modifiers::SUPER_MASK) {
        return None;
    }
    if press.is(ESCAPE_ANY_SHIFT) {
        escape(app, tx);
    } else if leaves(press) {
        leave(app, tx);
    } else if takes_out(press) {
        take_out_targets(app, tx);
    } else if press.is(SHELF) {
        arm(app, tx);
    } else if goes_to_drawer(press) {
        return Some(Outcome::Declined);
    }
    // Any other plain key would act on the files from here: the drawer swallows it.
    Some(Outcome::Ran)
}

/// `h`, Left and Backspace hand the keyboard back to the files.
fn leaves(press: &KeyPress) -> bool {
    press.is(LEFT.or_alternates()) || press.is(BACKSPACE)
}

/// `d` and Delete, the listing's trash keys, only take rows out here.
fn takes_out(press: &KeyPress) -> bool {
    press.is(MOVE_TO_TRASH) || press.is(MOVE_TO_TRASH.in_map(Map::Default))
}

/// The keys the drawer's list and buttons read themselves: moving, extending, activating.
fn goes_to_drawer(press: &KeyPress) -> bool {
    let shifted = |command: Command| command.ignoring(Modifiers::SHIFT_MASK);
    press.is(UP.or_alternates())
        || press.is(DOWN.or_alternates())
        || press.is_any(&[shifted(UP), shifted(DOWN), ENTER_ANY_SHIFT])
        || press.is(SPACE)
        || press.is_any(&[FOCUS_NEXT, FOCUS_PREVIOUS])
}
