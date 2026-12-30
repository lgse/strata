// SPDX-License-Identifier: MIT

//! Query parameters for `strata.unix_http.get`.
//!
//! Plugins never write a raw query string: `[unix_http].allowed_paths` is matched exactly
//! against the path, and the host appends these pairs afterwards, percent-encoding every byte
//! outside the RFC 3986 unreserved set. So a value cannot change the path, add a fragment or
//! inject request-line or header bytes.

use std::collections::BTreeMap;
use std::fmt::Write as _;

pub const MAX_UNIX_HTTP_QUERY_PAIRS: usize = 16;
pub const MAX_UNIX_HTTP_QUERY_KEY_BYTES: usize = 64;
pub const MAX_UNIX_HTTP_QUERY_VALUE_BYTES: usize = 1024;
/// Upper bound on the encoded `?k=v&...` suffix, so the request line stays small.
pub const MAX_UNIX_HTTP_QUERY_ENCODED_BYTES: usize = 4096;

/// Validates `query` and returns it encoded as `?k=v&...` in key order, or an empty string when
/// there are no pairs.
pub fn encode_unix_http_query(query: &BTreeMap<String, String>) -> Result<String, String> {
    if query.len() > MAX_UNIX_HTTP_QUERY_PAIRS {
        return Err(format!(
            "query may have at most {MAX_UNIX_HTTP_QUERY_PAIRS} parameters"
        ));
    }
    let mut out = String::new();
    for (key, value) in query {
        if key.is_empty() || key.len() > MAX_UNIX_HTTP_QUERY_KEY_BYTES {
            return Err(format!(
                "query key must be 1..={MAX_UNIX_HTTP_QUERY_KEY_BYTES} bytes"
            ));
        }
        if value.len() > MAX_UNIX_HTTP_QUERY_VALUE_BYTES {
            return Err(format!(
                "query value for '{key}' must be <= {MAX_UNIX_HTTP_QUERY_VALUE_BYTES} bytes"
            ));
        }
        if key.chars().chain(value.chars()).any(char::is_control) {
            return Err("query keys and values must not contain control characters".to_owned());
        }
        out.push(if out.is_empty() { '?' } else { '&' });
        percent_encode_into(&mut out, key);
        out.push('=');
        percent_encode_into(&mut out, value);
    }
    if out.len() > MAX_UNIX_HTTP_QUERY_ENCODED_BYTES {
        return Err(format!(
            "encoded query must be <= {MAX_UNIX_HTTP_QUERY_ENCODED_BYTES} bytes"
        ));
    }
    Ok(out)
}

fn percent_encode_into(out: &mut String, raw: &str) {
    for byte in raw.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
}

#[cfg(test)]
mod tests;
