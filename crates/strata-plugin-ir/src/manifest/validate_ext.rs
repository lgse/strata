// SPDX-License-Identifier: MIT

use std::collections::HashSet;
use std::path::{Component, Path};

use crate::annotations::{
    MAX_ALLOWED_PROGRAMS, MAX_ANCESTOR_MARKERS, MAX_CHILD_MARKERS, MAX_COLUMN_ID_BYTES,
    MAX_COLUMN_TITLE_BYTES, MAX_COLUMN_WIDTH, MAX_COLUMNS_PER_PLUGIN, MAX_WATCH_ROOT_PATHS,
    MIN_COLUMN_WIDTH,
};

use super::{
    AnnotationMatcher, Capability, ColumnDeclaration, ManifestError, PluginKind, PluginManifest,
    ProcessPolicy, ProcessScope, SettingFieldKind, SettingFieldSchema, validation_err,
};

pub(super) fn validate_annotations_and_process(
    manifest: &PluginManifest,
) -> Result<(), ManifestError> {
    if manifest.has_kind(PluginKind::Annotations) && manifest.api_version < 2 {
        return Err(validation_err(
            &manifest.id,
            "annotations plugins require api_version >= 2",
        ));
    }
    if let Some(ref annotations) = manifest.annotations {
        validate_annotation_matcher(&manifest.id, annotations, &manifest.settings_schema)?;
    }
    if let Some(ref process) = manifest.process {
        validate_process_policy(manifest, process)?;
    }
    Ok(())
}

fn validate_annotation_matcher(
    plugin_id: &str,
    matcher: &AnnotationMatcher,
    settings_schema: &[SettingFieldSchema],
) -> Result<(), ManifestError> {
    validate_rel_path_list(
        plugin_id,
        "[annotations].ancestor_markers",
        &matcher.ancestor_markers,
        MAX_ANCESTOR_MARKERS,
    )?;
    validate_single_segment_list(
        plugin_id,
        "[annotations].child_markers",
        &matcher.child_markers,
        MAX_CHILD_MARKERS,
    )?;
    validate_rel_path_list(
        plugin_id,
        "[annotations].watch_root_paths",
        &matcher.watch_root_paths,
        MAX_WATCH_ROOT_PATHS,
    )?;
    if let Some(ref setting_key) = matcher.exclude_paths_setting {
        validate_exclude_paths_setting(plugin_id, setting_key, settings_schema)?;
    }
    validate_columns(plugin_id, &matcher.columns)?;
    Ok(())
}

fn validate_rel_path_list(
    plugin_id: &str,
    field: &str,
    paths: &[String],
    max_entries: usize,
) -> Result<(), ManifestError> {
    if paths.len() > max_entries {
        return Err(validation_err(
            plugin_id,
            format!("{field} may contain at most {max_entries} entries"),
        ));
    }
    for entry in paths {
        validate_safe_rel_path(plugin_id, field, entry)?;
    }
    Ok(())
}

fn validate_safe_rel_path(plugin_id: &str, field: &str, raw: &str) -> Result<(), ManifestError> {
    if raw.trim().is_empty() || raw.contains('\0') || raw.contains('\\') || raw.starts_with('/') {
        return Err(validation_err(
            plugin_id,
            format!("{field} entry '{raw}' must be a non-empty relative POSIX path"),
        ));
    }
    let mut has_normal = false;
    for comp in Path::new(raw).components() {
        match comp {
            Component::Normal(_) => has_normal = true,
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(validation_err(
                    plugin_id,
                    format!("{field} entry '{raw}' must not escape root"),
                ));
            }
        }
    }
    if !has_normal {
        return Err(validation_err(
            plugin_id,
            format!("{field} entry '{raw}' must contain a path segment"),
        ));
    }
    Ok(())
}

fn validate_single_segment_list(
    plugin_id: &str,
    field: &str,
    segments: &[String],
    max_entries: usize,
) -> Result<(), ManifestError> {
    if segments.len() > max_entries {
        return Err(validation_err(
            plugin_id,
            format!("{field} may contain at most {max_entries} entries"),
        ));
    }
    for seg in segments {
        let invalid = seg.trim().is_empty()
            || seg == "."
            || seg == ".."
            || seg.contains('/')
            || seg.contains('\\')
            || seg.contains('\0');
        if invalid {
            return Err(validation_err(
                plugin_id,
                format!("{field} entry '{seg}' must be a single relative path segment"),
            ));
        }
    }
    Ok(())
}

fn validate_exclude_paths_setting(
    plugin_id: &str,
    key: &str,
    settings_schema: &[SettingFieldSchema],
) -> Result<(), ManifestError> {
    if key.trim().is_empty() || key.chars().any(char::is_whitespace) {
        return Err(validation_err(
            plugin_id,
            "[annotations].exclude_paths_setting must be a non-empty setting key",
        ));
    }
    let matches_string_list = settings_schema
        .iter()
        .any(|f| f.key == key && matches!(f.kind, SettingFieldKind::StringList));
    if !matches_string_list {
        return Err(validation_err(
            plugin_id,
            format!(
                "[annotations].exclude_paths_setting '{key}' must reference a string_list field in [[settings_schema]]"
            ),
        ));
    }
    Ok(())
}

fn validate_columns(plugin_id: &str, columns: &[ColumnDeclaration]) -> Result<(), ManifestError> {
    if columns.len() > MAX_COLUMNS_PER_PLUGIN {
        return Err(validation_err(
            plugin_id,
            format!("[[annotations.columns]] may declare at most {MAX_COLUMNS_PER_PLUGIN} columns"),
        ));
    }
    let mut seen_ids = HashSet::new();
    for col in columns {
        validate_column(plugin_id, col, &mut seen_ids)?;
    }
    Ok(())
}

fn validate_column<'a>(
    plugin_id: &str,
    col: &'a ColumnDeclaration,
    seen_ids: &mut HashSet<&'a str>,
) -> Result<(), ManifestError> {
    if !is_valid_column_id(&col.id) {
        return Err(validation_err(
            plugin_id,
            format!(
                "column id '{}' must be 1..={MAX_COLUMN_ID_BYTES} ASCII chars matching [a-z0-9_-]",
                col.id
            ),
        ));
    }
    if !seen_ids.insert(col.id.as_str()) {
        return Err(validation_err(
            plugin_id,
            format!("duplicate annotation column id '{}'", col.id),
        ));
    }
    if col.title.trim().is_empty() || col.title.len() > MAX_COLUMN_TITLE_BYTES {
        return Err(validation_err(
            plugin_id,
            format!(
                "column '{}' title must be non-empty and at most {MAX_COLUMN_TITLE_BYTES} bytes",
                col.id
            ),
        ));
    }
    validate_column_layout_and_sort(plugin_id, col)
}

fn validate_column_layout_and_sort(
    plugin_id: &str,
    col: &ColumnDeclaration,
) -> Result<(), ManifestError> {
    if !(MIN_COLUMN_WIDTH..=MAX_COLUMN_WIDTH).contains(&col.width) {
        return Err(validation_err(
            plugin_id,
            format!(
                "column '{}' width {} must be in {MIN_COLUMN_WIDTH}..={MAX_COLUMN_WIDTH}",
                col.id, col.width
            ),
        ));
    }
    if !(MIN_COLUMN_WIDTH..=col.width).contains(&col.min_width) {
        return Err(validation_err(
            plugin_id,
            format!(
                "column '{}' min_width {} must be in {MIN_COLUMN_WIDTH}..={}",
                col.id, col.min_width, col.width
            ),
        ));
    }
    if let Some(rank) = col.default_sort_rank
        && !rank.is_finite()
    {
        return Err(validation_err(
            plugin_id,
            format!("column '{}' default_sort_rank must be finite", col.id),
        ));
    }
    if let Some(ref after) = col.default_after
        && !is_valid_column_id(after)
    {
        return Err(validation_err(
            plugin_id,
            format!("column '{}' default_after '{after}' is invalid", col.id),
        ));
    }
    Ok(())
}

fn is_valid_column_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_COLUMN_ID_BYTES
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
}

fn validate_process_policy(
    manifest: &PluginManifest,
    process: &ProcessPolicy,
) -> Result<(), ManifestError> {
    if !manifest.has_capability(Capability::Process) {
        return Err(validation_err(
            &manifest.id,
            "[process] section requires 'process' in capabilities",
        ));
    }
    if process.scope == ProcessScope::AncestorRoot {
        let has_markers = manifest
            .annotations
            .as_ref()
            .is_some_and(|a| !a.ancestor_markers.is_empty());
        if !has_markers {
            return Err(validation_err(
                &manifest.id,
                "[process].scope = 'ancestor_root' requires non-empty [annotations].ancestor_markers",
            ));
        }
    }
    if process.allowed_programs.len() > MAX_ALLOWED_PROGRAMS {
        return Err(validation_err(
            &manifest.id,
            format!(
                "[process].allowed_programs may contain at most {MAX_ALLOWED_PROGRAMS} entries"
            ),
        ));
    }
    for prog in &process.allowed_programs {
        if !is_valid_program_name(prog) {
            return Err(validation_err(
                &manifest.id,
                format!(
                    "[process].allowed_programs entry '{prog}' must be a single command name matching [A-Za-z0-9._+-]"
                ),
            ));
        }
    }
    Ok(())
}

fn is_valid_program_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'+' | b'-'))
}
