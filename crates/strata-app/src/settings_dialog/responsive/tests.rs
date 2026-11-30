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
    let margin = 24.0;

    // 1300 px window (1250 px full dialog): spacious at 1.0, compact content at 1.25, compact nav at 1.5.
    let wide_100 = ResponsiveLayout::from_dimensions(Some(1300), margin, TextSize::DEFAULT, 1.0);
    let wide_125 = ResponsiveLayout::from_dimensions(Some(1300), margin, TextSize::DEFAULT, 1.25);
    let wide_150 = ResponsiveLayout::from_dimensions(Some(1300), margin, TextSize::DEFAULT, 1.5);

    assert!(!wide_100.compact_nav);
    assert!(!wide_100.compact_content);
    assert!(!wide_100.narrow_controls);
    assert_eq!(wide_100.rail_width(), RAIL_WIDTH);

    assert!(!wide_125.compact_nav);
    assert!(wide_125.compact_content);
    assert!(!wide_125.narrow_controls);
    assert!(wide_125.logical_width < wide_100.logical_width);

    assert!(wide_150.compact_nav);
    assert!(wide_150.compact_content);
    assert!(!wide_150.narrow_controls);
    assert_eq!(wide_150.rail_width(), COMPACT_RAIL_WIDTH);
    assert!(wide_150.logical_width < wide_125.logical_width);

    // COMPACT_CONTENT_BREAKPOINT matches DIALOG_WIDTH (1250 px): 1297 px window (1249 px dialog)
    // is compact_content, while 1298 px window (1250 px dialog) is inline.
    let just_below = ResponsiveLayout::from_dimensions(Some(1297), margin, TextSize::DEFAULT, 1.0);
    let at_breakpoint =
        ResponsiveLayout::from_dimensions(Some(1298), margin, TextSize::DEFAULT, 1.0);
    assert!(just_below.compact_content && !just_below.compact_nav && !just_below.narrow_controls);
    assert!(!at_breakpoint.compact_content && !at_breakpoint.compact_nav);

    // 950 px window (902 px dialog): non-compact nav at 1.0, compact nav at 1.25, narrow controls at 1.5.
    let mid_100 = ResponsiveLayout::from_dimensions(Some(950), margin, TextSize::DEFAULT, 1.0);
    let mid_125 = ResponsiveLayout::from_dimensions(Some(950), margin, TextSize::DEFAULT, 1.25);
    let mid_150 = ResponsiveLayout::from_dimensions(Some(950), margin, TextSize::DEFAULT, 1.5);

    assert!(!mid_100.compact_nav);
    assert!(mid_100.compact_content);
    assert!(!mid_100.narrow_controls);

    assert!(mid_125.compact_nav);
    assert!(mid_125.compact_content);
    assert!(!mid_125.narrow_controls);

    assert!(mid_150.compact_nav);
    assert!(mid_150.compact_content);
    assert!(mid_150.narrow_controls);

    // Invalid factors fall back to 1.0 cleanly.
    for invalid in [
        0.0_f32,
        -0.0,
        -1.0,
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
    ] {
        let fallback =
            ResponsiveLayout::from_dimensions(Some(1300), margin, TextSize::DEFAULT, invalid);
        assert_eq!(fallback, wide_100, "invalid scale {invalid:?} falls back");
    }

    // Desktop text_scale composes with Strata's own TextSize preference.
    let large_text_100 =
        ResponsiveLayout::from_dimensions(Some(1300), margin, TextSize::new(16), 1.0);
    let large_text_125 =
        ResponsiveLayout::from_dimensions(Some(1300), margin, TextSize::new(16), 1.25);
    assert!(!large_text_100.compact_nav);
    assert!(large_text_125.compact_nav);
    assert!(large_text_125.logical_width < large_text_100.logical_width);
}

#[test]
fn responsive_layout_for_app_updates_live_when_system_text_scale_changes() {
    in_own_process(
        &format!("{MODULE}::responsive_layout_for_app_updates_live_when_system_text_scale_changes"),
        &[],
        || {
            let ui = UiThread::claim().expect("the UI thread");
            let mut host = Offscreen::sized(ui, startup::load_settings(), (1300.0, 800.0));
            idle(&mut host);

            let at_100 = ResponsiveLayout::for_app(host.app());
            assert_eq!(shell::text_scale(host.app()), 1.0);
            assert!(!at_100.compact_nav);
            assert!(!at_100.compact_content);

            host.runtime().set_system_text_scale(1.25);
            assert!(
                host.run_until(PATIENCE, |h| {
                    let layout = ResponsiveLayout::for_app(h.app());
                    shell::text_scale(h.app()) == 1.25
                        && layout.compact_content
                        && !layout.compact_nav
                }),
                "1.25x desktop text scale triggers compact_content live"
            );

            host.runtime().set_system_text_scale(1.5);
            assert!(
                host.run_until(PATIENCE, |h| {
                    let layout = ResponsiveLayout::for_app(h.app());
                    shell::text_scale(h.app()) == 1.5
                        && layout.compact_content
                        && layout.compact_nav
                }),
                "1.5x desktop text scale triggers compact_nav live"
            );

            // Open Settings (Ctrl+,), open the compact search popover at 1.5x, then drop back to
            // 1.0x and confirm Settings closes the compact popover once compact_nav turns off.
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
            assert!(
                host.run_until(PATIENCE, |h| {
                    let layout = ResponsiveLayout::for_app(h.app());
                    shell::text_scale(h.app()) == 1.0
                        && !layout.compact_nav
                        && !layout.compact_content
                        && !h.app().settings_dialog.search_popover_open
                }),
                "returning to 1.0x restores full layout and closes compact search popover"
            );
        },
    );
}
