// SPDX-License-Identifier: MIT

use rune::{Key, KeyEvent, Mods, Tx};
use rune_fx::{ElectricStyle, FireStyle, Fx};
use strata_core::model::Location;

use super::*;
use crate::{
    App,
    host::offscreen::Offscreen,
    shell,
    startup::{UiThread, load_settings},
    test_support::{
        PATIENCE, folder_of, in_own_process, send_key,
        view::{all, idle},
    },
};

const MODULE: &str = "tenxer_fx::tests";

fn toggle(h: &mut Offscreen) {
    let mut m = Mods::default();
    (m.ctrl, m.cmd, m.shift) = (true, true, true);
    send_key(
        h,
        KeyEvent {
            key: Key::Command('m'),
            mods: m,
        },
    );
    idle(h);
}
fn find_el(h: &Offscreen, key: &str) -> Option<rune::ElementInfo> {
    h.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
}
fn full_opacity(c: &rune::ElementInfo) -> bool {
    (c.opacity - 1.0).abs() < 1e-4 && (c.layer_opacity - 1.0).abs() < 1e-4
}
fn fx_slots(h: &mut Offscreen) -> Vec<crate::fx::DecodedSlot> {
    let rt = h.runtime();
    crate::fx::collect_slots(&rt.instances, &rt.marks, Some(&rt.state.look))
}
fn tap(h: &mut Offscreen, key: Key, mods: Mods) {
    send_key(h, KeyEvent { key, mods });
    idle(h);
}

#[test]
fn plasma_and_static_splash_lifecycle_passthrough_settings_and_reduced_motion() {
    in_own_process(
        &format!(
            "{MODULE}::plasma_and_static_splash_lifecycle_passthrough_settings_and_reduced_motion"
        ),
        &[],
        || {
            let ui = UiThread::claim().expect("UI thread");
            let cfg = strata_core::storage::config_directory().join("settings.toml");
            std::fs::create_dir_all(cfg.parent().unwrap()).unwrap();

            // 1. Starting already in 10xer triggers no FX.
            {
                std::fs::write(&cfg, "browser_mode = \"columns\"\ntenxer_mode = true\n").unwrap();
                let mut h = Offscreen::new(ui, load_settings());
                idle(&mut h);
                assert!(shell::preferences(h.app()).tenxer_mode && !is_active(h.app()));
            }

            // 2. Plasma splash: shader slots, Pixels cache, input passthrough, completion & cancel, Settings switch.
            std::fs::write(&cfg, "browser_mode = \"columns\"\ntenxer_mode = false\n").unwrap();
            let mut h = Offscreen::new(ui, load_settings());
            let folder = folder_of(&["alpha.txt", "beta.txt", "gamma.txt"]);
            h.app().open(Location::local(folder.path()));
            assert!(h.run_until(PATIENCE, |h| {
                h.app().browser().column_entry_counts(0).is_some()
            }));
            idle(&mut h);
            h.runtime().update(|a: &mut App, tx: &mut Tx| {
                tx.focus(shell::view_focus(a).unwrap().to_owned(), true)
            });
            idle(&mut h);
            h.app().browser().select(0, 0);
            idle(&mut h);

            toggle(&mut h);
            assert!(is_active(h.app()) && find_el(&h, OVERLAY_KEY).unwrap().inert);
            for _ in 0..12 {
                h.runtime().frame(0.02);
            }
            let sig = h
                .app()
                .tenxer_fx
                .splash_pixels
                .as_ref()
                .unwrap()
                .signature();
            let slots = fx_slots(&mut h);
            assert!(slots.iter().any(|s| matches!(s.layer.fx, Fx::Fire(p) if p.style == FireStyle::Border && p.swirl > 0.0)));
            assert!(slots.iter().any(
                |s| matches!(s.layer.fx, Fx::Electric(p) if p.style == ElectricStyle::Border)
            ));
            assert!(slots.iter().any(
                |s| matches!(s.layer.fx, Fx::Electric(p) if p.style == ElectricStyle::Charged)
            ));
            assert!(slots.iter().any(|s| matches!(s.layer.fx, Fx::Electric(p) if matches!(p.style, ElectricStyle::Arc { .. }))));

            h.runtime().frame(0.04);
            assert_eq!(
                h.app()
                    .tenxer_fx
                    .splash_pixels
                    .as_ref()
                    .map(Pixels::signature),
                Some(sig)
            );
            tap(&mut h, Key::Text("j".into()), Mods::default());
            assert_eq!(
                h.app().browser().focused_entry().map(|e| e.display_name),
                Some("beta.txt".into())
            );

            let t = h.tree();
            let b = &all(&t, &|n| n["name"] == "gamma.txt")[0]["bounds"];
            #[expect(clippy::cast_possible_truncation, reason = "window points")]
            let (cx, cy) = (
                (b[0].as_f64().unwrap() + b[2].as_f64().unwrap() * 0.5) as f32,
                (b[1].as_f64().unwrap() + b[3].as_f64().unwrap() * 0.5) as f32,
            );
            h.runtime().pointer_move(cx, cy);
            h.runtime().pointer_down(cx, cy);
            h.turn();
            h.runtime().pointer_up(cx, cy);
            idle(&mut h);
            assert_eq!(
                h.app().browser().focused_entry().map(|e| e.display_name),
                Some("gamma.txt".into())
            );

            let mut dt = 0.0;
            while is_active(h.app()) && dt < 2.2 {
                h.runtime().frame(0.04);
                dt += 0.04;
            }
            assert!(
                !is_active(h.app())
                    && fx_slots(&mut h).is_empty()
                    && h.app().tenxer_fx.splash_pixels.is_none()
            );

            toggle(&mut h);
            toggle(&mut h);
            assert!(is_active(h.app()));
            toggle(&mut h);
            assert!(!is_active(h.app()));

            let ctrl = Mods {
                ctrl: true,
                ..Default::default()
            };
            tap(&mut h, Key::Text(",".into()), ctrl);
            h.runtime()
                .update(|_, tx| tx.focus("settings-switch-tenxer", true));
            idle(&mut h);
            tap(&mut h, Key::Text(" ".into()), Mods::default());
            assert!(is_active(h.app()));
            tap(&mut h, Key::Text(" ".into()), Mods::default());
            assert!(!is_active(h.app()));
            tap(&mut h, Key::Escape, Mods::default());

            // 3. Static splash: animations disabled, system reduced motion override, mid-flight disable.
            h.runtime().update(|a, _| shell::disable_animations(a));
            h.runtime().frame(2.0);
            idle(&mut h);
            toggle(&mut h);
            assert!(full_opacity(
                &find_el(&h, plasma_splash::SPLASH_CARD_KEY).unwrap()
            ));
            assert!(fx_slots(&mut h).is_empty());
            let wake = h.runtime_ref().wake_deadline().unwrap();
            let rem = wake - h.runtime_ref().clock;
            assert!(rem > FRAME_STEP_SECS * 10.0 && rem <= STATIC_DURATION_SECS + 0.05);
            assert!(!h.runtime().frame((rem * 0.4).min(0.5)));
            h.runtime().frame(STATIC_DURATION_SECS);
            assert!(!is_active(h.app()) && h.app().tenxer_fx.splash_pixels.is_none());
            toggle(&mut h);

            h.runtime().set_system_reduced_motion(true);
            shell::set_animations_allowed(h.app_mut(), true);
            idle(&mut h);
            toggle(&mut h);
            assert!(
                full_opacity(&find_el(&h, plasma_splash::SPLASH_CARD_KEY).unwrap())
                    && fx_slots(&mut h).is_empty()
            );
            toggle(&mut h);

            h.runtime().set_system_reduced_motion(false);
            idle(&mut h);
            toggle(&mut h);
            for _ in 0..12 {
                h.runtime().frame(0.02);
            }
            assert!(!fx_slots(&mut h).is_empty());
            h.runtime().update(|a, _| shell::disable_animations(a));
            idle(&mut h);
            assert!(is_active(h.app()) && fx_slots(&mut h).is_empty());
            h.runtime().frame(1.3);
            assert!(!is_active(h.app()));
        },
    );
}
