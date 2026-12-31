// SPDX-License-Identifier: MIT

use std::sync::OnceLock;

use toml::de::DeValue;

use super::color::readable;
use super::colors::{Location, Source, Theme, parse_document, read_theme};

#[cfg(test)]
mod tests;

const CATALOG: &str = include_str!("../../themes/catalog.toml");

/// The theme a fresh start uses: Tokyo Night.
pub const DEFAULT_ID: &str = "tokyo-night";

/// The theme a saved id that matches nothing falls back to: Azure Glow.
pub const UNKNOWN_ID_FALLBACK: &str = "azure-glow";

/// Every bundled theme, sorted by lowercase name.
pub fn bundled() -> &'static [Theme] {
    static THEMES: OnceLock<Vec<Theme>> = OnceLock::new();
    THEMES.get_or_init(|| parse(CATALOG).unwrap_or_else(|e| panic!("themes/catalog.toml: {e}")))
}

/// The bundled theme with id `id`.
pub fn bundled_theme(id: &str) -> Option<&'static Theme> {
    bundled().iter().find(|t| t.id == id)
}

/// Reads a catalogue: `[[themes]]` entries, each an `id` plus a theme's keys.
pub(crate) fn parse(src: &str) -> Result<Vec<Theme>, String> {
    let doc = parse_document(src).map_err(|e| e.to_string())?;
    let entries = doc
        .get_ref()
        .get("themes")
        .and_then(|v| v.get_ref().as_array())
        .ok_or("no [[themes]] array")?;
    let mut themes = Vec::with_capacity(entries.len());
    for entry in entries {
        let line = Location::of(src, entry.span().start).line;
        let DeValue::Table(table) = entry.get_ref() else {
            return Err(format!("line {line}: a theme must be a table"));
        };
        let Some(DeValue::String(id)) = table.get("id").map(|v| v.get_ref()) else {
            return Err(format!("line {line}: a theme needs a string `id`"));
        };
        let mut theme = read_theme(id, Source::Bundled, src, table).map_err(|e| e.to_string())?;
        if let Some(first) = theme.tokens.errors().first() {
            return Err(format!("theme `{id}`: {first}"));
        }
        let colors = &mut theme.colors;
        let dim = readable(colors.dim_text, &[colors.background], colors.text, 4.5);
        colors.dim_text = readable(dim, &[colors.surface], colors.text, 3.0);
        themes.push(theme);
    }
    themes.sort_by_key(|t| t.name.to_lowercase());
    Ok(themes)
}
