// SPDX-License-Identifier: MIT

use rune::{Key, KeyEvent, Mods, Tx};
use strata_components::sidebar::{ItemId, Step};
use strata_desktop::keys::{
    Command, KeyPress, Modifiers,
    bindings::{DOWN, LEFT, RIGHT, SIDEBAR_FOCUS, UP},
};

use super::KEY;
use crate::{
    App,
    commands::{Action, Call, Keys, Outcome, Situation, Stage},
    shell,
};

const FOCUS_MODIFIERS: Modifiers = Modifiers::SHIFT_MASK.union(Modifiers::SUPER_MASK);

/// The header's toggle, which Up from the sidebar's top reaches.
pub(super) const TOGGLE: &str = "header-sidebar-toggle";

/// The pinned section's heading, the first element when no place is shown.
pub(super) const PINNED_HEADING: &str = "sidebar-heading-pinned";

/// The devices section's heading, the first element when no place or pin is shown.
pub(super) const DEVICES_HEADING: &str = "sidebar-heading-devices";

pub(super) const FOCUS: Action<App> = Action::new("focus-sidebar", toggle_focus)
    .command(SIDEBAR_FOCUS)
    .keys(&[Keys::at(
        Stage::SidebarCommands,
        &[SIDEBAR_FOCUS.ignoring(Modifiers::empty())],
    )]);

/// One arrow's keys at the stage: the arrow, and its other key as pressed.
macro_rules! arrow {
    ($id:literal, $command:expr, $run:expr) => {
        Action::new($id, $run).command($command).keys(&[Keys::at(
            Stage::FocusNavigation,
            &[$command.ignoring(FOCUS_MODIFIERS), $command.alternates()],
        )
        .when(in_sidebar)])
    };
}

pub(super) const TO_LEFT: Action<App> = arrow!("sidebar-left", LEFT, left);
pub(super) const TO_DOWN: Action<App> = arrow!("sidebar-down", DOWN, down);
pub(super) const TO_UP: Action<App> = arrow!("sidebar-up", UP, up);
pub(super) const TO_RIGHT: Action<App> = arrow!("sidebar-right", RIGHT, right);

fn in_sidebar(app: &App, at: &Situation) -> bool {
    at.within(KEY) && !shell::preferences(app).tenxer_mode
}

fn left(_: &mut App, _: &Call<'_>, _: &mut Tx) -> Outcome {
    Outcome::Ran
}

fn down(_: &mut App, call: &Call<'_>, tx: &mut Tx) -> Outcome {
    step(call, DOWN, Key::Down, tx)
}

fn up(app: &mut App, call: &Call<'_>, tx: &mut Tx) -> Outcome {
    let shift = call
        .press
        .is_some_and(|press| press.modifiers().contains(Modifiers::SHIFT_MASK));
    let at_top = tx.focused().is_some() && tx.focused() == app.sidebar.first_key().as_deref();
    match (at_top, shift) {
        (false, _) => step(call, UP, Key::Up, tx),
        (true, true) => Outcome::Ran,
        (true, false) => {
            app.sidebar.clear_previous_focus();
            app.sidebar.header_entry = tx.focused().map(str::to_owned);
            tx.focus(TOGGLE, true);
            Outcome::Ran
        }
    }
}

fn right(app: &mut App, _: &Call<'_>, tx: &mut Tx) -> Outcome {
    restore_focus(app, tx);
    Outcome::Ran
}

fn toggle_focus(app: &mut App, _: &Call<'_>, tx: &mut Tx) -> Outcome {
    if app.chooser.is_confined() {
        return Outcome::Ran;
    }
    let started_now = !app.sidebar.started;
    if started_now {
        super::start(app, Some(tx));
    }
    let tenxer = shell::preferences(app).tenxer_mode;
    if tenxer && app.sidebar.state.width.shown() == Step::Hidden {
        return Outcome::Ran;
    }
    if tx.focused().is_some_and(|key| key.starts_with(KEY)) {
        restore_focus(app, tx);
        return Outcome::Ran;
    }
    enter_from_shortcut(app, started_now, tx);
    Outcome::Ran
}

fn enter_from_shortcut(app: &mut App, started_now: bool, tx: &mut Tx) {
    let previous = (!app.location.is_editing())
        .then(|| tx.focused())
        .flatten()
        .filter(|key| Some(*key) != shell::view_focus(app))
        .map(str::to_owned);
    app.sidebar.previous_focus = previous;
    blur_text_owner(app, tx);
    let needs_mount = super::width::reveal_if_hidden(app) || started_now;
    if let Some(key) = app.sidebar.focus_key() {
        app.sidebar.awaiting_reveal_until = (needs_mount && app.sidebar.previous_focus.is_some())
            .then(|| tx.clock() + super::REVEAL_FOCUS_GRACE_SECONDS);
        if needs_mount {
            tx.focus_when_shown(key, true);
        } else {
            tx.focus(key, true);
        }
    } else {
        app.sidebar.clear_previous_focus();
    }
}

fn blur_text_owner(app: &mut App, tx: &mut Tx) {
    if let Some(active) = app.chooser.active.as_mut() {
        active.name.focused = false;
    }
    crate::filter::blur_field(app);
    crate::location::end_edit(app, tx);
}

fn can_restore_focus(app: &App, key: &str) -> bool {
    if key == "location-field" {
        app.location.is_editing()
    } else if key.starts_with("location-") {
        !app.location.is_editing()
    } else if key.starts_with("filter") {
        crate::filter::is_open(app)
    } else if key.starts_with("preview") {
        crate::preview::is_visible(app)
    } else if key.starts_with("chooser-") {
        app.chooser.is_active()
    } else {
        true
    }
}

pub(crate) fn restore_focus(app: &mut App, tx: &mut Tx) {
    app.sidebar.awaiting_reveal_until = None;
    let target = app
        .sidebar
        .previous_focus
        .take()
        .filter(|key| can_restore_focus(app, key))
        .or_else(|| shell::view_focus(app).map(str::to_owned));
    let Some(key) = target else {
        return;
    };
    if key == crate::chooser::NAME_KEY
        && let Some(active) = app.chooser.active.as_mut()
    {
        active.name.focused = true;
    } else if key.starts_with("filter") && crate::filter::is_open(app) {
        crate::filter::focus_field(app);
    }
    tx.focus(key, true);
}

fn step(call: &Call<'_>, arrow: Command, key: Key, tx: &mut Tx) -> Outcome {
    if call.press.is_none_or(|press| plain(press, arrow)) {
        return Outcome::Declined;
    }
    tx.send_key(KeyEvent {
        key,
        mods: Mods::default(),
    });
    Outcome::Ran
}

/// The arrow itself, with nothing held.
fn plain(press: &KeyPress, arrow: Command) -> bool {
    press.modifiers().is_empty() && !press.is(arrow.alternates())
}

impl super::Sidebar {
    pub(super) fn first_key(&self) -> Option<String> {
        let place = self
            .listed
            .rows
            .iter()
            .find(|row| matches!(row.item, ItemId::Place(_)));
        if let Some(row) = place {
            return Some(row.item.key(KEY));
        }
        if !self.listed.pins.is_empty() {
            return Some(PINNED_HEADING.to_owned());
        }
        if !self.devices.shown().is_empty() {
            return Some(DEVICES_HEADING.to_owned());
        }
        self.plugins.first_visible_heading_key(self.local_only)
    }
}

#[cfg(test)]
mod tests;
