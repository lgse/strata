// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn appearance_thresholds_and_utf8_locations() {
    let theme_on = |bg: &str| {
        let c = Rgba8::parse(bg).unwrap();
        Theme {
            id: "t".into(),
            name: "T".into(),
            colors: Colors {
                background: c,
                surface: c,
                text: Rgba8::BLACK,
                accent: Rgba8::BLACK,
                danger: DEFAULT_DANGER,
                muted: c,
                highlight: c,
                border: c,
                dim_text: Rgba8::BLACK,
                syntax: SourceColors::default(),
            },
            source: Source::Custom,
            snow: false,
            tokens: Overrides::default(),
        }
    };
    assert!(theme_on("#e0e0e0").is_light() && !theme_on("#a0a0a0").is_light());
    assert!(theme_on("#7f7f7f").dark_background() && !theme_on("#808080").dark_background());
    assert!(!theme_on("#999999").dark_background() && !theme_on("#999999").is_light());

    let src = "a = 1\nnamé = \"x\"\n";
    assert_eq!(Location::of(src, 0), Location { line: 1, column: 1 });
    assert_eq!(
        Location::of(src, src.find('"').unwrap()),
        Location { line: 2, column: 8 }
    );
}
