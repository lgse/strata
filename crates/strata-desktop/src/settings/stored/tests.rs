// SPDX-License-Identifier: MIT

use std::path::{Path, PathBuf};

use super::{Preferences, PreviewDestination, is_valid_send_to_relative_path};
use crate::settings::{parse_preferences, salvage_preferences};

#[test]
fn preview_destination_round_trips_and_salvages_invalid_values() {
    assert_eq!(
        Preferences::default().preview_destination,
        PreviewDestination::Panel
    );
    let saved = Preferences {
        preview_destination: PreviewDestination::Window,
        ..Preferences::default()
    };
    let text = toml::to_string(&saved).expect("serializes");
    assert!(text.contains("preview_destination = \"window\""), "{text}");
    assert_eq!(
        parse_preferences(&text)
            .expect("parses")
            .preview_destination,
        PreviewDestination::Window
    );

    let table: toml::Table =
        toml::from_str("preview_destination = \"floating\"\nsingle_click_previews = false\n")
            .expect("parses table");
    let (salvaged, repaired) = salvage_preferences(table);
    assert_eq!(salvaged.preview_destination, PreviewDestination::Panel);
    assert!(!salvaged.single_click_previews);
    assert!(repaired.contains("preview_destination"));
}

#[test]
fn window_size_round_trips_and_drops_non_positive_extents() {
    let saved = Preferences {
        window_size: Some((900, 620)),
        ..Preferences::default()
    };
    let text = toml::to_string(&saved).expect("serializes");
    assert!(text.contains("window_size"), "{text}");
    assert_eq!(
        parse_preferences(&text).expect("parses").window_size,
        Some((900, 620))
    );

    let mut prefs = Preferences {
        window_size: Some((0, 620)),
        ..Preferences::default()
    };
    prefs.normalize_loaded();
    assert_eq!(prefs.window_size, None);
}

#[test]
fn send_to_path_validation_and_recent_destinations() {
    for valid in ["Photos", "Photos/2026", "a/b/c"] {
        assert!(is_valid_send_to_relative_path(Path::new(valid)), "{valid}");
    }
    for invalid in ["", ".", "..", "../escape", "Photos/../Other", "/abs/path"] {
        assert!(
            !is_valid_send_to_relative_path(Path::new(invalid)),
            "{invalid}"
        );
    }

    let mut prefs = Preferences::default();
    for path in ["A", "B", "C", "B", "D"] {
        assert!(prefs.remember_send_to_destination("volume:kingston", Path::new(path), None));
    }
    assert!(prefs.remember_send_to_destination("volume:sandisk", Path::new("Backup"), None));
    assert!(!prefs.remember_send_to_destination("volume:drive-root", Path::new(""), None));
    assert!(!prefs.remember_send_to_destination(
        "volume:drive-root",
        Path::new("../outside"),
        None
    ));

    assert_eq!(
        prefs.send_to_recent_destinations("volume:kingston"),
        [PathBuf::from("D"), PathBuf::from("B"), PathBuf::from("C")]
    );
    assert_eq!(
        prefs.send_to_recent_destinations("volume:sandisk"),
        [PathBuf::from("Backup")]
    );
    assert!(
        prefs
            .send_to_recent_destinations("volume:drive-root")
            .is_empty()
    );

    // Replacing a symlink alias moves the canonical target to the front and drops the alias.
    assert!(prefs.remember_send_to_destination(
        "volume:kingston",
        Path::new("Canonical"),
        Some(Path::new("B")),
    ));
    assert_eq!(
        prefs.send_to_recent_destinations("volume:kingston"),
        [
            PathBuf::from("Canonical"),
            PathBuf::from("D"),
            PathBuf::from("C")
        ]
    );
}
