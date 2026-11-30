// SPDX-License-Identifier: MIT

use strata_desktop::settings::Preferences;

use super::*;
use crate::{
    host::offscreen::Offscreen,
    shell,
    startup::{self, UiThread},
    test_support::{PATIENCE, in_own_process},
};

const MODULE: &str = "device_labels::tests";

#[test]
fn validation_enforces_255_char_limit_and_rejects_control_characters() {
    assert_eq!(validation_error(""), None);
    assert_eq!(validation_error(&"a".repeat(255)), None);
    assert_eq!(
        validation_error(&"a".repeat(256)),
        Some("Strata labels hold at most 255 characters.".into())
    );
    assert_eq!(
        validation_error(&"😀".repeat(255)),
        None,
        "255 Unicode scalar values fit"
    );
    assert!(validation_error(&"😀".repeat(256)).is_some());
    assert_eq!(
        validation_error("Backup\ndrive"),
        Some("Labels cannot contain control characters.".into())
    );
    assert_eq!(
        validation_error("Backup\u{0007}drive"),
        Some("Labels cannot contain control characters.".into())
    );
}

#[test]
fn display_name_falls_back_to_system_name_when_unset_or_invalid() {
    let mut prefs = Preferences::default();
    assert_eq!(
        display_name(&prefs, Some("volume:abc"), "Kingston"),
        "Kingston"
    );
    prefs
        .device_labels
        .insert("volume:abc".into(), "Research drive".into());
    assert_eq!(
        display_name(&prefs, Some("volume:abc"), "Kingston"),
        "Research drive"
    );
    assert_eq!(display_name(&prefs, None, "Kingston"), "Kingston");

    // Stored control characters or blank strings are ignored rather than shown.
    prefs
        .device_labels
        .insert("volume:bad".into(), "Bad\tlabel".into());
    prefs
        .device_labels
        .insert("volume:blank".into(), "   ".into());
    assert_eq!(display_name(&prefs, Some("volume:bad"), "Disk"), "Disk");
    assert_eq!(display_name(&prefs, Some("volume:blank"), "Disk"), "Disk");
}

#[test]
fn set_device_label_persists_clears_and_propagates_live_across_windows() {
    in_own_process(
        &format!("{MODULE}::set_device_label_persists_clears_and_propagates_live_across_windows"),
        &[],
        || {
            let ui = UiThread::claim().expect("UI thread");
            let mut first = Offscreen::new(ui, startup::load_settings());
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
            while first.turn() {}
            while second.turn() {}

            let id = "volume:kingston-1";

            // Invalid labels and empty identities are rejected without mutating preferences.
            first.runtime().update(|app, _| {
                assert!(!set_device_label(app, "", "Valid"));
                assert!(!set_device_label(app, id, &"x".repeat(256)));
                assert!(!set_device_label(app, id, "bad\nlabel"));
            });
            assert_eq!(device_label(shell::preferences(first.app()), id), None);

            // Setting a label trims whitespace and propagates live to the sibling window.
            first.runtime().update(|app, _| {
                assert!(set_device_label(app, id, "  Backup / photos 📁  "));
            });
            assert_eq!(
                device_label(shell::preferences(first.app()), id).as_deref(),
                Some("Backup / photos 📁")
            );
            assert!(
                second.run_until(PATIENCE, |h| {
                    device_label(shell::preferences(h.app()), id).as_deref()
                        == Some("Backup / photos 📁")
                }),
                "sibling window received the updated device label live"
            );

            // Setting blank text clears the stored label across both windows.
            first.runtime().update(|app, _| {
                assert!(set_device_label(app, id, "   "));
            });
            assert_eq!(device_label(shell::preferences(first.app()), id), None);
            assert!(
                second.run_until(PATIENCE, |h| {
                    device_label(shell::preferences(h.app()), id).is_none()
                }),
                "sibling window cleared the device label live"
            );
        },
    );
}
