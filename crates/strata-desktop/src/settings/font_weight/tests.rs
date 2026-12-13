// SPDX-License-Identifier: MIT

use crate::settings::{FontWeight, Preferences, parse_preferences};

#[test]
fn interface_font_weight_snaps_round_trips_and_salvages() {
    for (raw, expected) in [
        ("100", 300),
        ("349", 300),
        ("350", 400),
        ("500", 500),
        ("640", 600),
        ("900", 700),
        ("-5", 300),
    ] {
        let toml =
            format!("mode = \"theme\"\ntheme = \"tokyo-night\"\ninterface_font_weight = {raw}\n");
        assert_eq!(
            parse_preferences(&toml)
                .expect("ok")
                .interface_font_weight
                .get(),
            expected,
            "{raw}"
        );
    }
    let missing = parse_preferences("mode = \"theme\"\ntheme = \"tokyo-night\"\n").expect("ok");
    assert_eq!(missing.interface_font_weight, FontWeight::REGULAR);

    let custom = Preferences {
        interface_font_weight: FontWeight::SEMIBOLD,
        ..Preferences::default()
    };
    let saved = toml::to_string(&custom).expect("ok");
    assert!(saved.contains("interface_font_weight = 600"), "{saved}");
    let rt = parse_preferences(&saved).expect("ok");
    assert_eq!(rt.interface_font_weight, FontWeight::SEMIBOLD);

    let salvaged = parse_preferences(
        "mode = \"theme\"\ntheme = \"tokyo-night\"\ninterface_font_weight = \"heavy\"\ntext_size = 16\n",
    )
    .expect("ok");
    assert_eq!(salvaged.interface_font_weight, FontWeight::REGULAR);
    assert_eq!(salvaged.text_size.root_font_px(), 16);
}
