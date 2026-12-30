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

#[test]
fn search_target_validates_ranges_and_serializes_its_three_shapes() {
    use super::{SearchResult, SearchTarget};

    let valid = [
        (SearchTarget::page(1).expect("valid page"), r#"{"page":1}"#),
        (
            SearchTarget::page(100_000).expect("valid page"),
            r#"{"page":100000}"#,
        ),
        (
            SearchTarget::line(1, None).expect("valid line"),
            r#"{"line":1}"#,
        ),
        (
            SearchTarget::line(120, Some(8)).expect("valid line"),
            r#"{"line":120,"column":8}"#,
        ),
        (
            SearchTarget::time(754.5).expect("valid time"),
            r#"{"time":754.5}"#,
        ),
    ];
    for (target, expected) in valid {
        assert!(target.is_valid());
        let json = serde_json::to_string(&target).expect("serialize");
        assert_eq!(json, expected);
        let back: SearchTarget = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(back, target);
    }

    for invalid in [
        serde_json::json!({ "page": 0 }),
        serde_json::json!({ "page": 100_001 }),
        serde_json::json!({ "line": 0 }),
        serde_json::json!({ "line": 10_000_001 }),
        serde_json::json!({ "line": 1, "column": 0 }),
        serde_json::json!({ "column": 1 }),
        serde_json::json!({ "page": 1, "line": 1 }),
        serde_json::json!({ "time": -1.0 }),
        serde_json::json!({ "time": 10_000_001.0 }),
        serde_json::json!({ "page": 1, "extra": true }),
        serde_json::json!({}),
    ] {
        assert!(
            serde_json::from_value::<SearchTarget>(invalid.clone()).is_err(),
            "must reject {invalid}"
        );
    }
    assert!(SearchTarget::page(0).is_err());
    assert!(SearchTarget::line(1, Some(0)).is_err());
    assert!(SearchTarget::time(f64::NAN).is_err());

    let result = SearchResult {
        path: "/ok".into(),
        location: None,
        target: Some(SearchTarget::page(4).expect("valid page")),
        snippet: None,
        is_directory: false,
    };
    let back: SearchResult =
        serde_json::from_str(&serde_json::to_string(&result).expect("serialize")).expect("parse");
    assert_eq!(back, result);
}
