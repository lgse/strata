// SPDX-License-Identifier: MIT

use crate::settings::{
    MAX_SCROLLBAR_HOVER_WIDTH, MIN_SCROLLBAR_HOVER_WIDTH, Preferences, ScrollbarHoverWidth,
    parse_preferences,
};

#[test]
fn scrollbar_hover_width_clamps_round_trips_and_salvages() {
    for (raw, expected) in [
        ("-10", MIN_SCROLLBAR_HOVER_WIDTH),
        ("6", 6),
        ("18", 18),
        ("999", MAX_SCROLLBAR_HOVER_WIDTH),
    ] {
        let toml =
            format!("mode = \"theme\"\ntheme = \"tokyo-night\"\nscrollbar_hover_width = {raw}\n");
        assert_eq!(
            parse_preferences(&toml)
                .expect("ok")
                .scrollbar_hover_width
                .get(),
            expected
        );
    }
    let custom = Preferences {
        scrollbar_expand_on_hover: false,
        scrollbar_hover_width: ScrollbarHoverWidth::new(18),
        ..Preferences::default()
    };
    let rt = parse_preferences(&toml::to_string(&custom).expect("ok")).expect("ok");
    assert!(!rt.scrollbar_expand_on_hover && rt.scrollbar_hover_width.get() == 18);

    let salvaged = parse_preferences(
        "mode = \"theme\"\ntheme = \"tokyo-night\"\nscrollbar_expand_on_hover = \"yes\"\nscrollbar_hover_width = \"wide\"\n",
    )
    .expect("ok");
    assert!(
        salvaged.scrollbar_expand_on_hover
            && salvaged.scrollbar_hover_width == ScrollbarHoverWidth::DEFAULT
    );
}
