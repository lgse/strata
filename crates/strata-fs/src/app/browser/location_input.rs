// SPDX-License-Identifier: MIT

use std::{
    ffi::{OsStr, OsString},
    os::unix::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
};

use crate::{
    model::{Location, lexically_normalized},
    services::LocationValidationError,
};

mod shell_word;
mod shorthand;
mod uri;

pub(super) use shorthand::unsupported_shorthand_message;
use uri::{is_uri_like, location_from_uri, virtual_root};

pub const UNSUPPORTED_HOME_SHORTHAND: &str =
    "Only ~ and ~/ paths are supported for the current user's home directory.";

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ParsedLocationInput {
    pub location: Location,
    /// Whether the parsed local path ended with an explicit directory marker (`/` or `/.`)
    /// before lexical normalization.
    pub trailing_slash: bool,
}

/// A relative path resolves against the native folder `base`.
pub(super) fn location_from_input(
    input: &str,
    base: Option<&Path>,
) -> Result<Location, LocationValidationError> {
    parse_location_input(input, base).map(|parsed| parsed.location)
}

/// Reads pasted text as a terminal or Copy path would have written it: one layer of
/// quotes, shell escapes, and `file://` URIs name the same location as the plain path.
#[cfg(test)]
pub(super) fn location_from_input_with_home(
    input: &str,
    base: Option<&Path>,
    home: &Path,
) -> Result<Location, LocationValidationError> {
    parse_location_input_with_home(input, base, home).map(|parsed| parsed.location)
}

/// Parses typed or pasted location input while preserving whether a local path
/// ended with an explicit trailing `/` or `/.` before lexical normalization.
pub fn parse_location_input(
    input: &str,
    base: Option<&Path>,
) -> Result<ParsedLocationInput, LocationValidationError> {
    parse_location_input_with_home(input, base, &glib::home_dir())
}

pub fn parse_location_input_with_home(
    input: &str,
    base: Option<&Path>,
    home: &Path,
) -> Result<ParsedLocationInput, LocationValidationError> {
    if let Some(uri) = typed_location_uri(input) {
        return location_from_uri(uri);
    }
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(LocationValidationError::Empty);
    }
    if let Some(message) = unsupported_shorthand_message(trimmed) {
        return Err(LocationValidationError::UnsupportedShorthand(message));
    }
    let path = typed_path(trimmed);
    if path.as_os_str().is_empty() {
        return Err(LocationValidationError::Empty);
    }
    if let Some(message) = path.to_str().and_then(unsupported_shorthand_message) {
        return Err(LocationValidationError::UnsupportedShorthand(message));
    }
    let trailing_slash = has_trailing_directory_marker(&path);
    let resolved = resolved_local_path(path, base, home)?;
    Ok(ParsedLocationInput {
        location: Location::local(lexically_normalized(&resolved)),
        trailing_slash,
    })
}

pub(super) fn has_trailing_directory_marker(path: &Path) -> bool {
    let bytes = path.as_os_str().as_bytes();
    bytes.ends_with(b"/") || bytes.ends_with(b"/.")
}

/// Whether `input` names a path, home shorthand, URI, or unsupported network shorthand
/// rather than a plain single-segment basename.
pub fn is_path_like_input(input: &str) -> bool {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return false;
    }
    if typed_location_uri(trimmed).is_some() || unsupported_shorthand_message(trimmed).is_some() {
        return true;
    }
    if has_path_marker(trimmed)
        || shell_word::outer_quotes_removed(trimmed)
            .map(str::trim)
            .is_some_and(has_path_marker)
    {
        return true;
    }
    shell_word::unquoted(trimmed).is_some_and(|word| {
        let word = word.trim_ascii();
        word.contains(&b'/')
            || word == b"~"
            || std::str::from_utf8(word)
                .ok()
                .and_then(unsupported_shorthand_message)
                .is_some()
    })
}

fn has_path_marker(text: &str) -> bool {
    text.contains('/') || text == "~"
}

fn resolved_local_path(
    path: PathBuf,
    base: Option<&Path>,
    home: &Path,
) -> Result<PathBuf, LocationValidationError> {
    let bytes = path.as_os_str().as_bytes();
    if bytes == b"~" {
        return Ok(home.to_path_buf());
    }
    if let Some(relative) = bytes.strip_prefix(b"~/") {
        let start = relative.iter().take_while(|&&byte| byte == b'/').count();
        return Ok(home.join(OsStr::from_bytes(&relative[start..])));
    }
    if bytes.starts_with(b"~") {
        return Err(LocationValidationError::UnsupportedShorthand(
            UNSUPPORTED_HOME_SHORTHAND,
        ));
    }
    Ok(match base.filter(|_| path.is_relative()) {
        Some(base) => base.join(&path),
        None => path,
    })
}

/// The URI that typed text names, without one layer of surrounding quotes. Shell
/// escapes inside a URI are left alone.
pub fn typed_location_uri(input: &str) -> Option<&str> {
    let input = input.trim();
    let unquoted = shell_word::outer_quotes_removed(input).map_or(input, str::trim);
    (is_uri_like(unquoted) || virtual_root(unquoted).is_some()).then_some(unquoted)
}

fn typed_path(input: &str) -> PathBuf {
    let input = input.trim();
    match shell_word::unquoted(input) {
        Some(word) => PathBuf::from(OsString::from_vec(word.trim_ascii().to_vec())),
        None => PathBuf::from(input),
    }
}
