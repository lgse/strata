// SPDX-License-Identifier: MIT

//! Translations a plugin or integration ships in its own `locales/<language>.json`.

use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
};

/// The directory, inside a plugin or integration, that holds its translations.
pub const LOCALES_DIR: &str = "locales";
pub const MAX_LOCALE_FILE_BYTES: usize = 64 * 1024;
/// More languages than Strata has, so an extra may be translated ahead of it.
pub const MAX_LOCALE_FILES: usize = 64;
const SOURCE_LOCALE: &str = "en";
const LOCALE_SUFFIX: &str = ".json";
const MAX_LOCALE_TAG_BYTES: usize = 16;

/// The language a file in `locales/` is for: `pt-BR` for `pt-BR.json`. `None` when the name is
/// not a language tag followed by `.json`.
#[must_use]
pub fn locale_of_file(name: &str) -> Option<&str> {
    let tag = name.strip_suffix(LOCALE_SUFFIX)?;
    let valid = tag.len() <= MAX_LOCALE_TAG_BYTES
        && tag
            .split('-')
            .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_alphanumeric()));
    valid.then_some(tag)
}

/// One extra's messages by language, each a flat map from the English text to its translation.
/// Cheap to clone.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExtraMessages(Arc<BTreeMap<String, HashMap<String, String>>>);

impl ExtraMessages {
    /// Adds the contents of `locales/<locale>.json`; on an error nothing is added.
    pub fn insert(&mut self, locale: &str, json: &[u8]) -> Result<(), String> {
        if json.len() > MAX_LOCALE_FILE_BYTES {
            return Err(format!("exceeds {MAX_LOCALE_FILE_BYTES} bytes"));
        }
        let messages = serde_json::from_slice(json).map_err(|error| error.to_string())?;
        Arc::make_mut(&mut self.0).insert(locale.to_owned(), messages);
        Ok(())
    }

    /// The extra's own text for `key` in `locale`, or else in the other Portuguese when `locale`
    /// is one of the two, or else in its English file.
    #[must_use]
    pub fn get(&self, locale: &str, key: &str) -> Option<&str> {
        let sibling = match locale {
            "pt-PT" => "pt-BR",
            "pt-BR" => "pt-PT",
            _ => locale,
        };
        [locale, sibling, SOURCE_LOCALE]
            .into_iter()
            .find_map(|locale| self.0.get(locale)?.get(key))
            .map(String::as_str)
    }

    pub fn locales(&self) -> impl Iterator<Item = &str> {
        self.0.keys().map(String::as_str)
    }
}

#[cfg(test)]
mod tests;
