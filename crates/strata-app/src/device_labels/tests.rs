// SPDX-License-Identifier: MIT

use strata_desktop::settings::Preferences;

use super::*;
use crate::{
    host::offscreen::Offscreen,
    shell,
    startup::{self, UiThread},
    test_support::{PATIENCE, in_own_process, view::idle},
};

#[test]
fn validation_and_display_name_fallbacks() {
    assert_eq!(
        (validation_error(""), validation_error(&"😀".repeat(255))),
        (None, None)
    );
    assert_eq!(
        validation_error(&"a".repeat(256)),
        Some("Strata labels hold at most 255 characters.".into())
    );
    assert_eq!(
        validation_error("Backup\ndrive"),
        Some("Labels cannot contain control characters.".into())
    );

    let mut prefs = Preferences::default();
    assert_eq!(
        display_name(&prefs, Some("volume:abc"), "Kingston"),
        "Kingston"
    );
    prefs
        .device_labels
        .insert("volume:abc".into(), "Research drive".into());
    prefs
        .device_labels
        .insert("volume:bad".into(), "Bad\tlabel".into());
    prefs
        .device_labels
        .insert("volume:blank".into(), "   ".into());
    assert_eq!(
        display_name(&prefs, Some("volume:abc"), "Kingston"),
        "Research drive"
    );
    assert_eq!(display_name(&prefs, None, "Kingston"), "Kingston");
    assert_eq!(display_name(&prefs, Some("volume:bad"), "Disk"), "Disk");
    assert_eq!(display_name(&prefs, Some("volume:blank"), "Disk"), "Disk");
}

fn check_live_propagation() {
    let ui = UiThread::claim().unwrap();
    let mut first = Offscreen::new(ui, startup::load_settings());
    let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
    idle(&mut first);
    idle(&mut second);

    let id = "volume:kingston-1";
    first.runtime().update(|app, _| {
        assert!(
            !set_device_label(app, "", "Valid")
                && !set_device_label(app, id, &"x".repeat(256))
                && !set_device_label(app, id, "bad\nlabel")
        );
    });
    assert_eq!(device_label(shell::preferences(first.app()), id), None);

    first
        .runtime()
        .update(|app, _| assert!(set_device_label(app, id, "  Backup / photos 📁  ")));
    assert_eq!(
        device_label(shell::preferences(first.app()), id).as_deref(),
        Some("Backup / photos 📁")
    );
    assert!(second.run_until(
        PATIENCE,
        |h| device_label(shell::preferences(h.app()), id).as_deref() == Some("Backup / photos 📁")
    ));

    first
        .runtime()
        .update(|app, _| assert!(set_device_label(app, id, "   ")));
    assert_eq!(device_label(shell::preferences(first.app()), id), None);
    assert!(second.run_until(PATIENCE, |h| {
        device_label(shell::preferences(h.app()), id).is_none()
    }));
}

#[test]
fn set_device_label_persists_clears_and_propagates_live_across_windows() {
    in_own_process(
        "device_labels::tests::set_device_label_persists_clears_and_propagates_live_across_windows",
        &[],
        check_live_propagation,
    );
}
