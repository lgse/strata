// SPDX-License-Identifier: MIT

use std::fs;

use super::{CornerRoundness, default_corner_roundness, default_corner_roundness_for};
use crate::settings::{Preferences, parse_preferences};

#[test]
fn omarchy_marker_detection_and_deserialization_clamping() {
    let check_env = |os: Option<&str>, sys: bool, usr: bool, want| {
        let dir = tempfile::tempdir().expect("ok");
        let (os_p, sys_p, usr_p) = (
            dir.path().join("os"),
            dir.path().join("sys"),
            dir.path().join("usr"),
        );
        if let Some(c) = os {
            fs::write(&os_p, c).expect("ok");
        }
        if sys {
            fs::write(&sys_p, "4.0.0\n").expect("ok");
        }
        if usr {
            fs::write(&usr_p, "3.2.0\n").expect("ok");
        }
        assert_eq!(
            default_corner_roundness_for(&os_p, &sys_p, Some(&usr_p)),
            want
        );
    };
    check_env(
        Some("ID=\"Omarchy\"\n"),
        false,
        false,
        CornerRoundness::SQUARE,
    );
    check_env(
        Some("ID='omarchy'\n"),
        false,
        false,
        CornerRoundness::SQUARE,
    );
    check_env(Some("ID=arch\n"), true, false, CornerRoundness::SQUARE);
    check_env(Some("ID=arch\n"), false, true, CornerRoundness::SQUARE);
    check_env(
        Some("ID=arch\nID_LIKE=omarchy\n"),
        false,
        false,
        CornerRoundness::DEFAULT,
    );
    check_env(None, false, false, CornerRoundness::DEFAULT);

    let empty = tempfile::tempdir().expect("ok");
    assert_eq!(
        default_corner_roundness_for(&empty.path().join("os"), &empty.path().join("sys"), None),
        CornerRoundness::DEFAULT
    );

    let def = default_corner_roundness();
    assert_eq!(Preferences::default().corner_roundness, def);
    assert_eq!(
        parse_preferences("mode = \"theme\"\ntheme = \"tokyo-night\"\n")
            .expect("ok")
            .corner_roundness,
        def
    );
    for (raw, expected) in [
        ("-20", 0),
        ("0", 0),
        ("60", 60),
        ("200", 200),
        ("999", CornerRoundness::MAX),
    ] {
        let toml = format!("mode = \"theme\"\ntheme = \"tokyo-night\"\ncorner_roundness = {raw}\n");
        assert_eq!(
            parse_preferences(&toml)
                .expect("ok")
                .corner_roundness
                .percent(),
            expected
        );
    }
    assert_eq!(
        parse_preferences(
            "mode = \"theme\"\ntheme = \"tokyo-night\"\ncorner_roundness = \"rounded\"\n"
        )
        .expect("ok")
        .corner_roundness,
        def
    );
}
