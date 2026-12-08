// SPDX-License-Identifier: MIT

//! Multi-plugin composition for directory annotations.
//!
//! Orders matching plugins deterministically by `(manifest.annotations.priority DESC, manifest.id ASC)`
//! and enforces global/per-plugin caps for columns, header badges, and accessible descriptions.

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashSet};

use strata_plugin_ir::{
    AnnotationTone, ColumnAlign, ColumnCell, ColumnDeclaration, ColumnSortDir, DirectoryAnnotation,
    HeaderBadge, ItemAnnotation, ItemBadge, MAX_ACTIVE_PLUGIN_COLUMNS, MAX_COLUMNS_PER_PLUGIN,
    MAX_HEADER_BADGES_GLOBAL, MAX_HEADER_BADGES_PER_PLUGIN, PluginManifest, PluginSource,
};

/// Maximum UTF-8 byte length of a composed per-item accessible description.
pub(crate) const MAX_COMPOSED_A11Y_BYTES: usize = 256;

/// Single active plugin's contribution into [`compose_directory_annotations`].
pub(crate) struct PluginAnnotationInput<'a> {
    pub(crate) manifest: &'a PluginManifest,
    pub(crate) source: PluginSource,
    pub(crate) annotation: &'a DirectoryAnnotation,
}

/// Composed annotation state for a single direct child entry in a directory.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct ComposedItemAnnotation {
    pub(crate) badge: Option<ItemBadge>,
    /// Priority of the winning badge plugin (`>= 0` beats `file_providers` raster badges; `< 0` yields).
    pub(crate) badge_priority: i32,
    pub(crate) dimmed: bool,
    pub(crate) name_tone: Option<AnnotationTone>,
    pub(crate) name_color: Option<String>,
    /// Merged cells keyed by namespaced column ID (`"plugin:<plugin_id>:<col_id>"`).
    pub(crate) cells: BTreeMap<String, ColumnCell>,
    /// Additive deduplicated accessible label, capped at 256 bytes.
    pub(crate) a11y_label: Option<String>,
}

impl ComposedItemAnnotation {
    /// Returns `true` when this item has a plugin badge that takes precedence over external
    /// `file_providers` raster badges (`priority >= 0`).
    #[must_use]
    pub(crate) fn badge_beats_file_providers(&self) -> bool {
        self.badge.is_some() && self.badge_priority >= 0
    }
}

/// Declarative List view column contributed by an active annotation plugin.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ComposedColumn {
    pub(crate) column_id: String,
    pub(crate) plugin_id: String,
    pub(crate) col_key: String,
    pub(crate) title: String,
    pub(crate) width: i32,
    pub(crate) min_width: i32,
    pub(crate) align: ColumnAlign,
    pub(crate) sortable: bool,
    pub(crate) default_sort_dir: ColumnSortDir,
    pub(crate) default_sort_rank: Option<f64>,
    pub(crate) auto_show: bool,
    pub(crate) default_after: String,
    pub(crate) plugin_priority: i32,
}

/// Directory-level header bar pill contributed by an active annotation plugin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ComposedHeaderBadge {
    pub(crate) plugin_id: String,
    pub(crate) plugin_name: String,
    pub(crate) badge: HeaderBadge,
}

/// Complete composed annotations for a directory, ready for zero-I/O UI rendering.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct ComposedDirectoryAnnotation {
    pub(crate) columns: Vec<ComposedColumn>,
    pub(crate) header_badges: Vec<ComposedHeaderBadge>,
    pub(crate) items: BTreeMap<String, ComposedItemAnnotation>,
}

impl ComposedDirectoryAnnotation {
    /// Returns `true` when no columns, header pills, or item decorations were contributed.
    #[cfg_attr(not(test), expect(dead_code, reason = "Wave 3A UI integration API"))]
    #[must_use]
    pub(crate) fn is_empty(&self) -> bool {
        self.columns.is_empty() && self.header_badges.is_empty() && self.items.is_empty()
    }
}

/// Builds the canonical namespaced column ID `"plugin:<plugin_id>:<col_id>"`.
#[must_use]
pub(crate) fn plugin_column_id(plugin_id: &str, col_key: &str) -> String {
    format!("plugin:{plugin_id}:{col_key}")
}

/// Composes multiple plugins' [`DirectoryAnnotation`] outputs deterministically by
/// `(manifest.annotations.priority DESC, manifest.id ASC)`.
#[must_use]
pub(crate) fn compose_directory_annotations(
    inputs: &[PluginAnnotationInput<'_>],
) -> ComposedDirectoryAnnotation {
    if inputs.is_empty() {
        return ComposedDirectoryAnnotation::default();
    }

    let mut ordered: Vec<&PluginAnnotationInput<'_>> = inputs.iter().collect();
    ordered.sort_by(|a, b| {
        let a_prio = annotation_priority(a.manifest);
        let b_prio = annotation_priority(b.manifest);
        (Reverse(a_prio), a.manifest.id.as_str()).cmp(&(Reverse(b_prio), b.manifest.id.as_str()))
    });

    let mut columns = Vec::new();
    let mut header_badges = Vec::new();
    let mut item_builders: BTreeMap<String, ItemBuilder> = BTreeMap::new();

    for input in ordered {
        let prio = annotation_priority(input.manifest);
        let active_col_keys = collect_plugin_columns(input, prio, &mut columns);
        collect_plugin_header_badges(input, &mut header_badges);

        for (name, item) in &input.annotation.items {
            let entry = item_builders.entry(name.clone()).or_default();
            entry.merge(input.manifest.id.as_str(), prio, item, &active_col_keys);
        }
    }

    let items = item_builders
        .into_iter()
        .map(|(name, builder)| (name, builder.finish()))
        .collect();

    ComposedDirectoryAnnotation {
        columns,
        header_badges,
        items,
    }
}

fn annotation_priority(manifest: &PluginManifest) -> i32 {
    manifest.annotations.as_ref().map_or(0, |a| a.priority)
}

fn localize_for_source(source: PluginSource, text: &str) -> String {
    if source == PluginSource::Bundled {
        strata_core::i18n::tr(text)
    } else {
        text.to_owned()
    }
}

fn collect_plugin_columns(
    input: &PluginAnnotationInput<'_>,
    plugin_priority: i32,
    out: &mut Vec<ComposedColumn>,
) -> HashSet<String> {
    let mut accepted = HashSet::new();
    if !input.annotation.active {
        return accepted;
    }
    let Some(matcher) = input.manifest.annotations.as_ref() else {
        return accepted;
    };
    for col in matcher.columns.iter().take(MAX_COLUMNS_PER_PLUGIN) {
        if out.len() >= MAX_ACTIVE_PLUGIN_COLUMNS {
            break;
        }
        accepted.insert(col.id.clone());
        out.push(build_composed_column(
            &input.manifest.id,
            input.source,
            plugin_priority,
            col,
        ));
    }
    accepted
}

fn build_composed_column(
    plugin_id: &str,
    source: PluginSource,
    plugin_priority: i32,
    col: &ColumnDeclaration,
) -> ComposedColumn {
    ComposedColumn {
        column_id: plugin_column_id(plugin_id, &col.id),
        plugin_id: plugin_id.to_owned(),
        col_key: col.id.clone(),
        title: localize_for_source(source, &col.title),
        width: col.width,
        min_width: col.min_width,
        align: col.align,
        sortable: col.sortable,
        default_sort_dir: col.default_sort_dir,
        default_sort_rank: col.default_sort_rank,
        auto_show: col.auto_show,
        default_after: col.effective_default_after().to_owned(),
        plugin_priority,
    }
}

fn collect_plugin_header_badges(
    input: &PluginAnnotationInput<'_>,
    out: &mut Vec<ComposedHeaderBadge>,
) {
    if !input.annotation.active || out.len() >= MAX_HEADER_BADGES_GLOBAL {
        return;
    }
    let plugin_name = localize_for_source(input.source, &input.manifest.name);
    for badge in input
        .annotation
        .header_badges
        .iter()
        .take(MAX_HEADER_BADGES_PER_PLUGIN)
    {
        if out.len() >= MAX_HEADER_BADGES_GLOBAL {
            break;
        }
        out.push(ComposedHeaderBadge {
            plugin_id: input.manifest.id.clone(),
            plugin_name: plugin_name.clone(),
            badge: badge.clone(),
        });
    }
}

#[derive(Default)]
struct ItemBuilder {
    badge: Option<(ItemBadge, i32)>,
    dimmed: bool,
    name_tone: Option<AnnotationTone>,
    name_color: Option<String>,
    cells: BTreeMap<String, ColumnCell>,
    a11y_parts: Vec<String>,
}

impl ItemBuilder {
    fn merge(
        &mut self,
        plugin_id: &str,
        priority: i32,
        item: &ItemAnnotation,
        active_col_keys: &HashSet<String>,
    ) {
        if self.badge.is_none()
            && let Some(badge) = &item.badge
        {
            self.badge = Some((badge.clone(), priority));
        }
        self.dimmed |= item.dimmed;
        if self.name_tone.is_none() && self.name_color.is_none() {
            self.name_tone = item.name_tone;
            self.name_color = item.name_color.clone();
        }
        for (col_key, cell) in &item.cells {
            if active_col_keys.contains(col_key) {
                let namespaced = plugin_column_id(plugin_id, col_key);
                self.cells.entry(namespaced).or_insert_with(|| cell.clone());
            }
        }
        if let Some(raw_label) = item.a11y_label.as_deref() {
            let trimmed = raw_label.trim();
            if !trimmed.is_empty() && !self.a11y_parts.iter().any(|existing| existing == trimmed) {
                self.a11y_parts.push(trimmed.to_owned());
            }
        }
    }

    fn finish(self) -> ComposedItemAnnotation {
        let (badge, badge_priority) = match self.badge {
            Some((b, prio)) => (Some(b), prio),
            None => (None, 0),
        };
        let a11y_label = join_a11y_labels(&self.a11y_parts);
        ComposedItemAnnotation {
            badge,
            badge_priority,
            dimmed: self.dimmed,
            name_tone: self.name_tone,
            name_color: self.name_color,
            cells: self.cells,
            a11y_label,
        }
    }
}

fn join_a11y_labels(parts: &[String]) -> Option<String> {
    if parts.is_empty() {
        return None;
    }
    let joined = parts.join(", ");
    let truncated = truncate_utf8(&joined, MAX_COMPOSED_A11Y_BYTES)
        .trim_end_matches([',', ' '])
        .to_owned();
    if truncated.is_empty() {
        None
    } else {
        Some(truncated)
    }
}

fn truncate_utf8(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}
