// SPDX-License-Identifier: MIT

use super::*;

fn text(source: PluginSource) -> PluginText {
    let mut messages = ExtraMessages::default();
    messages
        .insert("de", br#"{"Git status": "Eigener Zustand"}"#)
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
