// SPDX-License-Identifier: MIT

use super::*;
use crate::controls::icon_picker::Choice;

#[test]
fn bundled_emoji_versions_constraints_and_keywords() {
    let s = PickerSource::emoji(DEFAULT_VERSION);
    assert!(s.items().len() == 1898 && s.categories().len() == GROUPS.len());
    assert!((0..GROUPS.len()).all(|c| !s.members(c).is_empty()));
    assert!(s.find(&Choice::emoji("🫩")).is_none());
    assert!(
        PickerSource::emoji(16.0)
            .find(&Choice::emoji("🫩"))
            .is_some()
    );
    assert_eq!(
        PickerSource::emoji(f32::INFINITY).items().len(),
        records().len()
    );

    let grin = &s.items()[s.find(&Choice::emoji("😀")).expect("bundled")];
    assert!(grin.name == "grinning face" && grin.keywords.iter().any(|k| k == "happy"));

    for r in records() {
        assert!(
            !r.glyph.is_empty()
                && !r.name.is_empty()
                && r.glyph.len() <= 64
                && r.version.is_finite()
        );
        assert!(
            !r.glyph
                .chars()
                .any(|c| c.is_control() || ('\u{1f3fb}'..='\u{1f3ff}').contains(&c))
        );
    }
}
