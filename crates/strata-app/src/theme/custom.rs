// SPDX-License-Identifier: MIT

use std::{fmt::Write as _, fs, io, path::PathBuf};

use strata_core::{i18n::tr, storage};
use strata_fs::services::io_error_detail;
use strata_kit::theme::{Colors, SourceColors, Theme, syntax};

use super::themes_directory;

const FALLBACK_CUSTOM_THEME_ID: &str = "custom-theme";

/// Returns `theme`'s colors with every omitted syntax role resolved to its derived color.
pub(crate) fn starter_colors(theme: &Theme) -> Colors {
    let resolved = syntax::resolve(&theme.colors);
    Colors {
        syntax: SourceColors {
            keyword: Some(resolved.statement),
            string: Some(resolved.string),
            constant: Some(resolved.constant),
            type_: Some(resolved.type_),
            preprocessor: Some(resolved.preprocessor),
        },
        ..theme.colors
    }
}

/// Validates and trims a theme name, returning an English catalog key on failure.
pub(crate) fn validate_theme_name(name: &str) -> Result<String, &'static str> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("Enter a theme name");
    }
    Ok(trimmed.to_owned())
}

/// Ensures a custom theme file stem stays strictly inside `themes_directory()`.
pub(crate) fn validate_custom_theme_id(id: &str) -> io::Result<()> {
    let valid = !id.is_empty()
        && id != "."
        && id != ".."
        && !id.contains('/')
        && !id.contains('\\')
        && !id.contains('\0');
    if !valid {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid theme id",
        ));
    }
    Ok(())
}

pub(crate) fn slugify(name: &str) -> String {
    name.trim()
        .to_lowercase()
        .chars()
        .fold(String::new(), |mut slug, character| {
            if character.is_ascii_alphanumeric() {
                slug.push(character);
            } else if !slug.is_empty() && !slug.ends_with('-') {
                slug.push('-');
            }
            slug
        })
        .trim_end_matches('-')
        .to_owned()
}

/// Derives a unique file id from `name`, falling back to `custom-theme` when it has no
/// ASCII letters or digits, and suffixing `-2`, `-3`, ... until `taken` returns false.
pub(crate) fn custom_theme_id(name: &str, taken: impl Fn(&str) -> bool) -> String {
    let slug = slugify(name);
    let base = if slug.is_empty() {
        FALLBACK_CUSTOM_THEME_ID
    } else {
        slug.as_str()
    };
    let mut id = base.to_owned();
    let mut suffix = 2_u32;
    while taken(&id) {
        id = format!("{base}-{suffix}");
        suffix += 1;
    }
    id
}

fn escape_toml_basic_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\u{08}' => out.push_str("\\b"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\u{0C}' => out.push_str("\\f"),
            '\r' => out.push_str("\\r"),
            c if (c as u32) < 0x20 || c == '\u{7F}' => {
                let _ = write!(out, "\\u{:04X}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Serializes `name` and `colors` (with resolved syntax roles) in Strata's custom theme TOML format.
pub(crate) fn format_custom_theme_toml(name: &str, colors: &Colors) -> String {
    let syntax = syntax::resolve(colors);
    let mut out = String::new();
    let _ = writeln!(out, "name = {}", escape_toml_basic_string(name));
    for (key, value) in [
        ("background", colors.background),
        ("surface", colors.surface),
        ("text", colors.text),
        ("accent", colors.accent),
        ("danger", colors.danger),
        ("muted", colors.muted),
        ("highlight", colors.highlight),
        ("border", colors.border),
        ("dim_text", colors.dim_text),
        ("syntax_keyword", syntax.statement),
        ("syntax_string", syntax.string),
        ("syntax_constant", syntax.constant),
        ("syntax_type", syntax.type_),
        ("syntax_preprocessor", syntax.preprocessor),
    ] {
        let _ = writeln!(out, "{key} = \"{}\"", value.hex());
    }
    out
}

fn theme_file_path(id: &str) -> PathBuf {
    themes_directory().join(format!("{id}.toml"))
}

/// Writes a new custom theme off the UI thread without replacing any existing theme id or file.
pub(crate) fn save_new_custom_theme(
    name: &str,
    colors: Colors,
    taken: &[String],
) -> io::Result<String> {
    let trimmed = validate_theme_name(name)
        .map_err(|msg| io::Error::new(io::ErrorKind::InvalidInput, msg))?;
    let contents = format_custom_theme_toml(&trimmed, &colors);
    let directory = themes_directory();
    fs::create_dir_all(&directory)?;
    let id = custom_theme_id(&trimmed, |candidate| {
        taken.iter().any(|existing| existing == candidate)
            || fs::symlink_metadata(directory.join(format!("{candidate}.toml"))).is_ok()
    });
    storage::atomic_write_config(&directory.join(format!("{id}.toml")), contents.as_bytes())?;
    Ok(id)
}

/// Updates an existing custom theme file atomically off the UI thread (following user-owned symlinks).
pub(crate) fn save_existing_custom_theme(
    id: &str,
    name: &str,
    colors: Colors,
) -> io::Result<String> {
    validate_custom_theme_id(id)?;
    let trimmed = validate_theme_name(name)
        .map_err(|msg| io::Error::new(io::ErrorKind::InvalidInput, msg))?;
    let contents = format_custom_theme_toml(&trimmed, &colors);
    let directory = themes_directory();
    fs::create_dir_all(&directory)?;
    storage::atomic_write_config(&theme_file_path(id), contents.as_bytes())?;
    Ok(id.to_owned())
}

/// Removes a custom theme file (or symlink) from `themes_directory()` off the UI thread.
pub(crate) fn delete_custom_theme(id: &str) -> io::Result<()> {
    validate_custom_theme_id(id)?;
    match fs::remove_file(theme_file_path(id)) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

/// Localized error text for a theme validation or save failure.
pub(crate) fn save_error_text(error: &io::Error) -> String {
    let refused_destination = error
        .get_ref()
        .is_some_and(|inner| inner.is::<storage::DestinationError>());
    if error.kind() == io::ErrorKind::InvalidInput && !refused_destination {
        tr(&error.to_string())
    } else {
        rust_i18n::t!(
            "Could not save the theme: %{error}",
            error = io_error_detail(error)
        )
        .into_owned()
    }
}

/// Localized error text for a theme deletion failure.
pub(crate) fn delete_error_text(name: &str, error: &io::Error) -> String {
    rust_i18n::t!(
        "Could not delete “%{name}”: %{error}",
        name = name,
        error = io_error_detail(error)
    )
    .into_owned()
}
