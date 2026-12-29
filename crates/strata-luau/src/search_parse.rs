// SPDX-License-Identifier: MIT

use mlua::{Table, Value};
use strata_plugin_ir::{
    MAX_SEARCH_LOCATION_BYTES, MAX_SEARCH_PATH_BYTES, MAX_SEARCH_RESULTS, MAX_SEARCH_SNIPPET_BYTES,
    SearchResponse, SearchResult,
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
    if raw_path.is_empty()
        || raw_path.len() > MAX_SEARCH_PATH_BYTES
        || raw_path.chars().any(char::is_control)
        || !raw_path.starts_with('/')
    {
        return Err(lower_err(
            &format!("{path}.path"),
            format!(
                "search result path must be an absolute native path of 1..={MAX_SEARCH_PATH_BYTES} bytes with no control characters"
            ),
        ));
    }
    let location = parse_location(table, path)?;
    let snippet = parse_snippet(table, path)?;
    let is_directory = opt_bool(table, "is_directory", path)?.unwrap_or(false);
    Ok(SearchResult {
        path: raw_path,
        location,
        snippet,
        is_directory,
    })
}

fn parse_location(table: &Table, path: &str) -> Result<Option<String>, LuauError> {
    let Some(raw) = opt_string(table, "location", path)? else {
        return Ok(None);
    };
    if raw.is_empty() {
        return Ok(None);
    }
    if raw.len() > MAX_SEARCH_LOCATION_BYTES || raw.chars().any(char::is_control) {
        return Err(lower_err(
            &format!("{path}.location"),
            format!(
                "search result location must be <= {MAX_SEARCH_LOCATION_BYTES} bytes with no control characters"
            ),
        ));
    }
    Ok(Some(raw))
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
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if matches!(ch, '\n' | '\t') || !ch.is_control() {
            out.push(ch);
        }
    }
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
