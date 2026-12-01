// SPDX-License-Identifier: MIT

use rune::text::TextSystem;
use rune::{Family, TextStyle};

use super::*;

#[test]
fn bundled_jetbrains_mono_shapes_monospace_and_scales_wght_axis() {
    let mut text = TextSystem::new(FONTS, FAMILIES);
    let style = TextStyle::new(100.0, 400.0);
    for s in [style, style.mono(), style.family(Family::Named(FAMILY))] {
        for run in ["iiiiiiiiii", "MMMMMMMMMM"] {
            assert_eq!(text.measure(run, s, 4.0).0, 600.0);
        }
    }

    let _fonts = rune::text::with_fonts(FONTS, FAMILIES);
    assert!((rune::text::advance("iiiiiiiiii", style) - 600.0).abs() < 0.01);
    let ink = |w| {
        rune::text::ink("l", TextStyle::new(100.0, w))
            .unwrap()
            .bounds[2]
    };
    assert!(ink(400.0) < ink(500.0) && ink(500.0) < ink(600.0));
}
