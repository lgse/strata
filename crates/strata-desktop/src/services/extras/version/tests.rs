// SPDX-License-Identifier: MIT

use super::EntryVersion;

#[test]
fn versions_order_as_semantic_versioning_says_and_keep_their_text() {
    let ordered = [
        "0.9.0",
        "1.0.0-1",
        "1.0.0-alpha",
        "1.0.0-alpha.1",
        "1.0.0-alpha.beta",
        "1.0.0-beta.2",
        "1.0.0-beta.11",
        "1.0.0-rc-1.x",
        "1.0.0",
        "1.0.10",
        "1.10.0",
    ];
    let versions: Vec<_> = ordered
        .iter()
        .map(|text| EntryVersion::parse(text).expect(text))
        .collect();
    assert!(versions.is_sorted_by(|a, b| a < b), "{versions:?}");
    for (version, text) in versions.iter().zip(ordered) {
        assert_eq!(version.to_string(), text);
    }
}

#[test]
fn malformed_versions_are_refused() {
    for text in [
        "",
        "1",
        "1.2",
        "1.2.3.4",
        "v1.2.3",
        "1.02.3",
        "1.2.3-",
        "1.2.3-a..b",
        "1.2.3-01",
        "1.2.3-é",
        "1.2.3+build",
        "+1.2.3",
        "1.2.99999999999999999999",
    ] {
        assert_eq!(EntryVersion::parse(text), None, "{text}");
    }
}
