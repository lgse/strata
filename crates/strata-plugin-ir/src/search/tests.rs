// SPDX-License-Identifier: MIT

use super::is_control_or_bidi_char;

#[test]
fn flags_control_and_bidi_chars_but_not_text_that_needs_joiners() {
    let flagged = [
        '\0', '\n', '\u{1b}', '\u{7f}', '\u{85}', '\u{061C}', '\u{200E}', '\u{202A}', '\u{202E}',
        '\u{2066}', '\u{2069}',
    ];
    for ch in flagged {
        assert!(
            is_control_or_bidi_char(ch),
            "U+{:04X} must be flagged",
            ch as u32
        );
    }
    let visible = [
        'a',
        ' ',
        '/',
        '.',
        'é',
        'ß',
        '日',
        '😀',
        '\u{0301}',
        '\u{00A0}',
        '\u{FFFD}',
        '\u{200D}',
        '\u{200C}',
        '\u{00AD}',
        '\u{E0067}',
    ];
    for ch in visible {
        assert!(
            !is_control_or_bidi_char(ch),
            "U+{:04X} must pass",
            ch as u32
        );
    }
}
