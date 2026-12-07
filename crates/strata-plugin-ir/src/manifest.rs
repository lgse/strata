// SPDX-License-Identifier: MIT

use std::collections::HashSet;
use std::fmt;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Maximum nesting depth permitted for recursive `object_list` settings schemas.
pub const MAX_SCHEMA_DEPTH: usize = 4;

/// Errors returned while loading or validating a plugin's `manifest.toml`.
#[derive(Debug, Error)]
pub enum ManifestError {
    /// Failed to read `manifest.toml` from disk.
    #[error("failed to read manifest at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    /// Failed to deserialize TOML syntax or types.
    #[error("invalid manifest TOML{}: {message}", path.as_ref().map(|p| format!(" at {}", p.display())).unwrap_or_default())]
    Parse {
        path: Option<PathBuf>,
        message: String,
    },

    /// Manifest failed semantic validation.
    #[error("invalid manifest for plugin '{plugin_id}': {message}")]
    Validation { plugin_id: String, message: String },
}

/// Discovery source of a plugin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PluginSource {
    /// First-party optional plugin shipped with Strata (disabled by default).
    Bundled,
    /// User-installed plugin under `$XDG_CONFIG_HOME/strata/plugins/` (enabled by default).
    User,
}

/// Extension points a plugin can participate in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PluginKind {
    /// Custom file previewer rendered in Strata's preview drawer.
    #[serde(alias = "Preview")]
    Preview,
}

/// Host capabilities declared in `manifest.toml` and enforced by `strata-luau`.
///
/// Reading the active preview file via `strata.file` is scoped automatically and
/// does not require any capability.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Capability {
    /// Write text to the system clipboard (`strata.clipboard`).
    #[serde(alias = "Clipboard")]
    Clipboard,
    /// Read-only filesystem access to companion/sidecar files (`strata.fs`).
    #[serde(alias = "Fs")]
    Fs,
    /// Execute a `bwrap`-jailed subprocess (`strata.process`).
    #[serde(alias = "Process")]
    Process,
    /// Schedule deferred action callbacks (`strata.timer`).
    #[serde(alias = "Timer")]
    Timer,
}

impl Capability {
    /// Canonical lowercase name used in manifests, diagnostics, and error messages.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Clipboard => "clipboard",
            Self::Fs => "fs",
            Self::Process => "process",
            Self::Timer => "timer",
        }
    }
}

impl fmt::Display for Capability {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// File matching rules and precedence metadata for `[preview]` manifests.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreviewMatcher {
    /// Case-insensitive file extensions without a leading dot (e.g. `"ttf"`, `"sqlite3"`).
    #[serde(default)]
    pub extensions: Vec<String>,
    /// MIME types supporting exact matches and `type/*` wildcards (e.g. `"font/*"`).
    #[serde(default)]
    pub mime_types: Vec<String>,
    /// Filename glob patterns supporting `*` and `?` wildcards (e.g. `"*.pem"`, `"Makefile"`).
    #[serde(default)]
    pub filename_globs: Vec<String>,
    /// Tie-breaking priority when multiple plugins match the same file (higher wins).
    #[serde(default)]
    pub priority: i32,
    /// When `true`, this plugin runs before Strata's built-in previewer.
    #[serde(default)]
    pub override_builtin: bool,
}

impl PreviewMatcher {
    /// Returns `true` when no matcher rules are configured.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.extensions.is_empty() && self.mime_types.is_empty() && self.filename_globs.is_empty()
    }

    /// Returns `true` if a file with `name` and `mime` satisfies any rule in this matcher.
    #[must_use]
    pub fn matches(&self, name: &str, mime: &str) -> bool {
        self.matches_extension(name) || self.matches_mime(mime) || self.matches_glob(name)
    }

    fn matches_extension(&self, name: &str) -> bool {
        let single_ext = Path::new(name).extension().and_then(|e| e.to_str());
        self.extensions.iter().any(|raw| {
            let pat = raw.trim().trim_start_matches('.');
            if pat.is_empty() {
                return false;
            }
            if pat.contains('.') {
                matches_compound_extension(name, pat)
            } else {
                single_ext.is_some_and(|ext| ext.eq_ignore_ascii_case(pat))
            }
        })
    }

    fn matches_mime(&self, mime: &str) -> bool {
        let trimmed_mime = mime.trim();
        if trimmed_mime.is_empty() {
            return false;
        }
        self.mime_types
            .iter()
            .any(|pattern| mime_matches(pattern.trim(), trimmed_mime))
    }

    fn matches_glob(&self, name: &str) -> bool {
        self.filename_globs
            .iter()
            .any(|pattern| !pattern.is_empty() && glob_match(pattern, name))
    }
}

/// Option entry for [`SettingFieldKind::Enum`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnumOption {
    /// Wire value stored in `plugins.toml` and passed to Luau `config`.
    pub value: String,
    /// Human-readable label shown in Settings.
    pub label: String,
    /// Optional explanatory subtitle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// Typed schema variant for a declarative `[[settings_schema]]` entry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SettingFieldKind {
    Bool,
    Int {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        step: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unit: Option<String>,
    },
    Float {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        step: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unit: Option<String>,
    },
    Enum {
        options: Vec<EnumOption>,
    },
    String {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        placeholder: Option<String>,
        #[serde(default)]
        secret: bool,
    },
    StringList,
    ObjectList {
        item_fields: Vec<SettingFieldSchema>,
    },
}

/// Declarative setting definition rendered in Settings → Plugins.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SettingFieldSchema {
    /// Key inside `defaults` and saved plugin settings.
    pub key: String,
    /// Human-readable control label.
    pub label: String,
    /// Optional helper description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Optional Settings section heading grouping related fields.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section: Option<String>,
    /// Control type and constraints.
    #[serde(flatten)]
    pub kind: SettingFieldKind,
}

fn default_entry() -> String {
    "init.luau".to_owned()
}

/// Validated metadata parsed from a plugin's `manifest.toml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PluginManifest {
    /// Unique reverse-DNS or kebab-case plugin identifier (ASCII `[A-Za-z0-9._-]`).
    pub id: String,
    /// Human-readable plugin name.
    pub name: String,
    /// Semantic or display version string.
    pub version: String,
    /// Short summary shown in Settings → Plugins.
    #[serde(default)]
    pub description: String,
    /// Relative Luau entry script path inside the plugin directory.
    #[serde(default = "default_entry")]
    pub entry: String,
    /// Extension points implemented by this plugin.
    #[serde(default)]
    pub kinds: Vec<PluginKind>,
    /// Host capabilities requested by this plugin.
    #[serde(default)]
    pub capabilities: Vec<Capability>,
    /// Preview matching rules (required when [`PluginKind::Preview`] is declared).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<PreviewMatcher>,
    /// Default configuration table merged beneath user overrides.
    #[serde(default)]
    pub defaults: serde_json::Map<String, serde_json::Value>,
    /// Declarative schema generating per-plugin Settings UI controls.
    #[serde(default)]
    pub settings_schema: Vec<SettingFieldSchema>,
}

impl PluginManifest {
    /// Parses and validates a manifest from a TOML string.
    pub fn from_toml_str(src: &str) -> Result<Self, ManifestError> {
        let manifest: Self = toml::from_str(src).map_err(|err| ManifestError::Parse {
            path: None,
            message: err.to_string(),
        })?;
        manifest.validate()?;
        Ok(manifest)
    }

    /// Reads, parses, and validates a `manifest.toml` file from disk.
    pub fn from_file(path: &Path) -> Result<Self, ManifestError> {
        let content = std::fs::read_to_string(path).map_err(|source| ManifestError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        let manifest: Self = toml::from_str(&content).map_err(|err| ManifestError::Parse {
            path: Some(path.to_path_buf()),
            message: err.to_string(),
        })?;
        manifest.validate()?;
        Ok(manifest)
    }

    /// Validates identifier syntax, entry path safety, preview matchers, and settings schema.
    pub fn validate(&self) -> Result<(), ManifestError> {
        validate_id(&self.id)?;
        if self.name.trim().is_empty() {
            return Err(validation_err(&self.id, "'name' must not be empty"));
        }
        if self.version.trim().is_empty() {
            return Err(validation_err(&self.id, "'version' must not be empty"));
        }
        validate_entry_path(&self.id, &self.entry)?;
        if self.kinds.is_empty() {
            return Err(validation_err(
                &self.id,
                "'kinds' must declare at least one plugin kind",
            ));
        }
        if self.has_kind(PluginKind::Preview) {
            validate_preview_matcher(&self.id, self.preview.as_ref())?;
        }
        validate_schema_fields(&self.id, &self.settings_schema, 0)?;
        Ok(())
    }

    /// Returns `true` if `kind` is declared in `self.kinds`.
    #[must_use]
    pub fn has_kind(&self, kind: PluginKind) -> bool {
        self.kinds.contains(&kind)
    }

    /// Returns `true` if `cap` is declared in `self.capabilities`.
    #[must_use]
    pub fn has_capability(&self, cap: Capability) -> bool {
        self.capabilities.contains(&cap)
    }
}

fn validation_err(plugin_id: &str, message: impl Into<String>) -> ManifestError {
    ManifestError::Validation {
        plugin_id: plugin_id.to_owned(),
        message: message.into(),
    }
}

fn validate_id(id: &str) -> Result<(), ManifestError> {
    let valid_chars = id
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    if id.is_empty() || id == "." || id == ".." || !valid_chars {
        return Err(validation_err(
            id,
            "'id' must be non-empty ASCII matching [A-Za-z0-9._-] and cannot be '.' or '..'",
        ));
    }
    Ok(())
}

fn validate_entry_path(plugin_id: &str, entry: &str) -> Result<(), ManifestError> {
    if entry.trim().is_empty() || entry.contains('\0') || entry.contains('\\') {
        return Err(validation_err(
            plugin_id,
            format!("'entry' path '{entry}' must be a non-empty relative POSIX path"),
        ));
    }
    let path = Path::new(entry);
    if path.is_absolute() {
        return Err(validation_err(
            plugin_id,
            format!("'entry' path '{entry}' must be relative"),
        ));
    }
    let mut has_normal = false;
    for comp in path.components() {
        match comp {
            Component::Normal(_) => has_normal = true,
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(validation_err(
                    plugin_id,
                    format!("'entry' path '{entry}' must stay inside the plugin directory"),
                ));
            }
        }
    }
    if !has_normal {
        return Err(validation_err(
            plugin_id,
            format!("'entry' path '{entry}' must point to a script file"),
        ));
    }
    Ok(())
}

fn validate_preview_matcher(
    plugin_id: &str,
    matcher: Option<&PreviewMatcher>,
) -> Result<(), ManifestError> {
    let Some(matcher) = matcher else {
        return Err(validation_err(
            plugin_id,
            "preview plugin must define a [preview] table with at least one matcher",
        ));
    };
    if matcher.is_empty() {
        return Err(validation_err(
            plugin_id,
            "[preview] must specify at least one extension, mime_type, or filename_glob",
        ));
    }
    if matcher
        .extensions
        .iter()
        .any(|e| e.trim().trim_start_matches('.').is_empty())
    {
        return Err(validation_err(
            plugin_id,
            "[preview].extensions entries must not be empty",
        ));
    }
    if matcher.mime_types.iter().any(|m| m.trim().is_empty()) {
        return Err(validation_err(
            plugin_id,
            "[preview].mime_types entries must not be empty",
        ));
    }
    if matcher.filename_globs.iter().any(|g| g.is_empty()) {
        return Err(validation_err(
            plugin_id,
            "[preview].filename_globs entries must not be empty",
        ));
    }
    Ok(())
}

fn validate_schema_fields(
    plugin_id: &str,
    fields: &[SettingFieldSchema],
    depth: usize,
) -> Result<(), ManifestError> {
    let mut seen_keys = HashSet::new();
    for field in fields {
        validate_field_identity(plugin_id, field, &mut seen_keys)?;
        validate_field_kind(plugin_id, &field.key, &field.kind, depth)?;
    }
    Ok(())
}

fn validate_field_identity<'a>(
    plugin_id: &str,
    field: &'a SettingFieldSchema,
    seen_keys: &mut HashSet<&'a str>,
) -> Result<(), ManifestError> {
    if field.key.trim().is_empty() || field.key.chars().any(char::is_whitespace) {
        return Err(validation_err(
            plugin_id,
            format!(
                "settings_schema key '{}' must be non-empty without whitespace",
                field.key
            ),
        ));
    }
    if !seen_keys.insert(field.key.as_str()) {
        return Err(validation_err(
            plugin_id,
            format!("duplicate settings_schema key '{}'", field.key),
        ));
    }
    if field.label.trim().is_empty() {
        return Err(validation_err(
            plugin_id,
            format!(
                "settings_schema field '{}' must have a non-empty label",
                field.key
            ),
        ));
    }
    Ok(())
}

fn validate_field_kind(
    plugin_id: &str,
    key: &str,
    kind: &SettingFieldKind,
    depth: usize,
) -> Result<(), ManifestError> {
    match kind {
        SettingFieldKind::Int { min, max, step, .. } => {
            validate_int_bounds(plugin_id, key, *min, *max, *step)
        }
        SettingFieldKind::Float { min, max, step, .. } => {
            validate_float_bounds(plugin_id, key, *min, *max, *step)
        }
        SettingFieldKind::Enum { options } => validate_enum_options(plugin_id, key, options),
        SettingFieldKind::ObjectList { item_fields } => {
            validate_object_list(plugin_id, key, item_fields, depth)
        }
        SettingFieldKind::Bool | SettingFieldKind::String { .. } | SettingFieldKind::StringList => {
            Ok(())
        }
    }
}

fn validate_int_bounds(
    plugin_id: &str,
    key: &str,
    min: Option<i64>,
    max: Option<i64>,
    step: Option<i64>,
) -> Result<(), ManifestError> {
    if let (Some(lo), Some(hi)) = (min, max)
        && lo > hi
    {
        return Err(validation_err(
            plugin_id,
            format!("settings_schema int field '{key}' has min ({lo}) > max ({hi})"),
        ));
    }
    if let Some(s) = step
        && s <= 0
    {
        return Err(validation_err(
            plugin_id,
            format!("settings_schema int field '{key}' has non-positive step ({s})"),
        ));
    }
    Ok(())
}

fn validate_float_bounds(
    plugin_id: &str,
    key: &str,
    min: Option<f64>,
    max: Option<f64>,
    step: Option<f64>,
) -> Result<(), ManifestError> {
    for (name, val) in [("min", min), ("max", max), ("step", step)] {
        if let Some(v) = val
            && !v.is_finite()
        {
            return Err(validation_err(
                plugin_id,
                format!("settings_schema float field '{key}' has non-finite {name} ({v})"),
            ));
        }
    }
    if let (Some(lo), Some(hi)) = (min, max)
        && lo > hi
    {
        return Err(validation_err(
            plugin_id,
            format!("settings_schema float field '{key}' has min ({lo}) > max ({hi})"),
        ));
    }
    if let Some(s) = step
        && s <= 0.0
    {
        return Err(validation_err(
            plugin_id,
            format!("settings_schema float field '{key}' has non-positive step ({s})"),
        ));
    }
    Ok(())
}

fn validate_enum_options(
    plugin_id: &str,
    key: &str,
    options: &[EnumOption],
) -> Result<(), ManifestError> {
    if options.is_empty() {
        return Err(validation_err(
            plugin_id,
            format!("settings_schema enum field '{key}' must define at least one option"),
        ));
    }
    let mut seen = HashSet::new();
    for opt in options {
        if opt.value.trim().is_empty() || opt.label.trim().is_empty() {
            return Err(validation_err(
                plugin_id,
                format!(
                    "settings_schema enum field '{key}' options require non-empty value and label"
                ),
            ));
        }
        if !seen.insert(opt.value.as_str()) {
            return Err(validation_err(
                plugin_id,
                format!(
                    "settings_schema enum field '{key}' has duplicate option value '{}'",
                    opt.value
                ),
            ));
        }
    }
    Ok(())
}

fn validate_object_list(
    plugin_id: &str,
    key: &str,
    item_fields: &[SettingFieldSchema],
    depth: usize,
) -> Result<(), ManifestError> {
    if depth + 1 >= MAX_SCHEMA_DEPTH {
        return Err(validation_err(
            plugin_id,
            format!(
                "settings_schema object_list field '{key}' exceeds maximum nesting depth ({MAX_SCHEMA_DEPTH})"
            ),
        ));
    }
    if item_fields.is_empty() {
        return Err(validation_err(
            plugin_id,
            format!(
                "settings_schema object_list field '{key}' must define at least one item_field"
            ),
        ));
    }
    validate_schema_fields(plugin_id, item_fields, depth + 1)
}

fn matches_compound_extension(name: &str, pat: &str) -> bool {
    let suffix_len = pat.len() + 1;
    if name.len() <= suffix_len {
        return false;
    }
    let split_at = name.len() - suffix_len;
    if !name.is_char_boundary(split_at) {
        return false;
    }
    let tail = &name[split_at..];
    tail.as_bytes().first() == Some(&b'.') && tail[1..].eq_ignore_ascii_case(pat)
}

fn mime_matches(pattern: &str, mime: &str) -> bool {
    if pattern.is_empty() {
        return false;
    }
    if pattern == "*" || pattern == "*/*" {
        return true;
    }
    if let Some(prefix) = pattern.strip_suffix("/*") {
        let Some((mime_type, _subtype)) = mime.split_once('/') else {
            return false;
        };
        return mime_type.eq_ignore_ascii_case(prefix);
    }
    mime.eq_ignore_ascii_case(pattern)
}

/// Iterative glob matching supporting `*` (zero or more chars) and `?` (single char).
fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star_pi: Option<usize> = None;
    let mut star_ti: usize = 0;

    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_pi = Some(pi);
            star_ti = ti;
            pi += 1;
        } else if let Some(sp) = star_pi {
            pi = sp + 1;
            star_ti += 1;
            ti = star_ti;
        } else {
            return false;
        }
    }

    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

#[cfg(test)]
mod tests;
