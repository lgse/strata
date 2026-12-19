// SPDX-License-Identifier: MIT

use mlua::{Table, Value};
use strata_plugin_ir::{
    ActionRef, InfoEntry, PanelPreview, PreviewBadge, SimpleAction, SimpleImage, SimplePreview,
};

use crate::error::LuauError;

use super::budget::Lowering;
use super::nodes::{parse_image_source, parse_node_at};
use super::style::{
    parse_action_ref_opt, parse_action_ref_table, parse_badge_tone, parse_button_variant,
    parse_image_fit,
};
use super::{lower_err, opt_bool, opt_string, parse_string_list, raw_get_value, req_string};

/// Lowers a Luau table produced by `ui.simple_preview(...)` (or plain table) into [`SimplePreview`].
pub fn parse_simple_preview(table: &Table) -> Result<SimplePreview, LuauError> {
    let _lowering = Lowering::begin();
    let path = "simple_preview";
    let image = match raw_get_value(table, "image", path)? {
        Value::Nil => None,
        Value::Table(img) => Some(parse_simple_image(&img, &format!("{path}.image"))?),
        other => {
            return Err(lower_err(
                &format!("{path}.image"),
                format!("expected image table, got {}", other.type_name()),
            ));
        }
    };

    Ok(SimplePreview {
        image,
        header_details: parse_string_list(table, "header_details", path)?,
        badges: parse_badges(table, path)?,
        info: parse_info_entries(table, path)?,
        notices: parse_string_list(table, "notices", path)?,
        actions: parse_simple_actions(table, path)?,
    })
}

/// Lowers a Luau `M.render` return value (either a bare `ViewNode` or a `{ node, ... }` panel result)
/// into a [`PanelPreview`].
pub fn parse_panel_output(value: &Value) -> Result<PanelPreview, LuauError> {
    let _lowering = Lowering::begin();
    let path = "panel_output";
    let Value::Table(table) = value else {
        return Err(lower_err(
            path,
            format!(
                "render() must return a ViewNode or PanelResult table, got {}",
                value.type_name()
            ),
        ));
    };

    match raw_get_value(table, "node", path)? {
        // Bare ViewNode (`node = "col" | "row" | ...`)
        Value::String(_) => Ok(PanelPreview::from_node(parse_node_at(table, path)?)),
        // PanelResult table (`{ node = ui.col(...), header_details = ..., searchable = ... }`)
        Value::Table(node_table) => Ok(PanelPreview {
            node: parse_node_at(&node_table, &format!("{path}.node"))?,
            header_details: parse_string_list(table, "header_details", path)?,
            searchable: opt_bool(table, "searchable", path)?.unwrap_or(false),
            wrap: opt_bool(table, "wrap", path)?,
            busy: opt_string(table, "busy", path)?,
            captures_left_key: opt_bool(table, "captures_left_key", path)?.unwrap_or(false),
        }),
        other => Err(lower_err(
            &format!("{path}.node"),
            format!(
                "expected ViewNode kind string or ViewNode table, got {}",
                other.type_name()
            ),
        )),
    }
}

fn parse_simple_image(table: &Table, path: &str) -> Result<SimpleImage, LuauError> {
    Ok(SimpleImage {
        source: parse_image_source(table, path)?,
        fit: parse_image_fit(table, path)?,
        zoomable: opt_bool(table, "zoomable", path)?.unwrap_or(true),
        caption: opt_string(table, "caption", path)?,
    })
}

fn parse_badges(table: &Table, path: &str) -> Result<Vec<PreviewBadge>, LuauError> {
    let badges_path = format!("{path}.badges");
    match raw_get_value(table, "badges", path)? {
        Value::Nil => Ok(Vec::new()),
        Value::Table(arr) => {
            let mut out = Vec::new();
            for i in 1..=arr.raw_len() {
                let item_path = format!("{badges_path}[{i}]");
                let Value::Table(item) = arr
                    .raw_get::<Value>(i)
                    .map_err(|e| lower_err(&item_path, e.to_string()))?
                else {
                    return Err(lower_err(&item_path, "badge entry must be a table"));
                };
                out.push(PreviewBadge {
                    label: req_string(&item, "label", &item_path)?,
                    tone: parse_badge_tone(&item, &item_path)?,
                    icon: opt_string(&item, "icon", &item_path)?,
                });
            }
            Ok(out)
        }
        other => Err(lower_err(
            &badges_path,
            format!("expected badges array, got {}", other.type_name()),
        )),
    }
}

fn parse_info_entries(table: &Table, path: &str) -> Result<Vec<InfoEntry>, LuauError> {
    let info_path = format!("{path}.info");
    match raw_get_value(table, "info", path)? {
        Value::Nil => Ok(Vec::new()),
        Value::Table(arr) => {
            let mut out = Vec::new();
            for i in 1..=arr.raw_len() {
                let item_path = format!("{info_path}[{i}]");
                let Value::Table(item) = arr
                    .raw_get::<Value>(i)
                    .map_err(|e| lower_err(&item_path, e.to_string()))?
                else {
                    return Err(lower_err(&item_path, "info entry must be a table"));
                };
                out.push(InfoEntry {
                    label: req_string(&item, "label", &item_path)?,
                    value: req_string(&item, "value", &item_path)?,
                    monospace: opt_bool(&item, "monospace", &item_path)?.unwrap_or(false),
                    copyable: opt_bool(&item, "copyable", &item_path)?.unwrap_or(false),
                });
            }
            Ok(out)
        }
        other => Err(lower_err(
            &info_path,
            format!("expected info array, got {}", other.type_name()),
        )),
    }
}

fn parse_simple_actions(table: &Table, path: &str) -> Result<Vec<SimpleAction>, LuauError> {
    let actions_path = format!("{path}.actions");
    match raw_get_value(table, "actions", path)? {
        Value::Nil => Ok(Vec::new()),
        Value::Table(arr) => {
            let mut out = Vec::new();
            for i in 1..=arr.raw_len() {
                let item_path = format!("{actions_path}[{i}]");
                let Value::Table(item) = arr
                    .raw_get::<Value>(i)
                    .map_err(|e| lower_err(&item_path, e.to_string()))?
                else {
                    return Err(lower_err(&item_path, "action entry must be a table"));
                };
                let action = parse_simple_action_ref(&item, &item_path)?;
                out.push(SimpleAction {
                    label: req_string(&item, "label", &item_path)?,
                    icon: opt_string(&item, "icon", &item_path)?,
                    action,
                    variant: parse_button_variant(&item, &item_path)?,
                });
            }
            Ok(out)
        }
        other => Err(lower_err(
            &actions_path,
            format!("expected actions array, got {}", other.type_name()),
        )),
    }
}

fn parse_simple_action_ref(item: &Table, path: &str) -> Result<ActionRef, LuauError> {
    if let Some(act) = parse_action_ref_opt(item, "action", path)? {
        return Ok(act);
    }
    if let Some(act) = parse_action_ref_opt(item, "on_press", path)? {
        return Ok(act);
    }
    parse_action_ref_table(item, path)
}
