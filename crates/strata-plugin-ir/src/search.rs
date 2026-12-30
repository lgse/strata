// SPDX-License-Identifier: MIT

//! Data types and resource limits for search provider plugins (`api_version >= 4`).

use std::fmt;

use serde::de::{self, MapAccess, Visitor};
use serde::ser::SerializeMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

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
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SearchTarget {
    Page { page: u32 },
    Line { line: u32, column: Option<u32> },
    Time { time: f64 },
}

impl SearchTarget {
    /// Validates and builds a page target (`1..=MAX_SEARCH_TARGET_PAGE`).
    pub fn page(page: u32) -> Result<Self, &'static str> {
        if (1..=MAX_SEARCH_TARGET_PAGE).contains(&page) {
            Ok(Self::Page { page })
        } else {
            Err("search target page must be 1..=100000")
        }
    }

    /// Validates and builds a line target (`1..=MAX_SEARCH_TARGET_LINE`, with an optional
    /// `1..=MAX_SEARCH_TARGET_LINE` column).
    pub fn line(line: u32, column: Option<u32>) -> Result<Self, &'static str> {
        let valid = (1..=MAX_SEARCH_TARGET_LINE).contains(&line)
            && column.is_none_or(|column| (1..=MAX_SEARCH_TARGET_LINE).contains(&column));
        if valid {
            Ok(Self::Line { line, column })
        } else {
            Err("search target line and column must be 1..=10000000")
        }
    }

    /// Validates and builds a media-time target (`0..=MAX_SEARCH_TARGET_TIME` seconds, finite).
    pub fn time(time: f64) -> Result<Self, &'static str> {
        if time.is_finite() && (0.0..=MAX_SEARCH_TARGET_TIME).contains(&time) {
            Ok(Self::Time { time })
        } else {
            Err("search target time must be finite and 0..=10000000 seconds")
        }
    }

    /// Returns whether this target is in the validated ranges.
    pub fn is_valid(&self) -> bool {
        match *self {
            Self::Page { page } => Self::page(page).is_ok(),
            Self::Line { line, column } => Self::line(line, column).is_ok(),
            Self::Time { time } => Self::time(time).is_ok(),
        }
    }
}

impl Serialize for SearchTarget {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let len = match self {
            Self::Page { .. } => 1,
            Self::Line { column: None, .. } => 1,
            Self::Line {
                column: Some(_), ..
            } => 2,
            Self::Time { .. } => 1,
        };
        let mut map = serializer.serialize_map(Some(len))?;
        match *self {
            Self::Page { page } => map.serialize_entry("page", &page)?,
            Self::Line { line, column } => {
                map.serialize_entry("line", &line)?;
                if let Some(column) = column {
                    map.serialize_entry("column", &column)?;
                }
            }
            Self::Time { time } => map.serialize_entry("time", &time)?,
        }
        map.end()
    }
}

impl<'de> Deserialize<'de> for SearchTarget {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct TargetVisitor;

        impl<'de> Visitor<'de> for TargetVisitor {
            type Value = SearchTarget;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter
                    .write_str("a search target with exactly one of page, line+column, or time")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut page = None;
                let mut line = None;
                let mut column = None;
                let mut time = None;
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "page" => {
                            if page.replace(map.next_value::<u32>()?).is_some() {
                                return Err(de::Error::duplicate_field("page"));
                            }
                        }
                        "line" => {
                            if line.replace(map.next_value::<u32>()?).is_some() {
                                return Err(de::Error::duplicate_field("line"));
                            }
                        }
                        "column" => {
                            if column.replace(map.next_value::<u32>()?).is_some() {
                                return Err(de::Error::duplicate_field("column"));
                            }
                        }
                        "time" => {
                            if time.replace(map.next_value::<f64>()?).is_some() {
                                return Err(de::Error::duplicate_field("time"));
                            }
                        }
                        other => {
                            return Err(de::Error::unknown_field(
                                other,
                                &["page", "line", "column", "time"],
                            ));
                        }
                    }
                }
                match (page, line, column, time) {
                    (Some(page), None, None, None) => {
                        SearchTarget::page(page).map_err(de::Error::custom)
                    }
                    (None, Some(line), column, None) => {
                        SearchTarget::line(line, column).map_err(de::Error::custom)
                    }
                    (None, None, None, Some(time)) => {
                        SearchTarget::time(time).map_err(de::Error::custom)
                    }
                    _ => Err(de::Error::custom(
                        "search target must contain exactly one of page, line, or time",
                    )),
                }
            }
        }

        deserializer.deserialize_map(TargetVisitor)
    }
}

/// A single search result returned by a search provider plugin.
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
    /// Whether the matched path is a directory.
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
