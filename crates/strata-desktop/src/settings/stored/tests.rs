// SPDX-License-Identifier: MIT

use std::path::{Path, PathBuf};

use super::{Preferences, SEND_TO_RECENT_DESTINATIONS_LIMIT, is_valid_send_to_relative_path};

#[test]
fn send_to_relative_path_accepts_only_non_empty_normal_relative_paths() {
    for valid in ["Photos", "Photos/2026", "a/b/c"] {
        assert!(
            is_valid_send_to_relative_path(Path::new(valid)),
            "{valid} must be valid"
        );
    }
    for invalid in ["", ".", "..", "../escape", "Photos/../Other", "/abs/path"] {
        assert!(
            !is_valid_send_to_relative_path(Path::new(invalid)),
            "{invalid} must be rejected"
        );
    }
}

#[test]
fn remember_send_to_destination_is_device_scoped_deduplicated_and_capped() {
    let mut prefs = Preferences::default();
    for path in ["A", "B", "C", "B", "D"] {
        assert!(prefs.remember_send_to_destination("volume:kingston", Path::new(path), None));
    }
    assert!(prefs.remember_send_to_destination("volume:sandisk", Path::new("Backup"), None));
    assert!(!prefs.remember_send_to_destination("volume:drive-root", Path::new(""), None));
    assert!(!prefs.remember_send_to_destination(
        "volume:drive-root",
        Path::new("../outside"),
        None,
    ));

    assert_eq!(SEND_TO_RECENT_DESTINATIONS_LIMIT, 3);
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
            PathBuf::from("C"),
        ]
    );
}
