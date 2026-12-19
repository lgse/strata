// SPDX-License-Identifier: MIT

use super::{AnnotationTone, ItemBadgeStyle, is_valid_hex_color, normalize_hex_color};

#[test]
fn tone_and_style_name_parsers_cover_all_variants_and_reject_unknown() {
    let tones = [
        ("neutral", AnnotationTone::Neutral),
        ("muted", AnnotationTone::Muted),
        ("accent", AnnotationTone::Accent),
        ("info", AnnotationTone::Info),
        ("success", AnnotationTone::Success),
        ("warning", AnnotationTone::Warning),
        ("danger", AnnotationTone::Danger),
    ];
    for (name, expected) in tones {
        assert_eq!(AnnotationTone::from_name(name), Some(expected));
        assert_eq!(expected.as_str(), name);
    }
    assert_eq!(AnnotationTone::from_name("purple"), None);

    assert_eq!(
        ItemBadgeStyle::from_name("icon"),
        Some(ItemBadgeStyle::Icon)
    );
    assert_eq!(ItemBadgeStyle::from_name("dot"), Some(ItemBadgeStyle::Dot));
    assert_eq!(ItemBadgeStyle::from_name("pill"), None);
}

#[test]
fn hex_color_validation_normalizes_and_enforces_alpha_flag() {
    assert_eq!(
        normalize_hex_color(" #AAbbCC ", false),
        Some("#aabbcc".to_owned())
    );
    assert_eq!(normalize_hex_color("#aabbcc80", false), None);
    assert_eq!(
        normalize_hex_color("#AABBCC80", true),
        Some("#aabbcc80".to_owned())
    );
    assert!(!is_valid_hex_color("", true));
    assert!(!is_valid_hex_color("aabbcc", true));
    assert!(!is_valid_hex_color("#abc", true));
    assert!(!is_valid_hex_color("#gggggg", true));
}
