// SPDX-License-Identifier: MIT

use rune::{Chord, ChordMod, El, Tx};
use strata_components::location_bar::{LocationBar, LocationBarState, Trail};
use strata_core::model::Location;
use strata_desktop::keys::{
    self, Modifiers,
    bindings::{COMPLETE, LOCATION},
};
use strata_fs::app::{Browser, BrowserEvent};

use crate::{
    App,
    commands::{Action, Call, Holds, Keys, Outcome, Stage},
    shell,
    slots::{Frame, Later, Listener, Part, Place, Setup},
};

mod completion;
mod intents;
pub(crate) mod labels;
mod trail;

pub(crate) use completion::matched_bytes;

#[cfg(test)]
mod tests;

pub(crate) fn window_focused(app: &mut App, focused: bool, tx: &mut Tx) {
    let polled = app.location.state.set_window_focused(focused);
    intents::route(app, polled, tx);
}

pub(crate) fn end_edit(app: &mut App, tx: &mut Tx) {
    if !app.location.state.entry_focused() {
        return;
    }
    let ended = app.location.state.end_edit();
    intents::route(app, ended, tx);
    let dismissed = app.location.state.dismiss_completion();
    intents::route(app, dismissed, tx);
}

impl Bar {
    pub(crate) fn is_editing(&self) -> bool {
        self.state.entry_focused()
    }

    pub(crate) fn first_focus_key(&self) -> Option<&'static str> {
        if self.trail.crumbs.len() > 1 {
            Some("location-crumb-0")
        } else if !self.trail.crumbs.is_empty() {
            Some("location-copy")
        } else {
            None
        }
    }
}

/// The element key of the bar.
const KEY: &str = "location";

pub(crate) struct Bar {
    state: LocationBarState,
    trail: Trail,
    /// The folder each crumb opens, in the trail's order: a crumb's id is its index here.
    crumbs: Vec<Location>,
    /// The folder the trail names.
    shown: Option<Location>,
    typed: Option<String>,
    /// The suggestions' listing in flight.
    completing: completion::Completing,
    /// Where a listing's answer comes back.
    later: Later<App>,
}

#[cfg(test)]
impl Bar {
    pub(crate) fn state(&self) -> &LocationBarState {
        &self.state
    }
}

fn push_unique(chords: &mut Vec<Chord>, chord: Chord) {
    if !chords.contains(&chord) {
        chords.push(chord);
    }
}

fn complete_keys(app: &App) -> Vec<Chord> {
    let _ = shell::live_keys(app);
    let map = keys::Map::active();
    let defaults = COMPLETE.defaults(map);
    let mut chords = Vec::new();
    for binding in COMPLETE.bindings_in(map) {
        if binding.is_typed() && !defaults.contains(&binding) {
            continue;
        }
        let Some(chord) = crate::shortcuts::binding_chord(binding) else {
            continue;
        };
        push_unique(&mut chords, chord);
        if !binding.modifiers().contains(Modifiers::SHIFT_MASK) {
            push_unique(&mut chords, chord.with(ChordMod::Shift));
        }
    }
    chords
}

fn build(app: &App, frame: &mut Frame<'_, App>) -> Option<El> {
    let bar = &app.location;
    let complete = complete_keys(app);
    let labels = labels::current();
    let element = LocationBar::new(
        KEY,
        &app.look,
        &bar.trail,
        &bar.state,
        |app: &mut App| &mut app.location.state,
        intents::heard,
    )
    .dnd(crate::dnd::binder(app))
    .content_types(crate::dnd::CONTENT_TYPES)
    .drop_action(intents::drop_action)
    .spring_delay(
        shell::preferences(app)
            .drag_hover_navigation
            .then_some(strata_components::location_bar::SPRING_DELAY),
    )
    .open_in_new(!app.browser.is_chooser_mode())
    .complete_keys(&complete)
    .labels(&labels)
    .build(frame.cx, frame.layer);
    Some(element)
}

/// What can change the folder the bar names: the columns, or which one is active.
fn moves(event: &BrowserEvent) -> bool {
    matches!(
        event,
        BrowserEvent::Reset
            | BrowserEvent::ColumnsTruncated { .. }
            | BrowserEvent::ColumnAdded { .. }
            | BrowserEvent::ColumnsRelocated { .. }
            | BrowserEvent::FocusChanged { .. }
            | BrowserEvent::SelectionSetChanged { .. }
    )
}

fn renames(event: &BrowserEvent) -> bool {
    matches!(
        event,
        BrowserEvent::ColumnsTruncated { .. }
            | BrowserEvent::ColumnAdded { .. }
            | BrowserEvent::ColumnsRelocated { .. }
    )
}

pub(crate) fn clear_typed(app: &mut App) {
    app.location.typed = None;
}

/// False: nothing drawn changes, the entry being closed.
fn forget_typed(app: &mut App, _: &mut Tx) -> bool {
    clear_typed(app);
    false
}

fn reveals_typed(event: &BrowserEvent, browser: &Browser) -> bool {
    let BrowserEvent::SelectionSetChanged {
        depth,
        focused,
        take_focus: true,
        ..
    } = event
    else {
        return false;
    };
    let Some(target) = browser.preview_revealed_location() else {
        return false;
    };
    browser
        .entry_at(*depth, *focused)
        .is_some_and(|entry| entry.location == target)
}

fn displayed(app: &App) -> Option<Location> {
    let columns = shell::shown_view(app).is_some_and(|view| (view.shows)("columns"));
    if columns {
        (0..)
            .map_while(|depth| app.browser.location_at(depth))
            .last()
    } else {
        app.browser.active_location()
    }
}

fn follow(app: &mut App, tx: &mut Tx) -> bool {
    let Some(shown) = displayed(app) else {
        return false;
    };
    if app.location.shown.as_ref() == Some(&shown) {
        return false;
    }
    let home = Location::local(crate::launch::home_directory());
    let (trail, crumbs) = trail::of(&shown, &home);
    let bar = &mut app.location;
    bar.trail = trail;
    bar.crumbs = crumbs;
    bar.shown = Some(shown);
    let polled = bar.state.navigated();
    intents::route(app, polled, tx);
    true
}

/// Ctrl+L: the entry, on the folder's path or on what was typed (`begin_location_edit`).
fn begin(app: &mut App, _: &Call<'_>, tx: &mut Tx) -> Outcome {
    let bar = &app.location;
    let text = bar.typed.clone().unwrap_or_else(|| bar.trail.text.clone());
    let polled = app.location.state.begin_edit(&text);
    intents::route(app, polled, tx);
    Outcome::Ran
}

impl Part for Bar {
    const PLACE: Place<App> = Place::Location(build);

    fn new(setup: &Setup<'_>) -> Self {
        Self {
            state: LocationBarState::new(),
            trail: Trail::default(),
            crumbs: Vec::new(),
            shown: None,
            typed: None,
            completing: completion::Completing::default(),
            later: setup.later.clone(),
        }
    }

    fn listen(_: &Setup<'_>) -> Option<Listener<App>> {
        Some(Box::new(|event, browser, heard| {
            if renames(event)
                || matches!(event, BrowserEvent::LocationRevealFailed { .. })
                || reveals_typed(event, browser)
            {
                heard.then(forget_typed);
            }
            if moves(event) {
                heard.then(follow);
            }
        }))
    }

    fn switched(app: &mut App, tx: &mut Tx) {
        app.location.typed = None;
        follow(app, tx);
    }

    fn tab_hidden(app: &mut App, tx: &mut Tx) {
        let ended = app.location.state.end_edit();
        intents::route(app, ended, tx);
        let dismissed = app.location.state.dismiss_completion();
        intents::route(app, dismissed, tx);
    }

    fn poll(app: &mut App, clock: f64, tx: &mut Tx) -> bool {
        app.location
            .state
            .hold(crate::menus::field_menu_open(app, tx));
        let polled = app.location.state.tick(clock, tx);
        let changed = polled.changed;
        intents::route_ticked(app, polled, tx);
        changed
    }

    const COMMANDS: &'static [Action<App>] = &[Action::new("location", begin)
        .command(LOCATION)
        .keys(&[Keys::at(
            Stage::FilterAndLocationCommands,
            &[LOCATION.ignoring(Modifiers::empty())],
        )])];

    fn keyboard(app: &App) -> Option<Holds> {
        let state = &app.location.state;
        if state.menu().is_some() {
            return Some(Holds::Menu);
        }
        state.entry_focused().then_some(Holds::Location)
    }
}
