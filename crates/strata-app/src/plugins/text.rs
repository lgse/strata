// SPDX-License-Identifier: MIT

use strata_plugin_ir::{
    ExtraMessages, MAX_COLUMN_TITLE_BYTES, MAX_SIDEBAR_SECTION_TITLE_BYTES, PluginDescriptor,
    PluginSource,
};

/// Other scripts take up to three bytes a character, and translations run longer than English.
const MAX_TITLE_BYTES: usize = 4 * if MAX_COLUMN_TITLE_BYTES > MAX_SIDEBAR_SECTION_TITLE_BYTES {
    MAX_COLUMN_TITLE_BYTES
} else {
    MAX_SIDEBAR_SECTION_TITLE_BYTES
};

/// Translates what a plugin's manifest shows: from the plugin's own `locales/`, then for a
/// bundled plugin from Strata's catalog. A user plugin never reads Strata's catalog, where its
/// text could mean something else.
#[derive(Clone, Debug)]
pub(crate) struct PluginText {
    source: PluginSource,
    messages: ExtraMessages,
}

impl PluginText {
    pub(crate) fn of(plugin: &PluginDescriptor) -> Self {
        Self {
            source: plugin.source,
            messages: plugin.messages.clone(),
        }
    }

    /// For Strata's own words among a plugin's.
    pub(crate) fn strata() -> Self {
        Self {
            source: PluginSource::Bundled,
            messages: ExtraMessages::default(),
        }
    }

    pub(crate) fn tr(&self, raw: &str) -> String {
        self.tr_in(&rust_i18n::locale(), raw)
    }

    /// A column or sidebar section title. The manifest keeps these short and on one line, which
    /// the plugin's own translation could undo, so one that does is left in English.
    pub(crate) fn title(&self, raw: &str) -> String {
        self.title_in(&rust_i18n::locale(), raw)
    }

    fn title_in(&self, locale: &str, raw: &str) -> String {
        let title = self.tr_in(locale, raw);
        if title.len() <= MAX_TITLE_BYTES && !title.chars().any(char::is_control) {
            title
        } else {
            raw.to_owned()
        }
    }

    pub(crate) fn tr_in(&self, locale: &str, raw: &str) -> String {
        if raw.is_empty() {
            return String::new();
        }
        // A translation left blank is one not yet written.
        let own = self
            .messages
            .get(locale, raw)
            .filter(|own| !own.trim().is_empty());
        match (own, self.source) {
            (Some(own), _) => own.to_owned(),
            (None, PluginSource::Bundled) => rust_i18n::t!(raw, locale = locale).into_owned(),
            (None, PluginSource::User) => raw.to_owned(),
        }
    }
}

#[cfg(test)]
mod tests;
