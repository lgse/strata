// SPDX-License-Identifier: MIT

//! Lowering and strict sanitization of Luau `M.annotate_directory` return tables into
//! [`strata_plugin_ir::DirectoryAnnotation`].

use std::collections::{BTreeMap, HashSet};

use mlua::{Table, Value};
use strata_plugin_ir::{
    AnnotationTone, ColumnCell, DirectoryAnnotation, HeaderBadge, ItemAnnotation, ItemBadge,
    ItemBadgeStyle, MAX_A11Y_LABEL_BYTES, MAX_ANNOTATED_ITEMS, MAX_ANNOTATION_TTL_MS,
    MAX_BADGE_ICON_BYTES, MAX_BADGE_LABEL_BYTES, MAX_CELL_TEXT_BYTES, MAX_COPY_TEXT_BYTES,
    MAX_HEADER_BADGES_PER_PLUGIN, MAX_HEADER_ID_BYTES, MAX_HEADER_TEXT_BYTES, MAX_SORT_TEXT_BYTES,
    MIN_ANNOTATION_TTL_MS, normalize_hex_color,
};

use crate::error::LuauError;

/// Lowers a Luau `M.annotate_directory(ctx)` return value into [`DirectoryAnnotation`],
/// enforcing every sanitization rule and hard resource cap.
pub fn parse_directory_annotation(
    value: &Value,
    declared_columns: &HashSet<&str>,
) -> Result<Option<DirectoryAnnotation>, LuauError> {
    let path = "directory_annotation";
    match value {
        Value::Nil => Ok(None),
        Value::Table(table) => {
            parse_directory_annotation_table(table, declared_columns, path).map(Some)
        }
        other => Err(lower_err(
            path,
            format!(
                "annotate_directory() must return a table or nil, got {}",
                other.type_name()
            ),
        )),
    }
}

fn parse_directory_annotation_table(
    table: &Table,
    declared_columns: &HashSet<&str>,
    path: &str,
) -> Result<DirectoryAnnotation, LuauError> {
    let active = opt_bool(table, "active", path)?.unwrap_or(true);
    let header_badges = parse_header_badges(table, path)?;
    let items = parse_items(table, declared_columns, path)?;
    let ttl_ms = parse_ttl_ms(table, path)?;

    Ok(DirectoryAnnotation {
        active,
        header_badges,
        items,
        ttl_ms,
    })
}

fn parse_header_badges(table: &Table, path: &str) -> Result<Vec<HeaderBadge>, LuauError> {
    let field_path = format!("{path}.header_badges");
    let arr = match raw_get(table, "header_badges", path)? {
        Value::Nil => return Ok(Vec::new()),
        Value::Table(arr) => arr,
        other => {
            return Err(lower_err(
                &field_path,
                format!("expected array table, got {}", other.type_name()),
            ));
        }
    };

    let len = arr.raw_len();
    let mut out = Vec::with_capacity(len.min(MAX_HEADER_BADGES_PER_PLUGIN));
    for i in 1..=len {
        if out.len() >= MAX_HEADER_BADGES_PER_PLUGIN {
            break;
        }
        let item_path = format!("{field_path}[{i}]");
        let val = arr
            .raw_get::<Value>(i)
            .map_err(|e| lower_err(&item_path, e.to_string()))?;
        let Value::Table(entry) = val else {
            return Err(lower_err(&item_path, "header badge must be a table"));
        };
        if let Some(badge) = parse_header_badge(&entry, &item_path)? {
            out.push(badge);
        }
    }
    Ok(out)
}

fn parse_header_badge(table: &Table, path: &str) -> Result<Option<HeaderBadge>, LuauError> {
    let raw_text = req_string(table, "text", path)?;
    let text = sanitize_display_text(&raw_text, MAX_HEADER_TEXT_BYTES);
    if text.trim().is_empty() {
        return Ok(None);
    }
    let id = opt_string(table, "id", path)?
        .map(|s| sanitize_display_text(&s, MAX_HEADER_ID_BYTES))
        .filter(|s| !s.trim().is_empty());
    let icon = opt_string(table, "icon", path)?
        .map(|s| sanitize_display_text(&s, MAX_BADGE_ICON_BYTES))
        .filter(|s| !s.trim().is_empty());
    let tone = parse_opt_tone(table, "tone", path)?.unwrap_or(AnnotationTone::Neutral);
    let color = parse_opt_hex_color(table, "color", path)?;
    let copy_text = opt_string(table, "copy_text", path)?
        .and_then(|s| sanitize_copy_text(&s, MAX_COPY_TEXT_BYTES));

    Ok(Some(HeaderBadge {
        id,
        text,
        icon,
        tone,
        color,
        copy_text,
    }))
}

fn parse_items(
    table: &Table,
    declared_columns: &HashSet<&str>,
    path: &str,
) -> Result<BTreeMap<String, ItemAnnotation>, LuauError> {
    let field_path = format!("{path}.items");
    let map = match raw_get(table, "items", path)? {
        Value::Nil => return Ok(BTreeMap::new()),
        Value::Table(map) => map,
        other => {
            return Err(lower_err(
                &field_path,
                format!("expected map table, got {}", other.type_name()),
            ));
        }
    };

    let mut items = BTreeMap::new();
    for pair in map.pairs::<Value, Value>() {
        if items.len() >= MAX_ANNOTATED_ITEMS {
            break;
        }
        let (key_val, item_val) = pair.map_err(|e| lower_err(&field_path, e.to_string()))?;
        let Value::String(key_str) = key_val else {
            continue;
        };
        let Ok(name) = key_str.to_str() else {
            continue;
        };
        if name.is_empty() || name.contains('\0') {
            continue;
        }
        let item_path = format!("{field_path}[{name}]");
        match item_val {
            Value::Nil => continue,
            Value::Table(item_tbl) => {
                let parsed = parse_item_annotation(&item_tbl, declared_columns, &item_path)?;
                items.insert(name.to_owned(), parsed);
            }
            other => {
                return Err(lower_err(
                    &item_path,
                    format!("expected item annotation table, got {}", other.type_name()),
                ));
            }
        }
    }
    Ok(items)
}

fn parse_item_annotation(
    table: &Table,
    declared_columns: &HashSet<&str>,
    path: &str,
) -> Result<ItemAnnotation, LuauError> {
    let badge = match raw_get(table, "badge", path)? {
        Value::Nil => None,
        Value::Table(badge_tbl) => Some(parse_item_badge(&badge_tbl, &format!("{path}.badge"))?),
        other => {
            return Err(lower_err(
                &format!("{path}.badge"),
                format!("expected badge table, got {}", other.type_name()),
            ));
        }
    };
    let dimmed = opt_bool(table, "dimmed", path)?.unwrap_or(false);
    let name_tone = parse_opt_tone(table, "name_tone", path)?;
    let name_color = parse_opt_hex_color(table, "name_color", path)?;
    let cells = parse_cells(table, declared_columns, path)?;
    let a11y_label = opt_string(table, "a11y_label", path)?
        .map(|s| sanitize_display_text(&s, MAX_A11Y_LABEL_BYTES))
        .filter(|s| !s.trim().is_empty());

    Ok(ItemAnnotation {
        badge,
        dimmed,
        name_tone,
        name_color,
        cells,
        a11y_label,
    })
}

fn parse_item_badge(table: &Table, path: &str) -> Result<ItemBadge, LuauError> {
    let tone = parse_opt_tone(table, "tone", path)?.ok_or_else(|| {
        lower_err(
            &format!("{path}.tone"),
            "badge requires a valid 'tone' string",
        )
    })?;
    let color = parse_opt_hex_color(table, "color", path)?;
    let style = match opt_string(table, "style", path)? {
        None => ItemBadgeStyle::Icon,
        Some(raw) => ItemBadgeStyle::from_name(&raw).ok_or_else(|| {
            lower_err(
                &format!("{path}.style"),
                format!("unknown badge style '{raw}' (expected 'icon' or 'dot')"),
            )
        })?,
    };
    let icon = opt_string(table, "icon", path)?
        .map(|s| sanitize_display_text(&s, MAX_BADGE_ICON_BYTES))
        .filter(|s| !s.trim().is_empty());
    let label = opt_string(table, "label", path)?
        .map(|s| sanitize_display_text(&s, MAX_BADGE_LABEL_BYTES))
        .filter(|s| !s.trim().is_empty());

    Ok(ItemBadge {
        tone,
        color,
        style,
        icon,
        label,
    })
}

fn parse_cells(
    table: &Table,
    declared_columns: &HashSet<&str>,
    path: &str,
) -> Result<BTreeMap<String, ColumnCell>, LuauError> {
    let field_path = format!("{path}.cells");
    let map = match raw_get(table, "cells", path)? {
        Value::Nil => return Ok(BTreeMap::new()),
        Value::Table(map) => map,
        other => {
            return Err(lower_err(
                &field_path,
                format!("expected cells map table, got {}", other.type_name()),
            ));
        }
    };

    let mut cells = BTreeMap::new();
    for pair in map.pairs::<Value, Value>() {
        let (key_val, cell_val) = pair.map_err(|e| lower_err(&field_path, e.to_string()))?;
        let Value::String(key_str) = key_val else {
            continue;
        };
        let Ok(col_id) = key_str.to_str() else {
            continue;
        };
        if !declared_columns.contains(col_id.as_ref()) {
            continue;
        }
        let cell_path = format!("{field_path}[{col_id}]");
        match cell_val {
            Value::Nil => continue,
            Value::Table(cell_tbl) => {
                let cell = parse_column_cell(&cell_tbl, &cell_path)?;
                cells.insert(col_id.to_owned(), cell);
            }
            other => {
                return Err(lower_err(
                    &cell_path,
                    format!("expected column cell table, got {}", other.type_name()),
                ));
            }
        }
    }
    Ok(cells)
}

fn parse_column_cell(table: &Table, path: &str) -> Result<ColumnCell, LuauError> {
    let raw_text = req_string(table, "text", path)?;
    let text = sanitize_display_text(&raw_text, MAX_CELL_TEXT_BYTES);
    let tone = parse_opt_tone(table, "tone", path)?;
    let color = parse_opt_hex_color(table, "color", path)?;
    let muted = opt_bool(table, "muted", path)?.unwrap_or(false);
    let mono = opt_bool(table, "mono", path)?.unwrap_or(false);
    let sort_rank = parse_opt_finite_f64(table, "sort_rank", path)?;
    let sort_text = opt_string(table, "sort_text", path)?
        .map(|s| sanitize_display_text(&s, MAX_SORT_TEXT_BYTES))
        .filter(|s| !s.is_empty());

    Ok(ColumnCell {
        text,
        tone,
        color,
        muted,
        mono,
        sort_rank,
        sort_text,
    })
}

fn parse_ttl_ms(table: &Table, path: &str) -> Result<Option<u64>, LuauError> {
    let field_path = format!("{path}.ttl_ms");
    let raw = match raw_get(table, "ttl_ms", path)? {
        Value::Nil => return Ok(None),
        Value::Integer(i) => i.max(0) as u64,
        Value::Number(n) => {
            if !n.is_finite() {
                return Ok(None);
            }
            n.clamp(0.0, MAX_ANNOTATION_TTL_MS as f64) as u64
        }
        other => {
            return Err(lower_err(
                &field_path,
                format!("expected number, got {}", other.type_name()),
            ));
        }
    };
    Ok(Some(
        raw.clamp(MIN_ANNOTATION_TTL_MS, MAX_ANNOTATION_TTL_MS),
    ))
}

fn parse_opt_hex_color(table: &Table, key: &str, path: &str) -> Result<Option<String>, LuauError> {
    let Some(raw) = opt_string(table, key, path)? else {
        return Ok(None);
    };
    Ok(normalize_hex_color(&raw, true))
}

fn parse_opt_tone(
    table: &Table,
    key: &str,
    path: &str,
) -> Result<Option<AnnotationTone>, LuauError> {
    let Some(raw) = opt_string(table, key, path)? else {
        return Ok(None);
    };
    AnnotationTone::from_name(&raw).map(Some).ok_or_else(|| {
        lower_err(
            &format!("{path}.{key}"),
            format!("unknown annotation tone '{raw}'"),
        )
    })
}

fn parse_opt_finite_f64(table: &Table, key: &str, path: &str) -> Result<Option<f64>, LuauError> {
    match raw_get(table, key, path)? {
        Value::Nil => Ok(None),
        Value::Integer(i) => Ok(Some(i as f64)),
        Value::Number(n) => Ok(n.is_finite().then_some(n)),
        other => Err(lower_err(
            &format!("{path}.{key}"),
            format!("expected number, got {}", other.type_name()),
        )),
    }
}

/// Replaces `\n`, `\r`, `\t` with ASCII space, strips remaining control characters,
/// and truncates at a valid UTF-8 character boundary within `max_bytes`.
fn sanitize_display_text(raw: &str, max_bytes: usize) -> String {
    let mut out = String::with_capacity(raw.len().min(max_bytes));
    for ch in raw.chars() {
        let mapped = match ch {
            '\n' | '\r' | '\t' => ' ',
            c if c.is_control() => continue,
            c => c,
        };
        if out.len() + mapped.len_utf8() > max_bytes {
            break;
        }
        out.push(mapped);
    }
    out
}

/// Rejects strings containing NUL bytes and truncates valid strings at a UTF-8 boundary.
fn sanitize_copy_text(raw: &str, max_bytes: usize) -> Option<String> {
    if raw.contains('\0') || raw.is_empty() {
        return None;
    }
    let end = floor_char_boundary(raw, max_bytes);
    Some(raw[..end].to_owned())
}

fn floor_char_boundary(s: &str, max_bytes: usize) -> usize {
    if s.len() <= max_bytes {
        return s.len();
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    end
}

fn lower_err(path: &str, message: impl Into<String>) -> LuauError {
    LuauError::ViewNodeLowering {
        path: path.to_owned(),
        message: message.into(),
    }
}

fn raw_get(table: &Table, key: &str, path: &str) -> Result<Value, LuauError> {
    table
        .raw_get(key)
        .map_err(|e| lower_err(&format!("{path}.{key}"), e.to_string()))
}

fn opt_bool(table: &Table, key: &str, path: &str) -> Result<Option<bool>, LuauError> {
    match raw_get(table, key, path)? {
        Value::Nil => Ok(None),
        Value::Boolean(b) => Ok(Some(b)),
        other => Err(lower_err(
            &format!("{path}.{key}"),
            format!("expected boolean, got {}", other.type_name()),
        )),
    }
}

fn opt_string(table: &Table, key: &str, path: &str) -> Result<Option<String>, LuauError> {
    match raw_get(table, key, path)? {
        Value::Nil => Ok(None),
        Value::String(s) => s
            .to_str()
            .map(|st| Some(st.to_owned()))
            .map_err(|e| lower_err(&format!("{path}.{key}"), e.to_string())),
        other => Err(lower_err(
            &format!("{path}.{key}"),
            format!("expected string, got {}", other.type_name()),
        )),
    }
}

fn req_string(table: &Table, key: &str, path: &str) -> Result<String, LuauError> {
    opt_string(table, key, path)?
        .ok_or_else(|| lower_err(&format!("{path}.{key}"), "missing required string field"))
}

#[cfg(test)]
mod tests;
