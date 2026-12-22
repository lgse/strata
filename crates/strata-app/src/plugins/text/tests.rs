// SPDX-License-Identifier: MIT

use super::*;

fn text(source: PluginSource) -> PluginText {
    let mut messages = ExtraMessages::default();
    messages
        .insert(
            "de",
            br#"{"Git status": "Eigener Zustand", "Branch": " ", "Two": "Zwei\nZeilen"}"#,
        )
        .expect("valid catalog");
    PluginText { source, messages }
}

#[test]
fn a_plugins_own_translation_comes_before_stratas() {
    for source in [PluginSource::Bundled, PluginSource::User] {
        assert_eq!(text(source).tr_in("de", "Git status"), "Eigener Zustand");
    }
}

#[test]
fn only_a_bundled_plugin_falls_back_to_stratas_catalog() {
    let bundled = text(PluginSource::Bundled).tr_in("fr", "Git status");
    assert_eq!(bundled, PluginText::strata().tr_in("fr", "Git status"));
    assert_ne!(bundled, "Git status");
    assert_eq!(
        text(PluginSource::User).tr_in("fr", "Git status"),
        "Git status"
    );
    assert_eq!(text(PluginSource::Bundled).tr_in("de", ""), "");
}

#[test]
fn a_blank_translation_or_an_unfit_title_is_left_in_english() {
    let user = text(PluginSource::User);
    assert_eq!(user.tr_in("de", "Branch"), "Branch");
    assert_eq!(user.title_in("de", "Git status"), "Eigener Zustand");
    assert_eq!(user.title_in("de", "Two"), "Two");

    let mut messages = ExtraMessages::default();
    let long = format!(r#"{{"Long": "{}"}}"#, "x".repeat(MAX_TITLE_BYTES + 1));
    messages
        .insert("de", long.as_bytes())
        .expect("valid catalog");
    let long = PluginText {
        source: PluginSource::User,
        messages,
    };
    assert_eq!(long.title_in("de", "Long"), "Long");
}
