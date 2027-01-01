// SPDX-License-Identifier: MIT

//! Data types and resource limits for search provider plugins (`api_version >= 4`).

use serde::{Deserialize, Serialize};

pub const MAX_SEARCH_RESULTS: usize = 100;
pub const MAX_SEARCH_PATH_BYTES: usize = 4096;
pub const MAX_SEARCH_LOCATION_BYTES: usize = 256;
pub const MAX_SEARCH_SNIPPET_BYTES: usize = 512;
pub const MAX_SEARCH_LABEL_BYTES: usize = 48;
pub const MAX_SEARCH_TARGET_PAGE: u32 = 100_000;
pub const MAX_SEARCH_TARGET_LINE: u32 = 10_000_000;
pub const MAX_SEARCH_TARGET_TIME: f64 = 10_000_000.0;

/// A machine-readable place in a matched file: a PDF page, a source line and optional
/// column, or a media time in seconds.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "TargetFields", into = "TargetFields")]
pub enum SearchTarget {
    Page { page: u32 },
    Line { line: u32, column: Option<u32> },
    Time { time: f64 },
}

impl SearchTarget {
    pub fn page(page: u32) -> Result<Self, &'static str> {
        if (1..=MAX_SEARCH_TARGET_PAGE).contains(&page) {
            Ok(Self::Page { page })
        } else {
            Err("search target page must be 1..=100000")
        }
    }

    pub fn line(line: u32, column: Option<u32>) -> Result<Self, &'static str> {
        let valid = (1..=MAX_SEARCH_TARGET_LINE).contains(&line)
            && column.is_none_or(|column| (1..=MAX_SEARCH_TARGET_LINE).contains(&column));
        if valid {
            Ok(Self::Line { line, column })
        } else {
            Err("search target line and column must be 1..=10000000")
        }
    }

    pub fn time(time: f64) -> Result<Self, &'static str> {
        if time.is_finite() && (0.0..=MAX_SEARCH_TARGET_TIME).contains(&time) {
            Ok(Self::Time { time })
        } else {
            Err("search target time must be finite and 0..=10000000 seconds")
        }
    }
}

/// The table form of a [`SearchTarget`], before its keys are checked against each other.
#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TargetFields {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    page: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    line: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    column: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    time: Option<f64>,
}

impl From<SearchTarget> for TargetFields {
    fn from(target: SearchTarget) -> Self {
        let none = Self::default();
        match target {
            SearchTarget::Page { page } => Self {
                page: Some(page),
                ..none
            },
            SearchTarget::Line { line, column } => Self {
                line: Some(line),
                column,
                ..none
            },
            SearchTarget::Time { time } => Self {
                time: Some(time),
                ..none
            },
        }
    }
}

impl TryFrom<TargetFields> for SearchTarget {
    type Error = &'static str;

    fn try_from(fields: TargetFields) -> Result<Self, Self::Error> {
        match (fields.page, fields.line, fields.column, fields.time) {
            (Some(page), None, None, None) => Self::page(page),
            (None, Some(line), column, None) => Self::line(line, column),
            (None, None, None, Some(time)) => Self::time(time),
            _ => Err("search target must contain exactly one of page, line, or time"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SearchResult {
    /// Absolute native path of the matched file or directory.
    pub path: String,
    /// Optional human-readable location (for example a line and column or a field name).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<String>,
    /// Optional machine-readable target applied when the preview opens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<SearchTarget>,
    /// Optional sanitized text excerpt surrounding the match.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snippet: Option<String>,
    #[serde(default)]
    pub is_directory: bool,
}

/// Output returned by `M.search(query)`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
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
