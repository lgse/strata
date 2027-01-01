// SPDX-License-Identifier: MIT

use mlua::{Table, Value};
use strata_plugin_ir::{
    MAX_SEARCH_LOCATION_BYTES, MAX_SEARCH_PATH_BYTES, MAX_SEARCH_RESULTS, MAX_SEARCH_SNIPPET_BYTES,
    SearchResponse, SearchResult, SearchTarget, is_control_or_bidi_char,
};

use crate::error::LuauError;

pub fn parse_search_response(value: &Value) -> Result<Option<SearchResponse>, LuauError> {
    let path = "search_response";
    match value {
        Value::Nil => Ok(None),
        Value::Table(table) => {
            let results = match raw_get(table, "results", path)? {
                Value::Table(results_tbl) => {
                    parse_results(&results_tbl, &format!("{path}.results"))?
                }
                Value::Nil => parse_results(table, path)?,
                other => {
                    return Err(lower_err(
                        &format!("{path}.results"),
                        format!("expected array table, got {}", other.type_name()),
                    ));
                }
            };
            Ok(Some(SearchResponse { results }))
        }
        other => Err(lower_err(
            path,
            format!(
                "search() must return a table or nil, got {}",
                other.type_name()
            ),
        )),
    }
}

fn parse_results(table: &Table, path: &str) -> Result<Vec<SearchResult>, LuauError> {
    let len = table.raw_len();
    if len > MAX_SEARCH_RESULTS {
        return Err(lower_err(
            path,
            format!("search() may return at most {MAX_SEARCH_RESULTS} results (got {len})"),
        ));
    }
    let mut results = Vec::with_capacity(len);
    for i in 1..=len {
        let entry_path = format!("{path}[{i}]");
        let val = table
            .raw_get::<Value>(i)
            .map_err(|e| lower_err(&entry_path, e.to_string()))?;
        let Value::Table(entry) = val else {
            return Err(lower_err(&entry_path, "search result must be a table"));
        };
        results.push(parse_result(&entry, &entry_path)?);
    }
    Ok(results)
}

fn parse_result(table: &Table, path: &str) -> Result<SearchResult, LuauError> {
    let raw_path = req_string(table, "path", path)?;
    if !is_acceptable_result_path(&raw_path) {
        return Err(lower_err(
            &format!("{path}.path"),
            format!(
                "search result path must be an absolute native path of 1..={MAX_SEARCH_PATH_BYTES} bytes with no '.' or '..' components and no control or bidi formatting characters"
            ),
        ));
    }
    let location = parse_location(table, path)?;
    let target = parse_target(table, path)?;
    let snippet = parse_snippet(table, path)?;
    let is_directory = opt_bool(table, "is_directory", path)?.unwrap_or(false);
    Ok(SearchResult {
        path: raw_path,
        location,
        target,
        snippet,
        is_directory,
    })
}

/// Paths are rejected rather than normalized: a lexical `..` fold would disagree with the
/// filesystem whenever a component is a symlink, so the shown and opened paths could differ.
fn is_acceptable_result_path(raw: &str) -> bool {
    raw.starts_with('/')
        && raw.len() <= MAX_SEARCH_PATH_BYTES
        && !raw.chars().any(is_control_or_bidi_char)
        && !raw.split('/').any(|segment| matches!(segment, "." | ".."))
}

fn parse_location(table: &Table, path: &str) -> Result<Option<String>, LuauError> {
    let Some(raw) = opt_string(table, "location", path)? else {
        return Ok(None);
    };
    if raw.is_empty() {
        return Ok(None);
    }
    if raw.len() > MAX_SEARCH_LOCATION_BYTES || raw.chars().any(is_control_or_bidi_char) {
        return Err(lower_err(
            &format!("{path}.location"),
            format!(
                "search result location must be <= {MAX_SEARCH_LOCATION_BYTES} bytes with no control or bidi formatting characters"
            ),
        ));
    }
    Ok(Some(raw))
}

fn parse_target(table: &Table, path: &str) -> Result<Option<SearchTarget>, LuauError> {
    let field_path = format!("{path}.target");
    let raw = raw_get(table, "target", path)?;
    let Value::Table(target) = raw else {
        if matches!(raw, Value::Nil) {
            return Ok(None);
        }
        return Err(lower_err(
            &field_path,
            format!("expected table, got {}", raw.type_name()),
        ));
    };
    let mut page = None;
    let mut line = None;
    let mut column = None;
    let mut time = None;
    for pair in target.pairs::<Value, Value>() {
        let (key, value) = pair.map_err(|e| lower_err(&field_path, e.to_string()))?;
        let Value::String(key) = key else {
            return Err(lower_err(
                &field_path,
                "search target keys must be page, line, column, or time",
            ));
        };
        let key = key
            .to_str()
            .map_err(|e| lower_err(&field_path, e.to_string()))?;
        let value_path = format!("{field_path}.{key}");
        match key.as_ref() {
            "page" => page = Some(parse_target_integer(value, &value_path)?),
            "line" => line = Some(parse_target_integer(value, &value_path)?),
            "column" => column = Some(parse_target_integer(value, &value_path)?),
            "time" => {
                let seconds = match value {
                    Value::Integer(i) => i as f64,
                    Value::Number(n) => n,
                    other => {
                        return Err(lower_err(
                            &value_path,
                            format!("expected number, got {}", other.type_name()),
                        ));
                    }
                };
                time = Some(
                    SearchTarget::time(seconds)
                        .map_err(|message| lower_err(&value_path, message))?,
                );
            }
            _ => {
                return Err(lower_err(
                    &field_path,
                    format!("unknown search target key '{key}'"),
                ));
            }
        }
    }
    match (page, line, column, time) {
        (Some(page), None, None, None) => SearchTarget::page(page)
            .map(Some)
            .map_err(|message| lower_err(&format!("{field_path}.page"), message)),
        (None, Some(line), column, None) => SearchTarget::line(line, column)
            .map(Some)
            .map_err(|message| lower_err(&field_path, message)),
        (None, None, None, Some(time)) => Ok(Some(time)),
        _ => Err(lower_err(
            &field_path,
            "search target must contain exactly one of page, line, or time (column only with line)",
        )),
    }
}

fn parse_target_integer(value: Value, path: &str) -> Result<u32, LuauError> {
    match value {
        Value::Integer(i) => u32::try_from(i)
            .map_err(|_| lower_err(path, format!("expected positive integer, got {i}"))),
        Value::Number(n)
            if n.is_finite() && n.fract() == 0.0 && n >= 0.0 && n <= f64::from(u32::MAX) =>
        {
            Ok(n as u32)
        }
        Value::Number(n) => Err(lower_err(
            path,
            format!("expected positive integer, got {n}"),
        )),
        other => Err(lower_err(
            path,
            format!("expected positive integer, got {}", other.type_name()),
        )),
    }
}

fn parse_snippet(table: &Table, path: &str) -> Result<Option<String>, LuauError> {
    let Some(raw) = opt_string(table, "snippet", path)? else {
        return Ok(None);
    };
    if raw.len() > MAX_SEARCH_SNIPPET_BYTES || raw.contains('\0') {
        return Err(lower_err(
            &format!("{path}.snippet"),
            format!(
                "search result snippet must be <= {MAX_SEARCH_SNIPPET_BYTES} bytes and contain no NUL"
            ),
        ));
    }
    // Snippets quote file contents, where a stray control or format character is common, so
    // they are stripped instead of failing the whole response.
    let out: String = raw
        .chars()
        .filter(|&ch| matches!(ch, '\n' | '\t') || !is_control_or_bidi_char(ch))
        .collect();
    if out.is_empty() {
        Ok(None)
    } else {
        Ok(Some(out))
    }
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
