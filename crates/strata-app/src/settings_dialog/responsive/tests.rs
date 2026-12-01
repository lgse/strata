// SPDX-License-Identifier: MIT

use rune::{Key, KeyEvent, Mods};
use strata_desktop::settings::TextSize;

use super::{COMPACT_RAIL_WIDTH, RAIL_WIDTH, ResponsiveLayout};
use crate::{
    host::offscreen::Offscreen,
    shell,
    startup::{self, UiThread},
    test_support::{PATIENCE, in_own_process, send_key, view::idle},
};

const MODULE: &str = "settings_dialog::responsive::tests";

#[test]
fn text_scale_shifts_compact_breakpoints_and_rejects_invalid_factors() {
    let m = 24.0;
    let d = TextSize::DEFAULT;
    let s16 = TextSize::new(16);
    for (w, size, scale, nav, content, narrow) in [
        (1300, d, 1.0, false, false, false),
        (1300, d, 1.25, false, true, false),
        (1300, d, 1.5, true, true, false),
        (1297, d, 1.0, false, true, false),
        (1298, d, 1.0, false, false, false),
        (950, d, 1.0, false, true, false),
        (950, d, 1.25, true, true, false),
        (950, d, 1.5, true, true, true),
        (1300, s16, 1.0, false, true, false),
        (1300, s16, 1.25, true, true, false),
    ] {
        let l = ResponsiveLayout::from_dimensions(Some(w), m, size, scale);
        let rail = if nav { COMPACT_RAIL_WIDTH } else { RAIL_WIDTH };
        assert_eq!(
            (
                l.compact_nav,
                l.compact_content,
                l.narrow_controls,
                l.rail_width()
            ),
            (nav, content, narrow, rail),
            "w={w} size={size:?} scale={scale}"
        );
    }

    let wide = ResponsiveLayout::from_dimensions(Some(1300), m, d, 1.0);
    for bad in [
        0.0_f32,
        -0.0,
        -1.0,
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
    ] {
        assert_eq!(
            ResponsiveLayout::from_dimensions(Some(1300), m, d, bad),
            wide
        );
    }
}

#[test]
fn responsive_layout_for_app_updates_live_when_system_text_scale_changes() {
    in_own_process(
        &format!("{MODULE}::responsive_layout_for_app_updates_live_when_system_text_scale_changes"),
        &[],
        || {
            let mut host = Offscreen::sized(
                UiThread::claim().unwrap(),
                startup::load_settings(),
                (1300.0, 800.0),
            );
            idle(&mut host);
            assert_eq!(shell::text_scale(host.app()), 1.0);

            for (scale, nav, content) in [(1.25, false, true), (1.5, true, true)] {
                host.runtime().set_system_text_scale(scale);
                assert!(host.run_until(PATIENCE, |h| {
                    let l = ResponsiveLayout::for_app(h.app());
                    shell::text_scale(h.app()) == scale
                        && l.compact_nav == nav
                        && l.compact_content == content
                }));
            }

            // Open Settings + compact search popover at 1.5x, then drop back to 1.0x.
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
            host.app_mut().settings_dialog.search_popover_open = true;

            host.runtime().set_system_text_scale(1.0);
            assert!(host.run_until(PATIENCE, |h| {
                let l = ResponsiveLayout::for_app(h.app());
                shell::text_scale(h.app()) == 1.0
                    && !l.compact_nav
                    && !l.compact_content
                    && !h.app().settings_dialog.search_popover_open
            }));
        },
    );
}
