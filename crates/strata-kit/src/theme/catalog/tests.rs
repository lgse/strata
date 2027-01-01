// SPDX-License-Identifier: MIT

use std::collections::BTreeSet;

use super::*;
use crate::theme::color::contrast;
use crate::theme::colors::Key;

#[test]
fn bundled_catalog_is_sorted_complete_accessible_and_validates_ids() {
    let themes = bundled();
    assert_eq!(
        themes
            .iter()
            .map(|t| t.id.as_str())
            .collect::<BTreeSet<_>>()
            .len(),
        themes.len()
    );
    let snowy: Vec<_> = themes
        .iter()
        .filter(|t| t.snow)
        .map(|t| t.id.as_str())
        .collect();
    assert_eq!(snowy, ["christmas"]);
    let names: Vec<_> = themes.iter().map(|t| t.name.to_lowercase()).collect();
    assert!(names.windows(2).all(|w| w[0] <= w[1]));
    assert!(bundled_theme(DEFAULT_ID).is_some() && bundled_theme(UNKNOWN_ID_FALLBACK).is_some());

    for t in themes {
        assert_eq!(t.source, Source::Bundled);
        for key in Key::ALL {
            assert!(t.colors.get(key).is_some(), "{} {}", t.id, key.name());
        }
        for fg in [t.colors.text, t.colors.dim_text] {
            assert!(
                contrast(fg, t.colors.background) >= 4.5 && contrast(fg, t.colors.surface) >= 3.0,
                "{}",
                t.id
            );
        }
    }
    assert!(parse("[[themes]]\nname = \"x\"\n").is_err_and(|e| e.contains("line 1")));
    let bad_tok = "[[themes]]\nid = \"bad\"\nname = \"Bad\"\nbackground = \"#101010\"\nsurface = \"#202020\"\ntext = \"#eeeeee\"\naccent = \"#88aaff\"\nmuted = \"#303030\"\nhighlight = \"#404040\"\nborder = \"#505050\"\ndim_text = \"#bbbbbb\"\n[themes.tokens]\nnope = 1\n";
    assert!(parse(bad_tok).is_err_and(|e| e.contains("theme `bad`")));
}
