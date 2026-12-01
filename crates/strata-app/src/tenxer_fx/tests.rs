// SPDX-License-Identifier: MIT

use rune::{Key, KeyEvent, Mods, Tx};
use rune_fx::{ElectricStyle, FireStyle, Fx};
use serde_json::Value;
use strata_core::model::Location;

use super::*;
use crate::{
    App,
    host::offscreen::Offscreen,
    shell,
    test_support::{
        PATIENCE, folder_of, hosted, send_key,
        view::{all, hosted_with, idle},
    },
};

const MODULE: &str = "tenxer_fx::tests";

fn toggle_tenxer(host: &mut Offscreen) {
    send_key(
        host,
        KeyEvent {
            key: Key::Command('m'),
            mods: Mods {
                ctrl: true,
                cmd: true,
                shift: true,
                ..Mods::default()
            },
        },
    );
    idle(host);
}

fn overlay_mounted(host: &Offscreen) -> bool {
    host.elements()
        .iter()
        .any(|el| !el.exiting && el.key.as_deref() == Some(OVERLAY_KEY))
}

fn splash_card(host: &Offscreen) -> Option<rune::ElementInfo> {
    host.elements()
        .into_iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(plasma_splash::SPLASH_CARD_KEY))
}

fn assert_full_opacity(card: &rune::ElementInfo, context: &str) {
    assert!(
        (card.opacity - 1.0).abs() < 1e-4 && (card.layer_opacity - 1.0).abs() < 1e-4,
        "{context}: static splash card must render at full opacity (opacity={}, layer_opacity={})",
        card.opacity,
        card.layer_opacity,
    );
}

fn open_and_focus(host: &mut Offscreen) -> tempfile::TempDir {
    let folder = folder_of(&["alpha.txt", "beta.txt", "gamma.txt"]);
    host.app().open(Location::local(folder.path()));
    assert!(host.run_until(PATIENCE, |h| {
        h.app().browser().column_entry_counts(0).is_some()
    }));
    idle(host);
    host.runtime().update(|app: &mut App, tx: &mut Tx| {
        let view = shell::view_focus(app).expect("a view").to_owned();
        tx.focus(view, true);
    });
    idle(host);
    folder
}

fn node_bounds(tree: &Value, key: &str) -> Option<[f32; 4]> {
    let nodes = all(tree, &|n| n["key"] == key);
    let b = &nodes.first()?["bounds"];
    #[expect(clippy::cast_possible_truncation, reason = "window points")]
    Some([
        b[0].as_f64()? as f32,
        b[1].as_f64()? as f32,
        b[2].as_f64()? as f32,
        b[3].as_f64()? as f32,
    ])
}

#[test]
fn entering_tenxer_mode_starts_plasma_splash_and_auto_unmounts_on_completion() {
    hosted(
        MODULE,
        "entering_tenxer_mode_starts_plasma_splash_and_auto_unmounts_on_completion",
        |mut host| {
            let _folder = open_and_focus(&mut host);
            assert!(!is_active(host.app()));
            assert!(!overlay_mounted(&host));

            toggle_tenxer(&mut host);
            assert!(shell::preferences(host.app()).tenxer_mode);
            assert!(is_active(host.app()));
            assert!(overlay_mounted(&host));

            // Advance virtual clock smoothly — 1.68 s plasma splash finishes & unmounts cleanly.
            let mut stepped = 0.0;
            while is_active(host.app()) && stepped < 2.2 {
                host.runtime().frame(0.032);
                stepped += 0.032;
            }
            assert!(
                !is_active(host.app()),
                "FX must finish within 2.2 s (stepped {stepped:.3}s)"
            );
            assert!(!overlay_mounted(&host), "FX overlay must unmount cleanly");
            assert!(
                host.app().tenxer_fx.splash_pixels.is_none(),
                "completed splash must release its Pixels handle"
            );

            // Turning 10xer mode off and back on, then off mid-flight cancels immediately.
            toggle_tenxer(&mut host);
            assert!(!shell::preferences(host.app()).tenxer_mode);
            toggle_tenxer(&mut host);
            assert!(is_active(host.app()));
            assert!(overlay_mounted(&host));
            toggle_tenxer(&mut host);
            assert!(!shell::preferences(host.app()).tenxer_mode);
            assert!(!is_active(host.app()));
            assert!(!overlay_mounted(&host));
            assert!(host.app().tenxer_fx.splash_pixels.is_none());
        },
    );
}

#[test]
fn starting_already_in_tenxer_mode_does_not_trigger_activation_fx() {
    hosted_with(
        MODULE,
        "columns",
        "tenxer_mode = true\n".to_owned(),
        "starting_already_in_tenxer_mode_does_not_trigger_activation_fx",
        |mut host| {
            idle(&mut host);
            assert!(shell::preferences(host.app()).tenxer_mode);
            assert!(!is_active(host.app()));
            assert!(!overlay_mounted(&host));
        },
    );
}

#[derive(Clone, Copy, Debug)]
enum StaticMotionMode {
    AnimationsDisabled,
    SystemReducedMotion,
}

fn assert_static_splash_lifecycle(test_name: &str, mode: StaticMotionMode) {
    hosted(MODULE, test_name, |mut host| {
        let _folder = open_and_focus(&mut host);

        match mode {
            StaticMotionMode::AnimationsDisabled => {
                host.runtime().update(|app, _| {
                    shell::disable_animations(app);
                });
                idle(&mut host);
            }
            StaticMotionMode::SystemReducedMotion => {
                host.runtime().set_system_reduced_motion(true);
                idle(&mut host);
            }
        }
        assert!(!host.app().look.animations);

        // Drain short startup wakes (loading spinner / grace timers left queued from opening the
        // initial folder) so `wake_deadline()` below reflects the static splash dismissal wake.
        host.runtime().frame(0.25);
        idle(&mut host);

        // Toggling 10xer mode ON mounts the static splash card at full opacity with zero shader
        // layers and schedules a single wake for the 1.5 s static duration (no 60 fps spin).
        toggle_tenxer(&mut host);
        assert!(shell::preferences(host.app()).tenxer_mode);
        assert!(is_active(host.app()));
        assert!(overlay_mounted(&host));
        let overlay = host
            .elements()
            .into_iter()
            .find(|el| !el.exiting && el.key.as_deref() == Some(OVERLAY_KEY))
            .expect("static overlay element");
        assert!(overlay.inert, "static splash overlay must be inert");
        let card = splash_card(&host).expect("static splash card must mount on enable");
        assert_full_opacity(&card, "on enable");
        assert!(
            active_fx_slots(&mut host).is_empty(),
            "static splash must emit zero plasma/electric shader slots"
        );
        let wake = host
            .runtime_ref()
            .wake_deadline()
            .expect("static splash must schedule a dismissal wake");
        let remaining = wake - host.runtime_ref().clock;
        assert!(
            remaining > FRAME_STEP_SECS * 10.0 && remaining <= STATIC_DURATION_SECS + 0.05,
            "static splash must schedule a single ~1.5 s wake instead of 60 fps ticks (got {remaining:.4}s)"
        );

        // Stepping 0.5 s mid-display does not spin animations, keeps the card at full opacity
        // with zero shader slots, and keeps targeting the exact same 1.5 s dismissal deadline.
        let step = (remaining * 0.4).min(0.5);
        let animating = host.runtime().frame(step);
        assert!(!animating, "static splash must not spin animation frames");
        assert!(is_active(host.app()));
        let mid_card = splash_card(&host).expect("static splash card stays mounted mid-display");
        assert_full_opacity(&mid_card, "mid-display");
        assert!(active_fx_slots(&mut host).is_empty());
        let mid_wake = host
            .runtime_ref()
            .wake_deadline()
            .expect("remaining dismissal wake");
        assert!(
            (mid_wake - wake).abs() < 1e-4,
            "static splash must keep targeting the original 1.5 s deadline (initial={wake:.4}, mid={mid_wake:.4})"
        );

        // Still mounted just before 1.5 s, then unmounts cleanly and releases Pixels after 1.5 s.
        let before_end = (mid_wake - host.runtime_ref().clock - 0.05).max(0.0);
        if before_end > 0.0 {
            assert!(!host.runtime().frame(before_end));
            assert!(is_active(host.app()));
            let late_card = splash_card(&host).expect("static splash still mounted before 1.5 s");
            assert_full_opacity(&late_card, "just before dismissal");
        }
        host.runtime().frame(0.10);
        assert!(
            !is_active(host.app()),
            "static splash must finish after {STATIC_DURATION_SECS} s"
        );
        assert!(!overlay_mounted(&host));
        assert!(splash_card(&host).is_none());
        assert!(
            host.app().tenxer_fx.splash_pixels.is_none(),
            "completed static splash must release its Pixels handle"
        );
        assert!(active_fx_slots(&mut host).is_empty());

        // Toggling 10xer mode OFF mid-display cancels and unmounts the static splash immediately.
        toggle_tenxer(&mut host);
        assert!(!shell::preferences(host.app()).tenxer_mode);
        toggle_tenxer(&mut host);
        assert!(is_active(host.app()));
        assert!(splash_card(&host).is_some());
        host.runtime().frame(0.2);
        assert!(is_active(host.app()));
        toggle_tenxer(&mut host);
        assert!(!shell::preferences(host.app()).tenxer_mode);
        assert!(!is_active(host.app()));
        assert!(!overlay_mounted(&host));
        assert!(splash_card(&host).is_none());
        assert!(host.app().tenxer_fx.splash_pixels.is_none());

        // Even if look.animations is overridden on, Cx reduced motion still holds the static path.
        if matches!(mode, StaticMotionMode::SystemReducedMotion) {
            shell::set_animations_allowed(host.app_mut(), true);
            idle(&mut host);
            assert!(host.app().look.animations);
            toggle_tenxer(&mut host);
            assert!(is_active(host.app()));
            let card = splash_card(&host).expect("reduced motion mounts static card");
            assert_full_opacity(&card, "reduced motion with look.animations override");
            assert!(active_fx_slots(&mut host).is_empty());
            let wake = host
                .runtime_ref()
                .wake_deadline()
                .expect("reduced motion static wake");
            let rem = wake - host.runtime_ref().clock;
            assert!(
                rem > FRAME_STEP_SECS * 10.0 && rem <= STATIC_DURATION_SECS + 0.05,
                "reduced motion static splash must not spin 60 fps ticks (got {rem:.4}s)"
            );
            toggle_tenxer(&mut host);
            assert!(!is_active(host.app()));
            assert!(splash_card(&host).is_none());
        }
    });
}

#[test]
fn disabled_animations_show_static_splash_without_spinning() {
    assert_static_splash_lifecycle(
        "disabled_animations_show_static_splash_without_spinning",
        StaticMotionMode::AnimationsDisabled,
    );
}

#[test]
fn system_reduced_motion_shows_static_splash_without_spinning() {
    assert_static_splash_lifecycle(
        "system_reduced_motion_shows_static_splash_without_spinning",
        StaticMotionMode::SystemReducedMotion,
    );
}

#[test]
fn disabling_animations_mid_flight_switches_active_splash_to_static_card() {
    hosted(
        MODULE,
        "disabling_animations_mid_flight_switches_active_splash_to_static_card",
        |mut host| {
            let _folder = open_and_focus(&mut host);

            toggle_tenxer(&mut host);
            for _ in 0..12 {
                host.runtime().frame(0.02);
            }
            assert!(is_active(host.app()));
            assert!(!active_fx_slots(&mut host).is_empty());

            // Disabling animations mid-flight strips shader slots and holds the static card
            // until the 1.5 s mark without 60 fps ticks.
            host.runtime().update(|app, _| {
                shell::disable_animations(app);
            });
            idle(&mut host);
            assert!(is_active(host.app()));
            assert!(overlay_mounted(&host));
            let card = splash_card(&host).expect("static card remains mounted after motion off");
            assert_full_opacity(&card, "after disabling animations mid-flight");
            assert!(
                active_fx_slots(&mut host).is_empty(),
                "disabling animations mid-flight must drop all shader slots"
            );

            host.runtime().frame(1.3);
            assert!(!is_active(host.app()));
            assert!(!overlay_mounted(&host));
            assert!(splash_card(&host).is_none());
            assert!(host.app().tenxer_fx.splash_pixels.is_none());
        },
    );
}

#[test]
fn active_fx_overlay_never_blocks_keyboard_or_pointer_input_underneath() {
    hosted(
        MODULE,
        "active_fx_overlay_never_blocks_keyboard_or_pointer_input_underneath",
        |mut host| {
            let _folder = open_and_focus(&mut host);
            host.app().browser().select(0, 0);
            idle(&mut host);

            // Enter 10x mode and verify overlay is mounted and inert.
            toggle_tenxer(&mut host);
            assert!(is_active(host.app()));
            assert!(overlay_mounted(&host));
            let overlay_info = host
                .elements()
                .into_iter()
                .find(|el| el.key.as_deref() == Some(OVERLAY_KEY))
                .expect("overlay element");
            assert!(overlay_info.inert, "FX overlay must be inert");

            // While the FX overlay is mid-flight, 10x keyboard navigation (`j`) works normally.
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Text("j".into()),
                    mods: Mods::default(),
                },
            );
            idle(&mut host);
            assert_eq!(
                host.app().browser().focused_entry().map(|e| e.display_name),
                Some("beta.txt".to_owned()),
                "10x keyboard navigation must pass through active FX overlay"
            );

            // Clicking a row underneath the active FX overlay selects it normally.
            let tree = host.tree();
            let gamma = all(&tree, &|n| n["name"] == "gamma.txt");
            let bounds = &gamma.first().expect("gamma.txt row")["bounds"];
            #[expect(clippy::cast_possible_truncation, reason = "window points")]
            let (cx, cy) = (
                (bounds[0].as_f64().unwrap() + bounds[2].as_f64().unwrap() * 0.5) as f32,
                (bounds[1].as_f64().unwrap() + bounds[3].as_f64().unwrap() * 0.5) as f32,
            );
            assert!(
                is_active(host.app()),
                "FX still active before pointer click"
            );
            host.runtime().pointer_move(cx, cy);
            host.runtime().pointer_down(cx, cy);
            host.turn();
            host.runtime().pointer_up(cx, cy);
            idle(&mut host);
            assert_eq!(
                host.app().browser().focused_entry().map(|e| e.display_name),
                Some("gamma.txt".to_owned()),
                "pointer clicks must reach file rows underneath active FX overlay"
            );
        },
    );
}

#[test]
fn settings_tenxer_switch_triggers_plasma_splash_and_has_no_effect_picker() {
    hosted(
        MODULE,
        "settings_tenxer_switch_triggers_plasma_splash_and_has_no_effect_picker",
        |mut host| {
            // Open Settings via Ctrl+,
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Text(",".into()),
                    mods: Mods {
                        ctrl: true,
                        ..Mods::default()
                    },
                },
            );
            idle(&mut host);
            assert!(host.app().settings_dialog.is_open());

            // The temporary trial effect picker and preview button are no longer mounted.
            for removed_key in [
                "settings-choice-tenxer-fx-toggle",
                "settings-tenxer-fx-preview",
            ] {
                assert!(
                    !host
                        .elements()
                        .iter()
                        .any(|el| !el.exiting && el.key.as_deref() == Some(removed_key)),
                    "{removed_key} must not mount on General page"
                );
            }

            // Enabling 10xer mode in Settings triggers the plasma splash automatically.
            click_settings_control(&mut host, "settings-switch-tenxer");
            assert!(shell::preferences(host.app()).tenxer_mode);
            assert!(is_active(host.app()));
            assert!(overlay_mounted(&host));

            // Disabling 10xer mode cancels the active splash immediately.
            click_settings_control(&mut host, "settings-switch-tenxer");
            assert!(!shell::preferences(host.app()).tenxer_mode);
            assert!(!is_active(host.app()));
            assert!(!overlay_mounted(&host));
            assert!(host.app().tenxer_fx.splash_pixels.is_none());
        },
    );
}

fn active_fx_slots(host: &mut Offscreen) -> Vec<crate::fx::DecodedSlot> {
    let rt = host.runtime();
    crate::fx::collect_slots(&rt.instances, &rt.marks, Some(&rt.state.look))
}

#[test]
fn plasma_splash_mounts_artwork_and_effect_slots_then_unmounts_to_zero() {
    hosted(
        MODULE,
        "plasma_splash_mounts_artwork_and_effect_slots_then_unmounts_to_zero",
        |mut host| {
            let _folder = open_and_focus(&mut host);

            // At rest: zero KIND_EFFECT slots and no splash GPU texture allocated.
            assert!(active_fx_slots(&mut host).is_empty());
            assert!(host.app().tenxer_fx.splash_pixels.is_none());

            // Trigger plasma splash and step into the entrance lightning slam (~0.24 s).
            host.runtime().update(|app, tx| {
                trigger(app, tx);
            });
            for _ in 0..12 {
                host.runtime().frame(0.02);
            }
            assert!(is_active(host.app()));
            assert!(overlay_mounted(&host));
            assert!(
                host.elements()
                    .iter()
                    .any(|el| !el.exiting
                        && el.key.as_deref() == Some(plasma_splash::SPLASH_CARD_KEY)),
                "splash artwork card must mount while plasma splash is active"
            );
            let initial_sig = host
                .app()
                .tenxer_fx
                .splash_pixels
                .as_ref()
                .expect("splash Pixels cached during playback")
                .signature();

            let slam_slots = active_fx_slots(&mut host);
            assert!(
                slam_slots.iter().any(|s| matches!(
                    s.layer.fx,
                    Fx::Fire(p) if p.style == FireStyle::Border && p.swirl > 0.0
                )),
                "plasma splash must emit a swirling plasma border slot"
            );
            assert!(
                slam_slots.iter().any(|s| matches!(
                    s.layer.fx,
                    Fx::Electric(p) if p.style == ElectricStyle::Border
                )),
                "plasma splash must emit an overload electric border slot"
            );
            assert!(
                slam_slots.iter().any(|s| matches!(
                    s.layer.fx,
                    Fx::Electric(p) if p.style == ElectricStyle::Charged
                )),
                "plasma splash must emit a charged window perimeter slot"
            );
            assert!(
                slam_slots.iter().any(|s| matches!(
                    s.layer.fx,
                    Fx::Electric(p) if matches!(p.style, ElectricStyle::Arc { .. })
                )),
                "plasma splash must emit forking corner lightning arc slots"
            );
            assert!(
                slam_slots.iter().all(|s| s.layer.is_animating()),
                "every active plasma splash slot must animate"
            );

            // Stepping further reuses the exact same cached Pixels handle (zero re-uploads).
            host.runtime().frame(0.04);
            assert_eq!(
                host.app()
                    .tenxer_fx
                    .splash_pixels
                    .as_ref()
                    .map(Pixels::signature),
                Some(initial_sig),
                "splash Pixels must stay cached across animation frames"
            );

            // Step to completion: overlay unmounts, slots drop to 0, and Pixels is released.
            let mut stepped = 0.28;
            while is_active(host.app()) && stepped < 2.2 {
                host.runtime().frame(0.04);
                stepped += 0.04;
            }
            assert!(
                !is_active(host.app()),
                "plasma splash must finish within 2.2 s"
            );
            assert!(!overlay_mounted(&host));
            assert!(
                active_fx_slots(&mut host).is_empty(),
                "completed plasma splash must emit zero effect slots"
            );
            assert!(
                host.app().tenxer_fx.splash_pixels.is_none(),
                "completed plasma splash must release its Pixels handle"
            );

            // Disabled animations mounts the static card with zero shader slots and cleans up at 1.5 s.
            host.runtime().update(|app, tx| {
                shell::disable_animations(app);
                trigger(app, tx);
            });
            idle(&mut host);
            assert!(is_active(host.app()));
            assert!(overlay_mounted(&host));
            let static_card = splash_card(&host).expect("static splash card must mount");
            assert_full_opacity(&static_card, "direct trigger with animations disabled");
            assert!(active_fx_slots(&mut host).is_empty());
            assert!(host.app().tenxer_fx.splash_pixels.is_some());
            host.runtime().frame(STATIC_DURATION_SECS + 0.05);
            assert!(!is_active(host.app()));
            assert!(!overlay_mounted(&host));
            assert!(host.app().tenxer_fx.splash_pixels.is_none());
        },
    );
}

fn click_settings_control(host: &mut Offscreen, key: &str) {
    assert!(
        host.run_until(PATIENCE, |h| {
            h.elements()
                .iter()
                .any(|el| !el.exiting && el.key.as_deref() == Some(key))
        }),
        "{key} mounted"
    );
    for _ in 0..24 {
        let tree = host.tree();
        let rect = node_bounds(&tree, key).expect("control bounds");
        let pane = node_bounds(&tree, "settings-page");
        let visible = rect[2] > 0.0
            && rect[3] > 0.0
            && pane.is_none_or(|p| rect[1] >= p[1] && rect[1] + rect[3] <= p[1] + p[3]);
        if visible || key.contains("-opt-") {
            let cx = rect[0] + rect[2] * 0.5;
            let cy = rect[1] + rect[3] * 0.5;
            host.runtime().pointer_move(cx, cy);
            host.runtime().pointer_down(cx, cy);
            host.turn();
            host.runtime().pointer_up(cx, cy);
            idle(host);
            return;
        }
        let [px, py, pw, ph] = pane.expect("settings-page pane");
        let dy = if rect[1] < py { 160.0 } else { -160.0 };
        host.runtime().wheel(px + pw - 8.0, py + ph * 0.5, dy);
        idle(host);
    }
    panic!("{key} never became clickable");
}
