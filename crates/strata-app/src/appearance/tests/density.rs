// SPDX-License-Identifier: MIT

use rune::{Key, KeyEvent, Mods, Tx};
use serde_json::Value;

use super::{MODULE, settings_file};
use crate::{
    App,
    host::offscreen::Offscreen,
    shell,
    test_support::{
        PATIENCE, send_key,
        view::{self, hosted_with},
    },
};

const COMPACT: &str = "frame_density = \"compact\"\n\
                       browser_density = \"compact\"\n";

const SAVED: &str = "frame_density = \"airy\"\n\
                     browser_density = \"custom\"\n\
                     browser_density_custom_px = 6\n";

fn idle(host: &mut Offscreen) {
    while host.turn() {
        host.runtime().settle_all();
    }
}

fn node(host: &Offscreen, key: &str) -> Value {
    let tree = host.tree();
    let found = view::all(&tree, &|node| node["key"] == key);
    found
        .first()
        .map(|node| (*node).clone())
        .unwrap_or_else(|| panic!("{key} in the tree"))
}

fn checked(node: &Value) -> bool {
    node["states"]
        .as_array()
        .is_some_and(|states| states.iter().any(|seen| seen == "checked"))
}

fn slider(host: &Offscreen, key: &str) -> (String, String, [bool; 2]) {
    let slider = node(host, key);
    let snap = |i: usize| checked(&node(host, &format!("{key}-snap-{i}")));
    (
        view::text(&slider, "name"),
        view::text(&slider, "value"),
        [snap(0), snap(1)],
    )
}

/// The visible text labels currently drawn in the window.
fn drawn_texts(host: &Offscreen) -> Vec<String> {
    host.elements()
        .into_iter()
        .filter(|element| !element.exiting && element.opacity > 0.0)
        .filter_map(|element| element.text)
        .collect()
}

/// The look's Frame inset and Content pad.
fn drawn(host: &Offscreen) -> (f32, f32) {
    let look = &host.app().look;
    (look.frame.inset, look.content.pad)
}

/// What `settings.toml` says of `field`, once the window has written it.
fn saved(field: &str) -> Option<toml::Value> {
    let text = std::fs::read_to_string(settings_file()).ok()?;
    text.parse::<toml::Table>().ok()?.get(field).cloned()
}

fn wait_saved(host: &mut Offscreen, field: &str, value: toml::Value) {
    let reached = host.run_until(PATIENCE, |_| saved(field).as_ref() == Some(&value));
    assert!(
        reached,
        "{field} to be saved as {value}: {:?}",
        saved(field)
    );
}

fn focus(host: &mut Offscreen, key: &'static str) {
    host.runtime()
        .update(move |_: &mut App, tx: &mut Tx| tx.focus(key, true));
    idle(host);
}

fn press(host: &mut Offscreen, key: Key) {
    send_key(
        host,
        KeyEvent {
            key,
            mods: Mods::default(),
        },
    );
    idle(host);
}

fn open_popover(host: &mut Offscreen) {
    focus(host, "header-appearance");
    press(host, Key::Enter);
    let opened = host.run_until(PATIENCE, |host| {
        !view::all(&host.tree(), &|node| node["key"] == "appearance-frame").is_empty()
    });
    assert!(opened, "the popover to open");
}

#[test]
fn the_saved_densities_are_drawn_from_the_start_and_shown_by_the_sliders() {
    hosted_with(
        MODULE,
        "columns",
        SAVED.to_owned(),
        "density::the_saved_densities_are_drawn_from_the_start_and_shown_by_the_sliders",
        |mut host| {
            idle(&mut host);
            assert_eq!(drawn(&host), (4.0, 6.0));

            open_popover(&mut host);
            assert_eq!(
                slider(&host, "appearance-frame"),
                ("Frame".to_owned(), "Airy · 4 px".to_owned(), [false, true])
            );
            assert_eq!(
                slider(&host, "appearance-content"),
                (
                    "Content".to_owned(),
                    "Custom · 6 px".to_owned(),
                    [false, false]
                )
            );
            let shown = drawn_texts(&host);
            for expected in ["Frame", "Airy · 4 px", "Content", "Custom · 6 px"] {
                assert!(
                    shown.iter().any(|text| text == expected),
                    "visible density header text {expected:?} in {shown:?}"
                );
            }
        },
    );
}

#[test]
fn a_sliders_change_is_saved_and_drawn_at_once() {
    hosted_with(
        MODULE,
        "columns",
        SAVED.to_owned(),
        "density::a_sliders_change_is_saved_and_drawn_at_once",
        |mut host| {
            idle(&mut host);
            open_popover(&mut host);
            focus(&mut host, "appearance-content");

            press(&mut host, Key::Right);
            wait_saved(&mut host, "browser_density_custom_px", 7.into());
            assert_eq!(drawn(&host), (4.0, 7.0));
            assert!(
                drawn_texts(&host)
                    .iter()
                    .any(|text| text == "Custom · 7 px"),
                "live value summary updates after arrow step"
            );
            press(&mut host, Key::PageUp);
            wait_saved(&mut host, "browser_density_custom_px", 11.into());
            assert_eq!(drawn(&host).1, 11.0);
            assert_eq!(saved("browser_density"), Some("custom".into()));

            focus(&mut host, "appearance-content-snap-0");
            press(&mut host, Key::Enter);
            wait_saved(&mut host, "browser_density", "compact".into());
            assert_eq!(drawn(&host), (4.0, 4.0));
            assert_eq!(
                slider(&host, "appearance-content"),
                (
                    "Content".to_owned(),
                    "Compact · 4 px".to_owned(),
                    [true, false]
                )
            );
            assert!(
                drawn_texts(&host)
                    .iter()
                    .any(|text| text == "Compact · 4 px"),
                "live value summary updates after snap"
            );
        },
    );
}

fn knob_center(host: &Offscreen, key: &str) -> (f32, f32) {
    let rect = host
        .elements()
        .into_iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("{key} is drawn"))
        .visible;
    (rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0)
}

#[test]
fn open_popover_sliders_sync_live_when_another_window_changes_density() {
    hosted_with(
        MODULE,
        "columns",
        COMPACT.to_owned(),
        "density::open_popover_sliders_sync_live_when_another_window_changes_density",
        |mut first| {
            let mut second = Offscreen::new(first.ui(), shell::share_settings(first.app()));
            idle(&mut first);
            idle(&mut second);

            open_popover(&mut first);
            open_popover(&mut second);
            assert_eq!(drawn(&first), (0.0, 4.0));
            assert_eq!(
                slider(&first, "appearance-frame"),
                (
                    "Frame".to_owned(),
                    "Compact · 0 px".to_owned(),
                    [true, false]
                )
            );
            assert_eq!(
                slider(&first, "appearance-content"),
                (
                    "Content".to_owned(),
                    "Compact · 4 px".to_owned(),
                    [true, false]
                )
            );

            // Change both Frame and Content density to Airy from Window B.
            focus(&mut second, "appearance-frame-snap-1");
            press(&mut second, Key::Enter);
            focus(&mut second, "appearance-content-snap-1");
            press(&mut second, Key::Enter);
            assert_eq!(drawn(&second), (4.0, 8.0));

            // Window A's already-open Appearance popover updates live without reopening.
            idle(&mut first);
            assert_eq!(drawn(&first), (4.0, 8.0));
            assert_eq!(
                slider(&first, "appearance-frame"),
                ("Frame".to_owned(), "Airy · 4 px".to_owned(), [false, true])
            );
            assert_eq!(
                slider(&first, "appearance-content"),
                (
                    "Content".to_owned(),
                    "Airy · 8 px".to_owned(),
                    [false, true]
                )
            );
            let shown = drawn_texts(&first);
            for expected in ["Airy · 4 px", "Airy · 8 px"] {
                assert!(
                    shown.iter().any(|text| text == expected),
                    "expected live label {expected:?} in Window A: {shown:?}"
                );
            }
            for stale in ["Compact · 0 px", "Compact · 4 px"] {
                assert!(
                    !shown.iter().any(|text| text == stale),
                    "stale label {stale:?} remained in Window A: {shown:?}"
                );
            }

            // Custom density steps from Window B also update Window A's open popover live.
            focus(&mut second, "appearance-content");
            press(&mut second, Key::Right);
            idle(&mut first);
            assert_eq!(drawn(&first), (4.0, 9.0));
            assert_eq!(
                slider(&first, "appearance-content"),
                (
                    "Content".to_owned(),
                    "Custom · 9 px".to_owned(),
                    [false, false]
                )
            );
            assert!(
                drawn_texts(&first)
                    .iter()
                    .any(|text| text == "Custom · 9 px"),
                "live custom value summary updates across windows"
            );
        },
    );
}

#[test]
fn active_drag_is_not_overwritten_while_another_window_changes_density() {
    hosted_with(
        MODULE,
        "columns",
        COMPACT.to_owned(),
        "density::active_drag_is_not_overwritten_while_another_window_changes_density",
        |mut first| {
            let mut second = Offscreen::new(first.ui(), shell::share_settings(first.app()));
            idle(&mut first);
            idle(&mut second);

            open_popover(&mut first);
            open_popover(&mut second);

            // Grab the Frame slider knob in Window A without moving it yet.
            let (kx, ky) = knob_center(&first, "appearance-frame-knob");
            first.runtime().pointer_move(kx, ky);
            first.runtime().pointer_down(kx, ky);
            idle(&mut first);

            // Window B switches both densities to Airy while Window A is mid-drag on Frame.
            focus(&mut second, "appearance-frame-snap-1");
            press(&mut second, Key::Enter);
            focus(&mut second, "appearance-content-snap-1");
            press(&mut second, Key::Enter);
            idle(&mut first);

            // The non-dragged Content slider syncs immediately; the actively dragged Frame
            // slider is not yanked away from the pointer.
            assert_eq!(
                slider(&first, "appearance-content"),
                (
                    "Content".to_owned(),
                    "Airy · 8 px".to_owned(),
                    [false, true]
                )
            );
            assert_eq!(
                slider(&first, "appearance-frame"),
                (
                    "Frame".to_owned(),
                    "Compact · 0 px".to_owned(),
                    [true, false]
                )
            );

            // Releasing without moving reconciles the Frame slider with the saved preference.
            first.runtime().pointer_up(kx, ky);
            idle(&mut first);
            assert_eq!(
                slider(&first, "appearance-frame"),
                ("Frame".to_owned(), "Airy · 4 px".to_owned(), [false, true])
            );
            assert!(
                drawn_texts(&first).iter().any(|text| text == "Airy · 4 px"),
                "released Frame slider reconciles to saved Airy label"
            );
        },
    );
}
