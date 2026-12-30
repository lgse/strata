// SPDX-License-Identifier: MIT

//! Data types and resource limits for search provider plugins (`api_version >= 4`).

use serde::{Deserialize, Serialize};

pub const MAX_SEARCH_RESULTS: usize = 100;
pub const MAX_SEARCH_PATH_BYTES: usize = 4096;
pub const MAX_SEARCH_LOCATION_BYTES: usize = 256;
pub const MAX_SEARCH_SNIPPET_BYTES: usize = 512;
pub const MAX_SEARCH_LABEL_BYTES: usize = 48;

/// A single search result returned by a search provider plugin.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SearchResult {
    /// Absolute native path of the matched file or directory.
    pub path: String,
    /// Optional human-readable location (for example a line and column or a field name).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<String>,
    /// Optional sanitized text excerpt surrounding the match.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snippet: Option<String>,
    /// Whether the matched path is a directory.
    #[serde(default)]
    pub is_directory: bool,
}

/// Output returned by `M.search(query)`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchResponse {
    #[serde(default)]
    pub results: Vec<SearchResult>,
}

/// Whether `ch` is a control character or a bidirectional formatting character (the
/// embeddings, overrides, isolates and directional marks).
///
/// Plugin-supplied labels and results must not contain these: they can reorder or hide text
/// so that a shown path differs from the one that is opened. Other invisible format characters
/// such as zero-width joiners stay allowed because emoji sequences and several scripts need them.
#[must_use]
pub fn is_control_or_bidi_char(ch: char) -> bool {
    ch.is_control()
        || matches!(
            ch,
            '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
        )
}

#[cfg(test)]
mod tests;
