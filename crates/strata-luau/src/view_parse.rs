// SPDX-License-Identifier: MIT

//! Luau `ui` / `ui.draw` module registration and lowering into `strata-plugin-ir` types.

mod budget;
mod canvas;
mod constructors;
mod nodes;
mod preview;
mod style;

use mlua::{Table, Value};
use strata_plugin_ir::ViewNode;

use crate::error::LuauError;

pub use constructors::register_ui_module;
pub use preview::{parse_panel_output, parse_simple_preview};

/// Lowers a Luau table produced by `ui.*` into a [`ViewNode`].
pub fn parse_view_node(table: &Table) -> Result<ViewNode, LuauError> {
    let _lowering = budget::Lowering::begin();
    nodes::parse_node_at(table, "root")
}

pub(crate) fn lower_err(path: &str, message: impl Into<String>) -> LuauError {
    LuauError::ViewNodeLowering {
        path: path.to_owned(),
        message: message.into(),
    }
}

pub(crate) fn raw_get_value(table: &Table, key: &str, path: &str) -> Result<Value, LuauError> {
    budget::read(path)?;
    table
        .raw_get::<Value>(key)
        .map_err(|e| lower_err(path, e.to_string()))
}

pub(crate) fn opt_string(
    table: &Table,
    key: &str,
    path: &str,
) -> Result<Option<String>, LuauError> {
    match raw_get_value(table, key, path)? {
        Value::Nil => Ok(None),
        Value::String(s) => copied_string(&s, &format!("{path}.{key}")).map(Some),
        other => Err(lower_err(
            &format!("{path}.{key}"),
            format!("expected string, got {}", other.type_name()),
        )),
    }
}

fn copied_string(s: &mlua::String, path: &str) -> Result<String, LuauError> {
    budget::copy(s.as_bytes().len(), path)?;
    s.to_str()
        .map(|text| text.to_owned())
        .map_err(|e| lower_err(path, e.to_string()))
}

pub(crate) fn req_string(table: &Table, key: &str, path: &str) -> Result<String, LuauError> {
    opt_string(table, key, path)?
        .ok_or_else(|| lower_err(&format!("{path}.{key}"), "missing required string field"))
}

pub(crate) fn opt_bool(table: &Table, key: &str, path: &str) -> Result<Option<bool>, LuauError> {
    match raw_get_value(table, key, path)? {
        Value::Nil => Ok(None),
        Value::Boolean(b) => Ok(Some(b)),
        other => Err(lower_err(
            &format!("{path}.{key}"),
            format!("expected boolean, got {}", other.type_name()),
        )),
    }
}

pub(crate) fn opt_f64(table: &Table, key: &str, path: &str) -> Result<Option<f64>, LuauError> {
    match raw_get_value(table, key, path)? {
        Value::Nil => Ok(None),
        Value::Integer(i) => Ok(Some(i as f64)),
        Value::Number(n) if n.is_finite() => Ok(Some(n)),
        Value::Number(n) => Err(lower_err(
            &format!("{path}.{key}"),
            format!("expected finite number, got {n}"),
        )),
        other => Err(lower_err(
            &format!("{path}.{key}"),
            format!("expected number, got {}", other.type_name()),
        )),
    }
}

pub(crate) fn opt_f32(table: &Table, key: &str, path: &str) -> Result<Option<f32>, LuauError> {
    let Some(val) = opt_f64(table, key, path)? else {
        return Ok(None);
    };
    let narrowed = val as f32;
    if !narrowed.is_finite() {
        return Err(lower_err(
            &format!("{path}.{key}"),
            format!("number {val} overflows finite f32 range"),
        ));
    }
    Ok(Some(narrowed))
}

pub(crate) fn opt_i32(table: &Table, key: &str, path: &str) -> Result<Option<i32>, LuauError> {
    match raw_get_value(table, key, path)? {
        Value::Nil => Ok(None),
        Value::Integer(i) => i32::try_from(i)
            .map(Some)
            .map_err(|_| lower_err(&format!("{path}.{key}"), format!("i32 out of range: {i}"))),
        Value::Number(n) if n.is_finite() => Ok(Some(n as i32)),
        other => Err(lower_err(
            &format!("{path}.{key}"),
            format!("expected integer, got {}", other.type_name()),
        )),
    }
}

pub(crate) fn opt_u32(table: &Table, key: &str, path: &str) -> Result<Option<u32>, LuauError> {
    match raw_get_value(table, key, path)? {
        Value::Nil => Ok(None),
        Value::Integer(i) => u32::try_from(i)
            .map(Some)
            .map_err(|_| lower_err(&format!("{path}.{key}"), format!("u32 out of range: {i}"))),
        Value::Number(n) if n.is_finite() && n >= 0.0 && n <= f64::from(u32::MAX) => {
            Ok(Some(n as u32))
        }
        other => Err(lower_err(
            &format!("{path}.{key}"),
            format!("expected non-negative integer, got {}", other.type_name()),
        )),
    }
}

pub(crate) fn value_to_bytes(val: Value, path: &str) -> Result<Vec<u8>, LuauError> {
    match val {
        Value::Buffer(buf) => {
            budget::copy(buf.len(), path)?;
            Ok(buf.to_vec())
        }
        Value::String(s) => {
            let bytes = s.as_bytes();
            budget::copy(bytes.len(), path)?;
            Ok(bytes.to_vec())
        }
        other => Err(lower_err(
            path,
            format!("expected Luau buffer or string, got {}", other.type_name()),
        )),
    }
}

pub(crate) fn parse_string_list(
    table: &Table,
    key: &str,
    path: &str,
) -> Result<Vec<String>, LuauError> {
    let list_path = format!("{path}.{key}");
    match raw_get_value(table, key, path)? {
        Value::Nil => Ok(Vec::new()),
        Value::Table(arr) => {
            let mut out = Vec::new();
            for i in 1..=arr.raw_len() {
                budget::read(&list_path)?;
                match arr
                    .raw_get::<Value>(i)
                    .map_err(|e| lower_err(&list_path, e.to_string()))?
                {
                    Value::String(s) => out.push(copied_string(&s, &format!("{list_path}[{i}]"))?),
                    other => {
                        return Err(lower_err(
                            &format!("{list_path}[{i}]"),
                            format!("expected string, got {}", other.type_name()),
                        ));
                    }
                }
            }
            Ok(out)
        }
        other => Err(lower_err(
            &list_path,
            format!("expected string array, got {}", other.type_name()),
        )),
    }
}

const MAX_JSON_DEPTH: usize = 32;

pub(crate) fn lua_value_to_json(
    val: Value,
    path: &str,
    depth: usize,
) -> Result<serde_json::Value, LuauError> {
    if depth > MAX_JSON_DEPTH {
        return Err(lower_err(path, "nested JSON payload exceeds maximum depth"));
    }
    budget::read(path)?;
    match val {
        Value::Nil => Ok(serde_json::Value::Null),
        Value::Boolean(b) => Ok(serde_json::Value::Bool(b)),
        Value::Integer(i) => Ok(serde_json::Value::from(i)),
        Value::Number(n) => serde_json::Number::from_f64(n)
            .map(serde_json::Value::Number)
            .ok_or_else(|| lower_err(path, format!("non-finite JSON number {n}"))),
        Value::String(s) => copied_string(&s, path).map(serde_json::Value::String),
        Value::Table(t) => lua_table_to_json(&t, path, depth + 1),
        other => Err(lower_err(
            path,
            format!("unsupported JSON value type '{}'", other.type_name()),
        )),
    }
}

fn lua_table_to_json(
    table: &Table,
    path: &str,
    depth: usize,
) -> Result<serde_json::Value, LuauError> {
    let seq_len = table.raw_len();
    let mut pairs_count = 0usize;
    let mut is_array = seq_len > 0;
    for pair in table.pairs::<Value, Value>() {
        budget::read(path)?;
        let (k, _) = pair.map_err(|e| lower_err(path, e.to_string()))?;
        pairs_count += 1;
        let is_seq_key = match k {
            Value::Integer(i) => i >= 1 && (i as usize) <= seq_len,
            Value::Number(n) => n.fract() == 0.0 && n >= 1.0 && (n as usize) <= seq_len,
            _ => false,
        };
        if !is_seq_key {
            is_array = false;
        }
    }
    if is_array && pairs_count == seq_len {
        let mut items = Vec::new();
        for i in 1..=seq_len {
            let v = table
                .raw_get::<Value>(i)
                .map_err(|e| lower_err(path, e.to_string()))?;
            items.push(lua_value_to_json(v, &format!("{path}[{i}]"), depth)?);
        }
        return Ok(serde_json::Value::Array(items));
    }

    let mut map = serde_json::Map::new();
    for pair in table.pairs::<Value, Value>() {
        let (k, v) = pair.map_err(|e| lower_err(path, e.to_string()))?;
        let key = match k {
            Value::String(s) => copied_string(&s, path)?,
            Value::Integer(i) => i.to_string(),
            Value::Number(n) => n.to_string(),
            other => {
                return Err(lower_err(
                    path,
                    format!("JSON object key must be string, got {}", other.type_name()),
                ));
            }
        };
        let child_path = format!("{path}.{key}");
        map.insert(key, lua_value_to_json(v, &child_path, depth)?);
    }
    Ok(serde_json::Value::Object(map))
}

#[cfg(test)]
mod tests;
