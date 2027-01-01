// SPDX-License-Identifier: MIT

use crate::settings::{Preferences, TouchpadScrollSpeed, parse_preferences};

#[test]
fn touchpad_scroll_speed_clamps_round_trips_and_salvages() {
    for (raw, expected) in [
        ("-10", TouchpadScrollSpeed::MIN),
        ("480", 480),
        ("9999", TouchpadScrollSpeed::MAX),
        ("\"fast\"", TouchpadScrollSpeed::DEFAULT.percent()),
    ] {
        let toml =
            format!("mode = \"theme\"\ntheme = \"tokyo-night\"\ntouchpad_scroll_speed = {raw}\n");
        let speed = parse_preferences(&toml).expect("ok").touchpad_scroll_speed;
        assert_eq!(speed.percent(), expected, "{raw}");
    }
    let custom = Preferences {
        touchpad_scroll_speed: TouchpadScrollSpeed::new(250),
        ..Preferences::default()
    };
    let read = parse_preferences(&toml::to_string(&custom).expect("ok")).expect("ok");
    assert_eq!(read.touchpad_scroll_speed, custom.touchpad_scroll_speed);
}
