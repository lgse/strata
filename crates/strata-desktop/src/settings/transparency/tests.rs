// SPDX-License-Identifier: MIT

use std::{
    fs,
    future::Future,
    pin::pin,
    task::{Context, Poll, Waker},
};

use super::*;
use crate::{
    settings::{RunePreferences, SaveOutcome, load_rune, parse_preferences, settings_path},
    storage::writer,
};

#[test]
fn clamping_salvage_round_trip_and_rune_persistence() {
    let def = TransparencyPreferences::default();
    let mk = |enabled, bg, raised, frosted_glass, unfocused_multiplier| TransparencyPreferences {
        enabled,
        background_transparency: bg,
        raised_surface_transparency: raised,
        frosted_glass,
        unfocused_multiplier,
    };
    assert!(
        !def.varies_with_focus()
            && TransparencyPreferences {
                enabled: true,
                ..def
            }
            .varies_with_focus()
    );
    assert!(
        !TransparencyPreferences {
            enabled: true,
            unfocused_multiplier: 1.0,
            ..def
        }
        .varies_with_focus()
    );

    for (raw, want) in [(0, 0), (42, 42), (180, 100)] {
        assert_eq!(normalized_surface_transparency(raw), want);
    }
    for (raw, want) in [
        (-0.5, 0.0),
        (1.256, 1.26),
        (3.5, 2.0),
        (f64::NAN, DEFAULT_UNFOCUSED_TRANSPARENCY_MULTIPLIER),
        (f64::INFINITY, DEFAULT_UNFOCUSED_TRANSPARENCY_MULTIPLIER),
    ] {
        assert_eq!(normalized_unfocused_transparency_multiplier(raw), want);
    }
    let norm = mk(true, 250, 101, false, 5.0).normalized();
    assert_eq!(
        (
            norm.background_transparency,
            norm.raised_surface_transparency,
            norm.unfocused_multiplier
        ),
        (100, 100, 2.0)
    );

    let (legacy, repaired) =
        parse_transparency_preferences("mode = \"theme\"\ntheme = \"tokyo-night\"\n");
    assert!(legacy == def && repaired.is_empty());
    let orig = mk(true, 35, 20, false, 1.45);
    assert_eq!(
        serde_json::from_str::<TransparencyPreferences>(&serde_json::to_string(&orig).expect("ok"))
            .expect("ok"),
        orig
    );
    let mut table = toml::Table::new();
    orig.insert_into_table(&mut table);
    assert_eq!(
        parse_transparency_preferences(&toml::to_string(&table).expect("ok")),
        (orig, Vec::new())
    );

    let (parsed, repaired) = parse_transparency_preferences(
        "transparency_enabled = \"yes\"\nbackground_transparency = 140\nraised_surface_transparency = -5\nfrosted_glass = false\nunfocused_transparency_multiplier = 4.2\n",
    );
    assert_eq!(parsed, mk(false, 100, 0, false, 2.0));
    for key in [
        TRANSPARENCY_ENABLED_KEY,
        BACKGROUND_TRANSPARENCY_KEY,
        RAISED_SURFACE_TRANSPARENCY_KEY,
        UNFOCUSED_TRANSPARENCY_MULTIPLIER_KEY,
    ] {
        assert!(repaired.contains(&key), "{key}");
    }
    assert!(!repaired.contains(&FROSTED_GLASS_KEY));

    crate::test_support::in_own_process(
        "settings::transparency::tests::clamping_salvage_round_trip_and_rune_persistence",
        || {
            let path = settings_path();
            fs::create_dir_all(path.parent().expect("ok")).expect("ok");
            fs::write(
                &path,
                "mode = \"theme\"\ntheme = \"nord\"\ntenxer_fx = \"plasma_splash\"\n",
            )
            .expect("ok");
            let (prefs, rune, mut saving) = load_rune();
            assert!(
                saving.load_failure().is_none()
                    && prefs.theme == "nord"
                    && rune.transparency == def
            );

            let next = RunePreferences {
                transparency: mk(true, 28, 12, false, 1.5),
            };
            let commit = saving.commit_rune(&prefs, next);
            assert!(commit.changed);
            writer::settle();
            let Poll::Ready(fin) = pin!(commit.save.expect("ok").finished())
                .as_mut()
                .poll(&mut Context::from_waker(Waker::noop()))
            else {
                panic!("save not ready");
            };
            assert!(matches!(saving.saved(fin), SaveOutcome::Saved));
            let saved = fs::read_to_string(&path).expect("ok");
            assert_eq!(
                parse_transparency_preferences(&saved),
                (next.transparency, Vec::new())
            );
            assert_eq!(parse_preferences(&saved).expect("ok").theme, "nord");
        },
    );
}
