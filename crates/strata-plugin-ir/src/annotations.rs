// SPDX-License-Identifier: MIT

//! Data types and resource limits for directory & item annotation plugins (`api_version = 2`).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Maximum direct subdirectories probed for `[annotations].child_markers` per directory.
pub const MAX_CHILD_MARKER_PROBES: usize = 128;
/// Maximum directory entries passed to `M.annotate_directory(ctx)` before setting `entries_truncated`.
pub const MAX_ANNOTATE_INPUT_ENTRIES: usize = 10_000;
/// Maximum item annotations retained from a single `M.annotate_directory` return table.
pub const MAX_ANNOTATED_ITEMS: usize = 10_000;
/// Maximum declarative columns a single plugin may declare in `[[annotations.columns]]`.
pub const MAX_COLUMNS_PER_PLUGIN: usize = 4;
/// Maximum active plugin columns composed simultaneously in List view.
pub const MAX_ACTIVE_PLUGIN_COLUMNS: usize = 8;
/// Maximum header pills retained from a single plugin.
pub const MAX_HEADER_BADGES_PER_PLUGIN: usize = 2;
/// Maximum header pills composed simultaneously across all active plugins.
pub const MAX_HEADER_BADGES_GLOBAL: usize = 3;
/// Maximum byte length for sanitized [`ColumnCell::text`].
pub const MAX_CELL_TEXT_BYTES: usize = 64;
/// Maximum byte length for sanitized [`ColumnCell::sort_text`].
pub const MAX_SORT_TEXT_BYTES: usize = 128;
/// Maximum byte length for sanitized [`HeaderBadge::text`].
pub const MAX_HEADER_TEXT_BYTES: usize = 80;
/// Maximum byte length for sanitized [`ItemAnnotation::a11y_label`].
pub const MAX_A11Y_LABEL_BYTES: usize = 128;
/// Maximum byte length for [`HeaderBadge::copy_text`].
pub const MAX_COPY_TEXT_BYTES: usize = 256;
/// Maximum byte length for sanitized [`ItemBadge::icon`] / [`HeaderBadge::icon`].
pub const MAX_BADGE_ICON_BYTES: usize = 64;
/// Maximum byte length for sanitized [`ItemBadge::label`].
pub const MAX_BADGE_LABEL_BYTES: usize = 64;
/// Maximum byte length for sanitized [`HeaderBadge::id`].
pub const MAX_HEADER_ID_BYTES: usize = 64;
/// Minimum clamped `ttl_ms` accepted from an annotation plugin.
pub const MIN_ANNOTATION_TTL_MS: u64 = 500;
/// Maximum clamped `ttl_ms` accepted from an annotation plugin.
pub const MAX_ANNOTATION_TTL_MS: u64 = 60_000;
/// Maximum `strata.process.run` invocations allowed within a single `annotate_directory` call.
pub const MAX_PROCESS_RUNS_PER_ANNOTATE: usize = 4;
/// Maximum entries allowed in `[annotations].ancestor_markers`.
pub const MAX_ANCESTOR_MARKERS: usize = 8;
/// Maximum entries allowed in `[annotations].child_markers`.
pub const MAX_CHILD_MARKERS: usize = 8;
/// Maximum entries allowed in `[annotations].watch_root_paths`.
pub const MAX_WATCH_ROOT_PATHS: usize = 16;
/// Maximum entries allowed in `[process].allowed_programs`.
pub const MAX_ALLOWED_PROGRAMS: usize = 8;
/// Minimum width in points for a declarative plugin column.
pub const MIN_COLUMN_WIDTH: i32 = 48;
/// Maximum width in points for a declarative plugin column.
pub const MAX_COLUMN_WIDTH: i32 = 600;
/// Default width in points for a declarative plugin column.
pub const DEFAULT_COLUMN_WIDTH: i32 = 120;
/// Maximum length in bytes for a declarative column `id`.
pub const MAX_COLUMN_ID_BYTES: usize = 32;
/// Maximum length in bytes for a declarative column `title`.
pub const MAX_COLUMN_TITLE_BYTES: usize = 48;

/// Closed semantic tone vocabulary resolved dynamically against the active theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AnnotationTone {
    Neutral,
    Muted,
    Accent,
    Info,
    Success,
    Warning,
    Danger,
}

impl AnnotationTone {
    /// Parses a kebab-case tone name emitted by Luau plugins.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "neutral" => Some(Self::Neutral),
            "muted" => Some(Self::Muted),
            "accent" => Some(Self::Accent),
            "info" => Some(Self::Info),
            "success" => Some(Self::Success),
            "warning" => Some(Self::Warning),
            "danger" => Some(Self::Danger),
            _ => None,
        }
    }

    /// Canonical kebab-case string representation.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Neutral => "neutral",
            Self::Muted => "muted",
            Self::Accent => "accent",
            Self::Info => "info",
            Self::Success => "success",
            Self::Warning => "warning",
            Self::Danger => "danger",
        }
    }
}

/// Visual style of a per-item corner badge overlay.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ItemBadgeStyle {
    #[default]
    Icon,
    Dot,
}

impl ItemBadgeStyle {
    /// Parses a kebab-case badge style name emitted by Luau plugins.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "icon" => Some(Self::Icon),
            "dot" => Some(Self::Dot),
            _ => None,
        }
    }
}

/// Validates and normalizes an explicit `#RRGGBB` (or `#RRGGBBAA` when `allow_alpha` is `true`)
/// hex colour string into canonical lowercase form.
#[must_use]
pub fn normalize_hex_color(raw: &str, allow_alpha: bool) -> Option<String> {
    let trimmed = raw.trim();
    let hex = trimmed.strip_prefix('#')?;
    let valid_len = hex.len() == 6 || (allow_alpha && hex.len() == 8);
    if !valid_len || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some(trimmed.to_ascii_lowercase())
}

/// Returns `true` when `raw` is a valid `#RRGGBB` (or `#RRGGBBAA` when `allow_alpha` is `true`)
/// hex colour string.
#[must_use]
pub fn is_valid_hex_color(raw: &str, allow_alpha: bool) -> bool {
    normalize_hex_color(raw, allow_alpha).is_some()
}

/// Per-item corner chip or dot overlay.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ItemBadge {
    pub tone: AnnotationTone,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default)]
    pub style: ItemBadgeStyle,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// Per-item cell rendered in a plugin-contributed List view column.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ColumnCell {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tone: Option<AnnotationTone>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default)]
    pub muted: bool,
    #[serde(default)]
    pub mono: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sort_rank: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sort_text: Option<String>,
}

/// Complete visual and sorting annotation for a single direct child entry.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ItemAnnotation {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub badge: Option<ItemBadge>,
    #[serde(default)]
    pub dimmed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name_tone: Option<AnnotationTone>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name_color: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub cells: BTreeMap<String, ColumnCell>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub a11y_label: Option<String>,
}

fn default_neutral() -> AnnotationTone {
    AnnotationTone::Neutral
}

/// Directory-level indicator pill shown beside breadcrumbs in the window header bar.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct HeaderBadge {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default = "default_neutral")]
    pub tone: AnnotationTone,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copy_text: Option<String>,
}

/// Output returned by an annotation plugin's `M.annotate_directory(ctx)` hook.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DirectoryAnnotation {
    /// When `false`, item annotations still apply (e.g. parent-dir clean repo chips),
    /// but `auto_show` columns and header badges are suppressed for this directory.
    pub active: bool,
    #[serde(default)]
    pub header_badges: Vec<HeaderBadge>,
    /// Keyed by direct child native filename (lossy UTF-8 projection).
    #[serde(default)]
    pub items: BTreeMap<String, ItemAnnotation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttl_ms: Option<u64>,
}

/// Reason a directory annotation pass was triggered.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnnotateTrigger {
    #[default]
    Load,
    FsChange,
    ConfigChange,
    Manual,
    Focus,
}

/// Lightweight entry metadata passed inside [`DirectoryAnnotateCtx::entries`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectoryEntryInfo {
    pub name: String,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub is_hidden: bool,
}

/// Input context passed to `M.annotate_directory(ctx)`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DirectoryAnnotateCtx {
    pub dir: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope_root: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rel_dir: Option<String>,
    pub scope_epoch: u64,
    #[serde(default)]
    pub matched_children: Vec<String>,
    #[serde(default)]
    pub present_watch_paths: Vec<String>,
    #[serde(default)]
    pub entries: Vec<DirectoryEntryInfo>,
    #[serde(default)]
    pub entries_truncated: bool,
    #[serde(default)]
    pub config: serde_json::Map<String, serde_json::Value>,
    #[serde(default)]
    pub trigger: AnnotateTrigger,
}

#[cfg(test)]
mod tests;
