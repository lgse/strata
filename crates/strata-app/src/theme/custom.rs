// SPDX-License-Identifier: MIT

use std::{fmt::Write as _, fs, io, path::PathBuf};

use strata_core::storage;
use strata_fs::services::io_error_detail;
use strata_kit::theme::{Colors, SourceColors, Theme, syntax};

use super::themes_directory;

const FALLBACK_CUSTOM_THEME_ID: &str = "custom-theme";

/// Validated, trimmed non-empty display name for a custom theme.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ThemeName(String);

impl ThemeName {
    /// Validates and trims a theme name, returning an English catalog key on failure.
    pub(crate) fn parse(raw: &str) -> Result<Self, &'static str> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err("Enter a theme name");
        }
        Ok(Self(trimmed.to_owned()))
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

/// Validated custom theme file stem guaranteed to stay strictly inside `themes_directory()`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CustomThemeId(String);

impl CustomThemeId {
    pub(crate) fn parse(raw: &str) -> io::Result<Self> {
        let valid = !raw.is_empty()
            && raw != "."
            && raw != ".."
            && !raw.contains('/')
            && !raw.contains('\\')
            && !raw.contains('\0');
        if !valid {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Invalid theme id",
            ));
        }
        Ok(Self(raw.to_owned()))
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }

    fn file_path(&self) -> PathBuf {
        themes_directory().join(format!("{}.toml", self.0))
    }
}

/// Validated custom theme contents ready to serialize or write to disk.
#[derive(Clone, Debug)]
pub(crate) struct ThemeDraft {
    pub(crate) name: ThemeName,
    pub(crate) colors: Colors,
}

/// Existing theme ids in the loaded library used to avoid collisions when creating a new theme.
#[derive(Clone, Debug, Default)]
pub(crate) struct TakenThemeIds(Vec<String>);

impl TakenThemeIds {
    pub(crate) fn from_iter(ids: impl IntoIterator<Item = String>) -> Self {
        Self(ids.into_iter().collect())
    }

    fn contains(&self, candidate: &str) -> bool {
        self.0.iter().any(|existing| existing == candidate)
    }
}

/// Details of a failed custom theme deletion for error presentation.
pub(crate) struct DeleteFailure<'a> {
    pub(crate) name: &'a str,
    pub(crate) error: &'a io::Error,
}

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

pub(crate) fn slugify(name: &ThemeName) -> String {
    name.as_str()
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
pub(crate) fn custom_theme_id(name: &ThemeName, taken: impl Fn(&str) -> bool) -> String {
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

/// Serializes `draft` (with resolved syntax roles) in Strata's custom theme TOML format.
pub(crate) fn format_custom_theme_toml(draft: &ThemeDraft) -> String {
    let colors = &draft.colors;
    let syntax = syntax::resolve(colors);
    let mut out = String::new();
    let _ = writeln!(
        out,
        "name = {}",
        escape_toml_basic_string(draft.name.as_str())
    );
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

/// Writes a new custom theme off the UI thread without replacing any existing theme id or file.
pub(crate) fn save_new_custom_theme(
    draft: &ThemeDraft,
    taken: &TakenThemeIds,
) -> io::Result<String> {
    let contents = format_custom_theme_toml(draft);
    let directory = themes_directory();
    fs::create_dir_all(&directory)?;
    let id = custom_theme_id(&draft.name, |candidate| {
        taken.contains(candidate)
            || fs::symlink_metadata(directory.join(format!("{candidate}.toml"))).is_ok()
    });
    storage::atomic_write_config(&directory.join(format!("{id}.toml")), contents.as_bytes())?;
    Ok(id)
}

/// Replace only the editor's fields. TOML spans preserve comments, dotted keys,
/// inline tables and fields added by newer versions without a second TOML grammar.
fn edit_palette(existing: &str, draft: &ThemeDraft) -> io::Result<String> {
    use toml::de::DeTable;

    let invalid = |err| io::Error::new(io::ErrorKind::InvalidData, err);
    let doc = DeTable::parse(existing).map_err(invalid)?;
    let palette = format_custom_theme_toml(draft);
    let fields = DeTable::parse(&palette).map_err(invalid)?;
    let mut edits = Vec::new();
    let mut output = String::new();
    for (key, value) in fields.get_ref().iter() {
        let name: &str = key.get_ref();
        let replacement = &palette[value.span()];
        if let Some(old) = doc.get_ref().get(name) {
            if old.get_ref().as_str().is_none() {
                return Err(io::ErrorKind::InvalidData.into());
            }
            edits.push((old.span(), replacement));
        } else {
            // A root key appended after a table would become part of that table.
            let _ = writeln!(output, "{name} = {replacement}");
        }
    }
    edits.sort_by_key(|(span, _)| span.start);
    let mut cursor = 0;
    for (span, replacement) in edits {
        output.push_str(&existing[cursor..span.start]);
        output.push_str(replacement);
        cursor = span.end;
    }
    output.push_str(&existing[cursor..]);
    Ok(output)
}

/// Updates an existing custom theme file atomically off the UI thread (following user-owned symlinks).
pub(crate) fn save_existing_custom_theme(
    id: &CustomThemeId,
    draft: &ThemeDraft,
) -> io::Result<String> {
    let path = id.file_path();
    let existing = fs::read_to_string(&path)?;
    let contents = edit_palette(&existing, draft)?;
    strata_kit::theme::parse_custom(id.as_str(), &contents)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    storage::atomic_write_config(&path, contents.as_bytes())?;
    Ok(id.as_str().to_owned())
}

/// Removes a custom theme file (or symlink) from `themes_directory()` off the UI thread.
pub(crate) fn delete_custom_theme(id: &CustomThemeId) -> io::Result<()> {
    match fs::remove_file(id.file_path()) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

/// Localized error text for a theme save failure.
pub(crate) fn save_error_text(error: &io::Error) -> String {
    rust_i18n::t!(
        "Could not save the theme: %{error}",
        error = io_error_detail(error)
    )
    .into_owned()
}

/// Localized error text for a theme deletion failure.
pub(crate) fn delete_error_text(failure: DeleteFailure<'_>) -> String {
    rust_i18n::t!(
        "Could not delete “%{name}”: %{error}",
        name = failure.name,
        error = io_error_detail(failure.error)
    )
    .into_owned()
}
