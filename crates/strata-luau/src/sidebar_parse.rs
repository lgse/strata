// SPDX-License-Identifier: MIT

//! Lowering and strict sanitization of Luau `M.sidebar_items` and `M.on_sidebar_action`
//! return tables into [`strata_plugin_ir::SidebarSnapshot`] and
//! [`strata_plugin_ir::SidebarActionResult`].

use std::collections::HashSet;

use mlua::{Table, Value};
use strata_plugin_ir::{
    AnnotationTone, MAX_BADGE_ICON_BYTES, MAX_SIDEBAR_ACTION_LABEL_BYTES,
    MAX_SIDEBAR_ACTIONS_PER_ITEM, MAX_SIDEBAR_BADGE_TEXT_BYTES, MAX_SIDEBAR_COPY_TEXT_BYTES,
    MAX_SIDEBAR_ITEMS_PER_SECTION, MAX_SIDEBAR_LABEL_BYTES, MAX_SIDEBAR_MATCH_URIS_PER_ITEM,
    MAX_SIDEBAR_STATUS_TEXT_BYTES, MAX_SIDEBAR_SUBTITLE_BYTES, SidebarActionKind,
    SidebarActionResult, SidebarBadge, SidebarItem, SidebarItemAction, SidebarSectionUpdate,
    SidebarSnapshot, is_valid_sidebar_action_id, is_valid_sidebar_item_id, normalize_hex_color,
    validate_plugin_navigation_uri,
};

use crate::error::LuauError;

/// Lowers a Luau `M.sidebar_items(ctx)` return value into [`SidebarSnapshot`],
/// enforcing all caps, text sanitization, URI validation, section allowlisting,
/// duplicate dropping, and clipboard capability gating.
pub fn parse_sidebar_snapshot(
    value: &Value,
    declared_sections: &HashSet<&str>,
    has_clipboard_cap: bool,
) -> Result<Option<SidebarSnapshot>, LuauError> {
    let path = "sidebar_snapshot";
    match value {
        Value::Nil => Ok(None),
        Value::Table(table) => {
            let sections = parse_sections(table, declared_sections, has_clipboard_cap, path)?;
            Ok(Some(SidebarSnapshot { sections }))
        }
        other => Err(lower_err(
            path,
            format!(
                "sidebar_items() must return a table or nil, got {}",
                other.type_name()
            ),
        )),
    }
}

/// Lowers a Luau `M.on_sidebar_action(ctx)` return value into [`SidebarActionResult`],
/// enforcing clipboard capability gating, copy-text sanitization, and URI validation.
pub fn parse_sidebar_action_result(
    value: &Value,
    has_clipboard_cap: bool,
) -> Result<Option<SidebarActionResult>, LuauError> {
    let path = "sidebar_action_result";
    match value {
        Value::Nil => Ok(None),
        Value::Table(table) => {
            let refresh = opt_bool(table, "refresh", path)?.unwrap_or(false);
            let copy_text = if has_clipboard_cap {
                opt_string(table, "copy_text", path)?.and_then(|s| sanitize_sidebar_copy_text(&s))
            } else {
                // Validate field type even when capability is absent so type errors surface.
                let _ = opt_string(table, "copy_text", path)?;
                None
            };
            let open_uri = opt_string(table, "open_uri", path)?
                .filter(|uri| validate_plugin_navigation_uri(uri).is_ok());
            Ok(Some(SidebarActionResult {
                refresh,
                copy_text,
                open_uri,
            }))
        }
        other => Err(lower_err(
            path,
            format!(
                "on_sidebar_action() must return a table or nil, got {}",
                other.type_name()
            ),
        )),
    }
}

fn parse_sections(
    table: &Table,
    declared_sections: &HashSet<&str>,
    has_clipboard_cap: bool,
    path: &str,
) -> Result<Vec<SidebarSectionUpdate>, LuauError> {
    let field_path = format!("{path}.sections");
    let arr = match raw_get(table, "sections", path)? {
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
    let mut out = Vec::with_capacity(len.min(declared_sections.len()));
    let mut seen_ids = HashSet::new();
    for i in 1..=len {
        let sec_path = format!("{field_path}[{i}]");
        let val = arr
            .raw_get::<Value>(i)
            .map_err(|e| lower_err(&sec_path, e.to_string()))?;
        let Value::Table(sec_tbl) = val else {
            return Err(lower_err(
                &sec_path,
                "sidebar section update must be a table",
            ));
        };
        if let Some(section) = parse_section_update(
            &sec_tbl,
            declared_sections,
            &mut seen_ids,
            has_clipboard_cap,
            &sec_path,
        )? {
            out.push(section);
        }
    }
    Ok(out)
}

fn parse_section_update(
    table: &Table,
    declared_sections: &HashSet<&str>,
    seen_section_ids: &mut HashSet<String>,
    has_clipboard_cap: bool,
    path: &str,
) -> Result<Option<SidebarSectionUpdate>, LuauError> {
    let id = req_string(table, "id", path)?;
    if !declared_sections.contains(id.as_str()) || !seen_section_ids.insert(id.clone()) {
        return Ok(None);
    }
    let items = parse_items(table, has_clipboard_cap, path)?;
    let empty_text = opt_string(table, "empty_text", path)?
        .map(|s| sanitize_display_text(&s, MAX_SIDEBAR_STATUS_TEXT_BYTES))
        .filter(|s| !s.trim().is_empty());
    let error_text = opt_string(table, "error_text", path)?
        .map(|s| sanitize_display_text(&s, MAX_SIDEBAR_STATUS_TEXT_BYTES))
        .filter(|s| !s.trim().is_empty());

    Ok(Some(SidebarSectionUpdate {
        id,
        items,
        empty_text,
        error_text,
    }))
}

fn parse_items(
    table: &Table,
    has_clipboard_cap: bool,
    path: &str,
) -> Result<Vec<SidebarItem>, LuauError> {
    let field_path = format!("{path}.items");
    let arr = match raw_get(table, "items", path)? {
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
    let mut items = Vec::with_capacity(len.min(MAX_SIDEBAR_ITEMS_PER_SECTION));
    let mut seen_ids = HashSet::new();
    for i in 1..=len {
        if items.len() >= MAX_SIDEBAR_ITEMS_PER_SECTION {
            break;
        }
        let item_path = format!("{field_path}[{i}]");
        let val = arr
            .raw_get::<Value>(i)
            .map_err(|e| lower_err(&item_path, e.to_string()))?;
        let Value::Table(item_tbl) = val else {
            return Err(lower_err(&item_path, "sidebar item must be a table"));
        };
        if let Some(item) =
            parse_sidebar_item(&item_tbl, &mut seen_ids, has_clipboard_cap, &item_path)?
        {
            items.push(item);
        }
    }
    Ok(items)
}

fn parse_sidebar_item(
    table: &Table,
    seen_ids: &mut HashSet<String>,
    has_clipboard_cap: bool,
    path: &str,
) -> Result<Option<SidebarItem>, LuauError> {
    let Some(id) = opt_string(table, "id", path)? else {
        return Ok(None);
    };
    if !is_valid_sidebar_item_id(&id) || !seen_ids.insert(id.clone()) {
        return Ok(None);
    }
    let Some(raw_label) = opt_string(table, "label", path)? else {
        return Ok(None);
    };
    let label = sanitize_display_text(&raw_label, MAX_SIDEBAR_LABEL_BYTES);
    if label.trim().is_empty() {
        return Ok(None);
    }

    let subtitle = opt_string(table, "subtitle", path)?
        .map(|s| sanitize_display_text(&s, MAX_SIDEBAR_SUBTITLE_BYTES))
        .filter(|s| !s.trim().is_empty());
    let icon = opt_string(table, "icon", path)?
        .map(|s| sanitize_display_text(&s, MAX_BADGE_ICON_BYTES))
        .filter(|s| !s.trim().is_empty());
    let uri =
        opt_string(table, "uri", path)?.filter(|raw| validate_plugin_navigation_uri(raw).is_ok());
    let match_uris = parse_match_uris(table, uri.as_deref(), path)?;
    let badge = match raw_get(table, "badge", path)? {
        Value::Nil => None,
        Value::Table(badge_tbl) => parse_sidebar_badge(&badge_tbl, &format!("{path}.badge"))?,
        other => {
            return Err(lower_err(
                &format!("{path}.badge"),
                format!("expected badge table, got {}", other.type_name()),
            ));
        }
    };
    let disabled = opt_bool(table, "disabled", path)?.unwrap_or(false);
    let actions = parse_item_actions(table, has_clipboard_cap, path)?;

    Ok(Some(SidebarItem {
        id,
        label,
        subtitle,
        icon,
        uri,
        match_uris,
        badge,
        disabled,
        actions,
    }))
}

fn parse_match_uris(
    table: &Table,
    primary_uri: Option<&str>,
    path: &str,
) -> Result<Vec<String>, LuauError> {
    let field_path = format!("{path}.match_uris");
    let raw = raw_get(table, "match_uris", &field_path)?;
    if matches!(raw, Value::Nil) {
        return Ok(Vec::new());
    }
    let Value::Table(uris_tbl) = raw else {
        return Err(lower_err(
            &field_path,
            format!("expected match_uris array, got {}", raw.type_name()),
        ));
    };
    let len = uris_tbl
        .raw_len()
        .min(MAX_SIDEBAR_MATCH_URIS_PER_ITEM.saturating_mul(2));
    let mut out = Vec::new();
    for idx in 1..=len {
        if out.len() >= MAX_SIDEBAR_MATCH_URIS_PER_ITEM {
            break;
        }
        let val = uris_tbl
            .raw_get::<Value>(idx)
            .map_err(|e| lower_err(&format!("{field_path}[{idx}]"), e.to_string()))?;
        let Value::String(s) = val else {
            continue;
        };
        let raw_uri = s
            .to_str()
            .map_err(|e| lower_err(&format!("{field_path}[{idx}]"), e.to_string()))?
            .to_owned();
        if raw_uri.starts_with("file://")
            || validate_plugin_navigation_uri(&raw_uri).is_err()
            || primary_uri.is_some_and(|u| u == raw_uri)
            || out.iter().any(|existing| existing == &raw_uri)
        {
            continue;
        }
        out.push(raw_uri);
    }
    Ok(out)
}

fn parse_sidebar_badge(table: &Table, path: &str) -> Result<Option<SidebarBadge>, LuauError> {
    let tone = parse_opt_tone(table, "tone", path)?.unwrap_or(AnnotationTone::Neutral);
    let color = opt_string(table, "color", path)?.and_then(|s| normalize_hex_color(&s, true));
    let text = opt_string(table, "text", path)?
        .map(|s| sanitize_display_text(&s, MAX_SIDEBAR_BADGE_TEXT_BYTES))
        .filter(|s| !s.trim().is_empty());
    let dot = opt_bool(table, "dot", path)?.unwrap_or(text.is_none());
    if !dot && text.is_none() {
        return Ok(None);
    }
    Ok(Some(SidebarBadge {
        tone,
        color,
        text,
        dot,
    }))
}

fn parse_item_actions(
    table: &Table,
    has_clipboard_cap: bool,
    path: &str,
) -> Result<Vec<SidebarItemAction>, LuauError> {
    let field_path = format!("{path}.actions");
    let arr = match raw_get(table, "actions", path)? {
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
    let mut actions = Vec::with_capacity(len.min(MAX_SIDEBAR_ACTIONS_PER_ITEM));
    let mut seen_ids = HashSet::new();
    for i in 1..=len {
        if actions.len() >= MAX_SIDEBAR_ACTIONS_PER_ITEM {
            break;
        }
        let act_path = format!("{field_path}[{i}]");
        let val = arr
            .raw_get::<Value>(i)
            .map_err(|e| lower_err(&act_path, e.to_string()))?;
        let Value::Table(act_tbl) = val else {
            return Err(lower_err(&act_path, "sidebar item action must be a table"));
        };
        if let Some(action) =
            parse_item_action(&act_tbl, &mut seen_ids, has_clipboard_cap, &act_path)?
        {
            actions.push(action);
        }
    }
    Ok(actions)
}

fn parse_item_action(
    table: &Table,
    seen_ids: &mut HashSet<String>,
    has_clipboard_cap: bool,
    path: &str,
) -> Result<Option<SidebarItemAction>, LuauError> {
    let Some(id) = opt_string(table, "id", path)? else {
        return Ok(None);
    };
    if !is_valid_sidebar_action_id(&id) || !seen_ids.insert(id.clone()) {
        return Ok(None);
    }
    let Some(raw_label) = opt_string(table, "label", path)? else {
        return Ok(None);
    };
    let label = sanitize_display_text(&raw_label, MAX_SIDEBAR_ACTION_LABEL_BYTES);
    if label.trim().is_empty() {
        return Ok(None);
    }
    let icon = opt_string(table, "icon", path)?
        .map(|s| sanitize_display_text(&s, MAX_BADGE_ICON_BYTES))
        .filter(|s| !s.trim().is_empty());

    let Some(kind) = parse_action_kind(table, has_clipboard_cap, path)? else {
        return Ok(None);
    };

    Ok(Some(SidebarItemAction {
        id,
        label,
        icon,
        kind,
    }))
}

fn parse_action_kind(
    table: &Table,
    has_clipboard_cap: bool,
    path: &str,
) -> Result<Option<SidebarActionKind>, LuauError> {
    let raw_kind = req_string(table, "kind", path)?;
    match raw_kind.as_str() {
        "open_uri" => {
            let Some(uri) = opt_string(table, "uri", path)? else {
                return Ok(None);
            };
            if validate_plugin_navigation_uri(&uri).is_err() {
                return Ok(None);
            }
            Ok(Some(SidebarActionKind::OpenUri { uri }))
        }
        "copy_text" => {
            if !has_clipboard_cap {
                return Ok(None);
            }
            let Some(text) =
                opt_string(table, "text", path)?.and_then(|s| sanitize_sidebar_copy_text(&s))
            else {
                return Ok(None);
            };
            Ok(Some(SidebarActionKind::CopyText { text }))
        }
        "refresh" => Ok(Some(SidebarActionKind::Refresh)),
        "callback" => Ok(Some(SidebarActionKind::Callback)),
        other => Err(lower_err(
            &format!("{path}.kind"),
            format!(
                "unknown sidebar action kind '{other}' (expected 'open_uri', 'copy_text', 'refresh', or 'callback')"
            ),
        )),
    }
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

/// Rejects NUL bytes, strips control characters other than `\t` and `\n`, and truncates
/// on a valid UTF-8 boundary within [`MAX_SIDEBAR_COPY_TEXT_BYTES`].
fn sanitize_sidebar_copy_text(raw: &str) -> Option<String> {
    if raw.is_empty() || raw.contains('\0') {
        return None;
    }
    let mut out = String::with_capacity(raw.len().min(MAX_SIDEBAR_COPY_TEXT_BYTES));
    for ch in raw.chars() {
        if ch.is_control() && !matches!(ch, '\t' | '\n') {
            continue;
        }
        if out.len() + ch.len_utf8() > MAX_SIDEBAR_COPY_TEXT_BYTES {
            break;
        }
        out.push(ch);
    }
    (!out.is_empty()).then_some(out)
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
