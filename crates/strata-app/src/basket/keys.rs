// SPDX-License-Identifier: MIT

//! The basket's 10xer keys: the `b` chord, and the keys of its drawer.

use rune::Tx;
use strata_core::i18n::{count, tr};
use strata_desktop::keys::{
    self as key_catalog, Command, KeyPress, Keys, Map, Modifiers,
    bindings::{
        BACKSPACE, BASKET, BASKET_ADD, BASKET_COPY_HERE, BASKET_COPY_TO, BASKET_EMPTY,
        BASKET_ENTER, BASKET_MOVE_HERE, BASKET_MOVE_TO, BASKET_NUMBERS, DOWN, ENTER_ANY_SHIFT,
        ESCAPE_ANY_SHIFT, FOCUS_NEXT, FOCUS_PREVIOUS, LEFT, MOVE_TO_TRASH, SPACE, UP,
    },
};

use super::{Added, add, empty, escape, leave, open, take_out, take_out_targets};
use crate::{
    App,
    commands::Outcome,
    tenxer::{self, ChordKind},
};

/// Arms the `b` chord, listing what it can do with the basket as it stands.
pub(crate) fn arm(app: &mut App) {
    let rows = chord_rows(app);
    tenxer::arm_chord(app, ChordKind::Basket, rows);
}

fn chord_rows(app: &App) -> Vec<(String, String)> {
    let step = |command: Command, action: &str| {
        (key_catalog::label(&Keys::One(command.shown())), tr(action))
    };
    let mut rows = vec![step(BASKET_ADD, "Add to basket")];
    if !app.basket.items.is_empty() {
        rows.extend([
            step(BASKET_COPY_HERE, "Copy basket here"),
            step(BASKET_MOVE_HERE, "Move basket here"),
            step(BASKET_COPY_TO, "Copy basket to…"),
            step(BASKET_MOVE_TO, "Move basket to…"),
            step(BASKET_EMPTY, "Empty the basket"),
        ]);
    }
    rows.push(step(BASKET_ENTER, "Show the basket"));
    let digits = BASKET_NUMBERS.step();
    rows.extend((1u8..=9).zip(&app.basket.items).map(|(digit, item)| {
        let name = &item.entry.display_name;
        (
            key_catalog::digit_label(digits, digit),
            rust_i18n::t!("Take out %{name}", name = name).into_owned(),
        )
    }));
    rows
}

type Step = fn(&mut App, &mut Tx);

/// The chord's steps and what each runs.
const STEPS: &[(Command, Step)] = &[
    (BASKET_ADD, add_targets),
    (BASKET_COPY_HERE, |app, tx| transfer(app, false, tx)),
    (BASKET_MOVE_HERE, |app, tx| transfer(app, true, tx)),
    (BASKET_COPY_TO, |app, tx| choose(app, false, tx)),
    (BASKET_MOVE_TO, |app, tx| choose(app, true, tx)),
    (BASKET_ENTER, open),
    (BASKET_EMPTY, empty_all),
];

/// What the `b` chord's second key does. `false` for a key the chord does not have.
pub(crate) fn complete(app: &mut App, press: &KeyPress, tx: &mut Tx) -> bool {
    if let Some((_, run)) = STEPS.iter().find(|(step, _)| press.is(*step)) {
        run(app, tx);
        return true;
    }
    let Some(digit) = press.digit_in(BASKET_NUMBERS) else {
        return false;
    };
    take_out_numbered(app, usize::from(digit), tx);
    true
}

fn empty_all(app: &mut App, tx: &mut Tx) {
    if empty(app) {
        app.tenxer.flash.show(tr("Basket emptied"), tx);
    } else {
        flash_empty(app, tx);
    }
}

/// `b b`: the listing's fill, or the item under its cursor, goes in the basket.
fn add_targets(app: &mut App, tx: &mut Tx) {
    let entries = tenxer::command_targets(app);
    if entries.is_empty() {
        app.tenxer.flash.show(tr("Nothing to add"), tx);
        return;
    }
    let added = add(app, entries);
    flash_added(app, added, tx);
}

/// Says what adding did, where 10xer mode has somewhere to say it.
pub(super) fn flash_added(app: &mut App, added: Added, tx: &mut Tx) {
    if !crate::shell::preferences(app).tenxer_mode {
        return;
    }
    let said = match added {
        Added { added: 0, refused } if refused > 0 => tr("Items in Trash can’t go in the basket"),
        Added { added: 0, .. } => tr("Already in the basket"),
        Added { added, .. } => {
            rust_i18n::t!("Added to basket: %{items}", items = count("items", added)).into_owned()
        }
    };
    app.tenxer.flash.show(said, tx);
}

fn flash_empty(app: &mut App, tx: &mut Tx) {
    app.tenxer.flash.show(tr("The basket is empty"), tx);
}

fn transfer(app: &mut App, moving: bool, tx: &mut Tx) {
    if app.basket.items.is_empty() {
        flash_empty(app, tx);
    } else if !super::transfer_here(app, moving) {
        app.tenxer
            .flash
            .show(tr("The basket can’t be copied or moved here"), tx);
    }
}

fn choose(app: &mut App, moving: bool, tx: &mut Tx) {
    if !super::transfer_to(app, moving) {
        flash_empty(app, tx);
    }
}

fn take_out_numbered(app: &mut App, number: usize, tx: &mut Tx) {
    let Some(item) = number
        .checked_sub(1)
        .and_then(|at| app.basket.items.get(at))
    else {
        app.tenxer.flash.show(tr("No such item in the basket"), tx);
        return;
    };
    let (id, name) = (item.id, item.entry.display_name.clone());
    take_out(app, &[id]);
    let said = rust_i18n::t!("Taken out of basket: %{name}", name = name).into_owned();
    app.tenxer.flash.show(said, tx);
    if super::drawer::has_keys(app, tx) {
        super::drawer::keep_keys(app, tx);
    }
}

/// A 10xer key while the drawer has the keyboard. `None` leaves the key to the window's own
/// shortcuts; `Declined` hands it to the drawer's list or the button under focus.
pub(crate) fn in_drawer(app: &mut App, press: &KeyPress, tx: &mut Tx) -> Option<Outcome> {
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
    } else if press.is(BASKET) {
        arm(app);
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
