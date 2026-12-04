// SPDX-License-Identifier: MIT

use rune::{Key, Mods};

use super::{MODULE, focus, has_state, node, open_popover, settings_file};
use crate::{
    host::offscreen::Offscreen,
    shell,
    test_support::{
        PATIENCE,
        view::{self, hosted_with, idle, press},
    },
};

const COMPACT: &str = "frame_density = \"compact\"\nbrowser_density = \"compact\"\n";
const SAVED: &str =
    "frame_density = \"airy\"\nbrowser_density = \"custom\"\nbrowser_density_custom_px = 6\n";

fn slider(host: &Offscreen, key: &str) -> (String, String, [bool; 2]) {
    let slider = node(host, key).unwrap_or_else(|| panic!("{key} in tree"));
    let snap = |i: usize| has_state(&node(host, &format!("{key}-snap-{i}")).unwrap(), "checked");
    (
        view::text(&slider, "name"),
        view::text(&slider, "value"),
        [snap(0), snap(1)],
    )
}

fn drawn_texts(host: &Offscreen) -> Vec<String> {
    host.elements()
        .into_iter()
        .filter(|el| !el.exiting && el.opacity > 0.0)
        .filter_map(|el| el.text)
        .collect()
}

fn drawn(host: &Offscreen) -> (f32, f32) {
    let look = &host.app().look;
    (look.frame.inset, look.content.pad)
}

fn saved(field: &str) -> Option<toml::Value> {
    std::fs::read_to_string(settings_file())
        .ok()?
        .parse::<toml::Table>()
        .ok()?
        .get(field)
        .cloned()
}

fn wait_saved(host: &mut Offscreen, field: &str, value: toml::Value) {
    assert!(
        host.run_until(PATIENCE, |_| saved(field).as_ref() == Some(&value)),
        "{field} to be saved as {value}: {:?}",
        saved(field)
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
fn saved_densities_draw_at_start_and_slider_changes_save_live() {
    let name = "density::saved_densities_draw_at_start_and_slider_changes_save_live";
    hosted_with(MODULE, "columns", SAVED.to_owned(), name, |mut host| {
        idle(&mut host);
        assert_eq!(drawn(&host), (4.0, 6.0));

        open_popover(&mut host);
        assert_eq!(
            slider(&host, "appearance-frame"),
            ("Frame".into(), "Airy · 4 px".into(), [false, true])
        );
        assert_eq!(
            slider(&host, "appearance-content"),
            ("Content".into(), "Custom · 6 px".into(), [false, false])
        );

        focus(&mut host, "appearance-content");
        press(&mut host, Key::Right, Mods::default());
        wait_saved(&mut host, "browser_density_custom_px", 7.into());
        assert_eq!(drawn(&host), (4.0, 7.0));
        assert!(drawn_texts(&host).iter().any(|t| t == "Custom · 7 px"));

        press(&mut host, Key::PageUp, Mods::default());
        wait_saved(&mut host, "browser_density_custom_px", 11.into());
        assert_eq!(drawn(&host).1, 11.0);
        assert_eq!(saved("browser_density"), Some("custom".into()));

        focus(&mut host, "appearance-content-snap-0");
        press(&mut host, Key::Enter, Mods::default());
        wait_saved(&mut host, "browser_density", "compact".into());
        assert_eq!(drawn(&host), (4.0, 4.0));
        assert_eq!(
            slider(&host, "appearance-content"),
            ("Content".into(), "Compact · 4 px".into(), [true, false])
        );
        assert!(drawn_texts(&host).iter().any(|t| t == "Compact · 4 px"));
    });
}

#[test]
fn multi_window_density_syncs_live_and_preserves_active_drag() {
    let name = "density::multi_window_density_syncs_live_and_preserves_active_drag";
    hosted_with(MODULE, "columns", COMPACT.to_owned(), name, |mut first| {
        let mut second = Offscreen::new(first.ui(), shell::share_settings(first.app()));
        idle(&mut first);
        idle(&mut second);
        open_popover(&mut first);
        open_popover(&mut second);
        assert_eq!(drawn(&first), (0.0, 4.0));

        // Grab Frame knob in Window A without moving while Window B switches both to Airy.
        let (kx, ky) = knob_center(&first, "appearance-frame-knob");
        first.runtime().pointer_move(kx, ky);
        first.runtime().pointer_down(kx, ky);
        idle(&mut first);

        focus(&mut second, "appearance-frame-snap-1");
        press(&mut second, Key::Enter, Mods::default());
        focus(&mut second, "appearance-content-snap-1");
        press(&mut second, Key::Enter, Mods::default());
        idle(&mut first);

        // Non-dragged Content syncs immediately; actively dragged Frame stays at Compact.
        assert_eq!(
            slider(&first, "appearance-content"),
            ("Content".into(), "Airy · 8 px".into(), [false, true])
        );
        assert_eq!(
            slider(&first, "appearance-frame"),
            ("Frame".into(), "Compact · 0 px".into(), [true, false])
        );

        // Releasing reconciles Frame to Airy and clears stale Compact labels.
        first.runtime().pointer_up(kx, ky);
        idle(&mut first);
        assert_eq!(drawn(&first), (4.0, 8.0));
        assert_eq!(
            slider(&first, "appearance-frame"),
            ("Frame".into(), "Airy · 4 px".into(), [false, true])
        );
        let shown = drawn_texts(&first);
        assert!(shown.iter().any(|t| t == "Airy · 4 px"));
        assert!(!shown.iter().any(|t| t == "Compact · 0 px"));

        // Custom step from Window B updates Window A's open popover live.
        focus(&mut second, "appearance-content");
        press(&mut second, Key::Right, Mods::default());
        idle(&mut first);
        assert_eq!(drawn(&first), (4.0, 9.0));
        assert_eq!(
            slider(&first, "appearance-content"),
            ("Content".into(), "Custom · 9 px".into(), [false, false])
        );
        assert!(drawn_texts(&first).iter().any(|t| t == "Custom · 9 px"));
    });
}
