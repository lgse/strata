// SPDX-License-Identifier: MIT

use super::{is_valid_hex_color, normalize_hex_color};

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
