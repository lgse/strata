// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn files_are_named_by_language_tag() {
    assert_eq!(locale_of_file("de.json"), Some("de"));
    assert_eq!(locale_of_file("pt-BR.json"), Some("pt-BR"));
    for name in [
        ".json",
        "de",
        "de.toml",
        "../de.json",
        "de_AT.json",
        "de-.json",
        "a-very-long-language-tag.json",
    ] {
        assert_eq!(locale_of_file(name), None, "{name}");
    }
}

#[test]
fn a_message_comes_from_the_language_then_from_english() {
    let mut messages = ExtraMessages::default();
    messages
        .insert("de", br#"{"Status": "Zustand"}"#)
        .expect("valid catalog");
    messages
        .insert("en", br#"{"Status": "Status", "unit.minutes": "min"}"#)
        .expect("valid catalog");

    assert_eq!(messages.get("de", "Status"), Some("Zustand"));
    assert_eq!(messages.get("de", "unit.minutes"), Some("min"));
    assert_eq!(messages.get("fr", "Status"), Some("Status"));
    assert_eq!(messages.get("de", "Other"), None);
    assert_eq!(messages.locales().collect::<Vec<_>>(), ["de", "en"]);
}

#[test]
fn each_portuguese_stands_in_for_the_other_before_english() {
    for (shipped, shown) in [("pt-BR", "pt-PT"), ("pt-PT", "pt-BR")] {
        let mut messages = ExtraMessages::default();
        messages
            .insert(shipped, br#"{"Status": "Estado"}"#)
            .expect("valid catalog");
        messages
            .insert("en", br#"{"Status": "Status", "Other": "Other"}"#)
            .expect("valid catalog");

        assert_eq!(messages.get(shown, "Status"), Some("Estado"), "{shown}");
        assert_eq!(messages.get(shown, "Other"), Some("Other"), "{shown}");
    }
}

#[test]
fn a_malformed_or_oversized_file_adds_nothing() {
    let mut messages = ExtraMessages::default();
    let oversized = format!(r#"{{"key": "{}"}}"#, "x".repeat(MAX_LOCALE_FILE_BYTES));
    for json in ["[]", r#"{"nested": {"key": "text"}}"#, "{", &oversized] {
        assert!(messages.insert("de", json.as_bytes()).is_err());
    }
    assert_eq!(messages, ExtraMessages::default());
}
