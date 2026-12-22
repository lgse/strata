// SPDX-License-Identifier: MIT

use strata_plugin_ir::{ExtraMessages, PluginDescriptor, PluginSource};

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

    pub(crate) fn tr_in(&self, locale: &str, raw: &str) -> String {
        if raw.is_empty() {
            return String::new();
        }
        match (self.messages.get(locale, raw), self.source) {
            (Some(own), _) => own.to_owned(),
            (None, PluginSource::Bundled) => rust_i18n::t!(raw, locale = locale).into_owned(),
            (None, PluginSource::User) => raw.to_owned(),
        }
    }
}

#[cfg(test)]
mod tests;
