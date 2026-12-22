// SPDX-License-Identifier: MIT

//! Persistence and discovery paths for Luau plugins (`plugins.toml`).

use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsString,
    fs,
    future::Future,
    io,
    path::{Path, PathBuf},
    time::Duration,
};

use serde::{Deserialize, Serialize};

use super::{lock_saves, read_state_file, settings_path};
use crate::storage::{
    file_stamp,
    writer::{self, Policy},
};

mod embedded;

pub use embedded::{bundled_plugin_ids, restore_missing_bundled_plugins};

const PLUGINS_DIR_NAME: &str = "plugins";
const PLUGINS_CONFIG_FILE: &str = "plugins.toml";
const BUNDLED_PLUGINS_ENV: &str = "STRATA_BUNDLED_PLUGINS_DIR";
const DEFAULT_XDG_DATA_DIRS: &str = "/usr/local/share:/usr/share";
const PLUGINS_LOCK_WAIT: Duration = Duration::from_millis(500);
const MAX_EXE_ANCESTORS: usize = 4;

/// Persisted user override for a plugin-provided List view column under
/// `[plugins.<id>.columns.<col_id>]` in `plugins.toml`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginColumnOverride {
    /// Explicit visibility override (`None` follows manifest `auto_show`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible: Option<bool>,
    /// Explicit width override in points (`None` follows manifest `width`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<i32>,
    /// Explicit anchor column ID (`Some("")` = before first column, `None` = manifest `default_after`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
}

impl PluginColumnOverride {
    pub fn is_empty(&self) -> bool {
        self.visible.is_none() && self.width.is_none() && self.after.is_none()
    }
}

/// Per-plugin persisted user overrides stored under `[plugins.<id>]` in `plugins.toml`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PluginStoredConfig {
    /// Explicit enable override; `None` follows source & manifest `default_enabled`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    /// What a user plugin's manifest asked for when the user turned it on.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub granted: BTreeSet<String>,
    /// Explicit preview precedence override; `None` follows the plugin manifest default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub override_builtin: Option<bool>,
    /// User setting overrides merged on top of the plugin manifest's `[defaults]`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub settings: BTreeMap<String, serde_json::Value>,
    /// User List view column layout/width/visibility overrides keyed by column ID.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub columns: BTreeMap<String, PluginColumnOverride>,
    /// User collapse state overrides for sidebar plugin sections keyed by section ID.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub sidebar_sections: BTreeMap<String, bool>,
}

impl PluginStoredConfig {
    pub fn is_empty(&self) -> bool {
        self.enabled.is_none()
            && self.granted.is_empty()
            && self.override_builtin.is_none()
            && self.settings.is_empty()
            && self.columns.is_empty()
            && self.sidebar_sections.is_empty()
    }
}

/// Root document persisted in `$XDG_CONFIG_HOME/strata/plugins.toml`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PluginsConfig {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub plugins: BTreeMap<String, PluginStoredConfig>,
}

/// Where a discovered plugin comes from, which decides what it needs before it runs.
#[derive(Clone, Copy, Debug)]
pub enum PluginOrigin<'a> {
    /// Ships with Strata and follows its manifest until the user chooses.
    Bundled { default_enabled: bool },
    /// Installed by the user: off until they turn it on, and off again once its manifest asks
    /// for a permission they were not shown then.
    User { permissions: &'a BTreeSet<String> },
}

impl PluginsConfig {
    pub fn effective_enabled(&self, id: &str, origin: PluginOrigin<'_>) -> bool {
        let entry = self.plugins.get(id);
        let chosen = entry.and_then(|entry| entry.enabled);
        match origin {
            PluginOrigin::Bundled { default_enabled } => chosen.unwrap_or(default_enabled),
            PluginOrigin::User { permissions } => {
                chosen == Some(true)
                    && entry.is_some_and(|entry| permissions.is_subset(&entry.granted))
            }
        }
    }

    /// Whether the user turned `id` on and its manifest now asks for more than they allowed.
    pub fn awaits_consent(&self, id: &str, permissions: &BTreeSet<String>) -> bool {
        self.plugins.get(id).is_some_and(|entry| {
            entry.enabled == Some(true) && !permissions.is_subset(&entry.granted)
        })
    }

    pub fn effective_override_builtin(&self, id: &str, manifest_default: bool) -> bool {
        self.plugins
            .get(id)
            .and_then(|entry| entry.override_builtin)
            .unwrap_or(manifest_default)
    }

    /// `granted` is what the user was shown when turning a user plugin on. Turning a plugin
    /// off forgets it.
    pub fn set_enabled(&mut self, id: &str, enabled: bool, granted: BTreeSet<String>) {
        let entry = self.plugins.entry(id.to_owned()).or_default();
        entry.enabled = Some(enabled);
        entry.granted = if enabled { granted } else { BTreeSet::new() };
    }

    pub fn set_override_builtin(&mut self, id: &str, override_builtin: bool) {
        self.plugins
            .entry(id.to_owned())
            .or_default()
            .override_builtin = Some(override_builtin);
    }

    pub fn set_setting(&mut self, id: &str, key: String, value: serde_json::Value) {
        self.plugins
            .entry(id.to_owned())
            .or_default()
            .settings
            .insert(key, value);
    }

    pub fn reset_plugin_settings(&mut self, id: &str) {
        if let Some(entry) = self.plugins.get_mut(id) {
            entry.settings.clear();
            if entry.is_empty() {
                self.plugins.remove(id);
            }
        }
    }

    pub fn column_override(&self, id: &str, col_id: &str) -> Option<&PluginColumnOverride> {
        self.plugins.get(id)?.columns.get(col_id)
    }

    pub fn set_column_override(
        &mut self,
        id: &str,
        col_id: impl Into<String>,
        override_val: PluginColumnOverride,
    ) {
        let col_id = col_id.into();
        if override_val.is_empty() {
            if let Some(entry) = self.plugins.get_mut(id) {
                entry.columns.remove(&col_id);
                if entry.is_empty() {
                    self.plugins.remove(id);
                }
            }
            return;
        }
        self.plugins
            .entry(id.to_owned())
            .or_default()
            .columns
            .insert(col_id, override_val);
    }

    pub fn clear_column_overrides(&mut self, id: &str) {
        if let Some(entry) = self.plugins.get_mut(id) {
            entry.columns.clear();
            if entry.is_empty() {
                self.plugins.remove(id);
            }
        }
    }

    pub fn clear_all_column_overrides(&mut self) {
        let ids: Vec<String> = self.plugins.keys().cloned().collect();
        for id in ids {
            self.clear_column_overrides(&id);
        }
    }

    pub fn sidebar_section_collapsed(
        &self,
        id: &str,
        section_id: &str,
        default_collapsed: bool,
    ) -> bool {
        self.plugins
            .get(id)
            .and_then(|entry| entry.sidebar_sections.get(section_id))
            .copied()
            .unwrap_or(default_collapsed)
    }

    pub fn set_sidebar_section_collapsed(&mut self, id: &str, section_id: String, collapsed: bool) {
        self.plugins
            .entry(id.to_owned())
            .or_default()
            .sidebar_sections
            .insert(section_id, collapsed);
    }

    pub fn merged_settings(
        &self,
        id: &str,
        defaults: &BTreeMap<String, serde_json::Value>,
    ) -> BTreeMap<String, serde_json::Value> {
        let mut merged = defaults.clone();
        if let Some(entry) = self.plugins.get(id) {
            for (key, value) in &entry.settings {
                merged.insert(key.clone(), value.clone());
            }
        }
        merged
    }
}

fn config_root() -> PathBuf {
    settings_path()
        .parent()
        .map_or_else(crate::storage::config_directory, Path::to_path_buf)
}

/// User plugins directory (`$XDG_CONFIG_HOME/strata/plugins`).
pub fn plugins_dir() -> PathBuf {
    config_root().join(PLUGINS_DIR_NAME)
}

pub fn plugins_config_path() -> PathBuf {
    config_root().join(PLUGINS_CONFIG_FILE)
}

/// Where bundled first-party plugins are looked for: `STRATA_BUNDLED_PLUGINS_DIR`, the installed
/// `../share/strata/plugins` beside the executable, a source checkout's `data/plugins` in a
/// development build, and `$XDG_DATA_DIRS/strata/plugins`.
pub fn bundled_plugins_dirs() -> Vec<PathBuf> {
    bundled_plugins_dirs_from(BundledSearch {
        env_override: std::env::var_os(BUNDLED_PLUGINS_ENV),
        exe_path: std::env::current_exe().ok(),
        xdg_data_dirs: std::env::var_os("XDG_DATA_DIRS"),
        source_checkout: cfg!(debug_assertions),
    })
}

struct BundledSearch {
    env_override: Option<OsString>,
    exe_path: Option<PathBuf>,
    xdg_data_dirs: Option<OsString>,
    /// Whether `data/plugins` above the executable counts. A plugin found in a bundled directory
    /// is first-party and may be enabled by default, so an installed binary must not trust what
    /// sits above it: `/usr/bin/strata` would load `/data/plugins`.
    source_checkout: bool,
}

/// A relative entry would resolve against whatever directory Strata was started from.
fn push_unique(dirs: &mut Vec<PathBuf>, candidate: PathBuf) {
    if candidate.is_absolute() && !dirs.contains(&candidate) {
        dirs.push(candidate);
    }
}

/// Where every install path and the in-app updater put the bundled plugins of the binary in
/// `exe_dir`.
pub fn installed_bundled_plugins_dir(exe_dir: &Path) -> PathBuf {
    exe_dir.join("../share/strata/plugins")
}

fn push_exe_relative_bundled_dirs(dirs: &mut Vec<PathBuf>, exe_path: &Path, source_checkout: bool) {
    let Some(exe_dir) = exe_path.parent() else {
        return;
    };
    let installed_share = installed_bundled_plugins_dir(exe_dir);
    if installed_share.is_dir() {
        push_unique(
            dirs,
            installed_share.canonicalize().unwrap_or(installed_share),
        );
    }
    if !source_checkout {
        return;
    }
    for ancestor in exe_dir.ancestors().take(MAX_EXE_ANCESTORS) {
        let candidate = ancestor.join("data").join(PLUGINS_DIR_NAME);
        if candidate.is_dir() {
            push_unique(dirs, candidate.canonicalize().unwrap_or(candidate));
        }
    }
}

fn bundled_plugins_dirs_from(search: BundledSearch) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(override_dirs) = search.env_override.filter(|value| !value.is_empty()) {
        for dir in std::env::split_paths(&override_dirs) {
            push_unique(&mut dirs, dir);
        }
    }
    if let Some(exe) = search.exe_path {
        push_exe_relative_bundled_dirs(&mut dirs, &exe, search.source_checkout);
    }
    let data_dirs = search
        .xdg_data_dirs
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| OsString::from(DEFAULT_XDG_DATA_DIRS));
    for dir in std::env::split_paths(&data_dirs) {
        push_unique(&mut dirs, dir.join("strata").join(PLUGINS_DIR_NAME));
    }
    dirs
}

/// Loads `plugins.toml` from `path`.
///
/// Missing files yield an empty [`PluginsConfig`]. Unknown top-level keys are ignored, and
/// malformed fields inside individual plugin tables are logged and skipped without discarding
/// sibling entries.
pub fn load_plugins_config(path: &Path) -> io::Result<PluginsConfig> {
    let Some(contents) = read_state_file(path)? else {
        return Ok(PluginsConfig::default());
    };
    parse_plugins_config(&contents)
}

pub fn parse_plugins_config(contents: &str) -> io::Result<PluginsConfig> {
    let table: toml::Table = toml::from_str(contents)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    let mut config = PluginsConfig::default();
    let Some(plugins_value) = table.get("plugins") else {
        return Ok(config);
    };
    let Some(plugins_table) = plugins_value.as_table() else {
        tracing::warn!("plugins.toml `plugins` entry is not a table; ignoring invalid section");
        return Ok(config);
    };
    for (id, value) in plugins_table {
        let Some(entry_table) = value.as_table() else {
            tracing::warn!(plugin_id = %id, "ignoring non-table plugin entry in plugins.toml");
            continue;
        };
        let entry = parse_plugin_entry(id, entry_table);
        if !entry.is_empty() {
            config.plugins.insert(id.clone(), entry);
        }
    }
    Ok(config)
}

fn parse_optional_bool(id: &str, field: &str, value: &toml::Value) -> Option<bool> {
    match value.as_bool() {
        Some(flag) => Some(flag),
        None => {
            tracing::warn!(plugin_id = %id, field, "ignoring invalid boolean in plugins.toml");
            None
        }
    }
}

fn parse_plugin_entry(id: &str, table: &toml::Table) -> PluginStoredConfig {
    let enabled = table
        .get("enabled")
        .and_then(|value| parse_optional_bool(id, "enabled", value));
    let override_builtin = table
        .get("override_builtin")
        .and_then(|value| parse_optional_bool(id, "override_builtin", value));
    let settings = parse_plugin_settings(id, table.get("settings"));
    let columns = parse_plugin_columns(id, table.get("columns"));
    let sidebar_sections = parse_sidebar_sections(id, table.get("sidebar_sections"));
    PluginStoredConfig {
        enabled,
        granted: parse_granted(id, table.get("granted")),
        override_builtin,
        settings,
        columns,
        sidebar_sections,
    }
}

/// An entry that is not text grants nothing, so a damaged list can only turn a plugin off.
fn parse_granted(id: &str, raw_granted: Option<&toml::Value>) -> BTreeSet<String> {
    let Some(raw_granted) = raw_granted else {
        return BTreeSet::new();
    };
    let Some(entries) = raw_granted.as_array() else {
        tracing::warn!(plugin_id = %id, "ignoring non-array granted list in plugins.toml");
        return BTreeSet::new();
    };
    entries
        .iter()
        .filter_map(|entry| entry.as_str().map(str::to_owned))
        .collect()
}

fn parse_sidebar_sections(id: &str, raw_sections: Option<&toml::Value>) -> BTreeMap<String, bool> {
    let mut sections = BTreeMap::new();
    let Some(raw_sections) = raw_sections else {
        return sections;
    };
    let Some(sections_table) = raw_sections.as_table() else {
        tracing::warn!(
            plugin_id = %id,
            "ignoring non-table sidebar_sections section in plugins.toml"
        );
        return sections;
    };
    for (section_id, value) in sections_table {
        if let Some(collapsed) = parse_optional_bool(id, "sidebar_sections", value) {
            sections.insert(section_id.clone(), collapsed);
        }
    }
    sections
}

fn parse_plugin_columns(
    id: &str,
    raw_columns: Option<&toml::Value>,
) -> BTreeMap<String, PluginColumnOverride> {
    let mut columns = BTreeMap::new();
    let Some(raw_columns) = raw_columns else {
        return columns;
    };
    let Some(columns_table) = raw_columns.as_table() else {
        tracing::warn!(
            plugin_id = %id,
            "ignoring non-table columns section in plugins.toml"
        );
        return columns;
    };
    for (col_id, value) in columns_table {
        let Some(col_table) = value.as_table() else {
            tracing::warn!(
                plugin_id = %id,
                column_id = %col_id,
                "ignoring non-table column override in plugins.toml"
            );
            continue;
        };
        let entry = parse_column_override(id, col_id, col_table);
        if !entry.is_empty() {
            columns.insert(col_id.clone(), entry);
        }
    }
    columns
}

fn parse_column_override(id: &str, col_id: &str, table: &toml::Table) -> PluginColumnOverride {
    let visible = table
        .get("visible")
        .and_then(|value| parse_optional_bool(id, "columns.visible", value));
    let width = table.get("width").and_then(|value| {
        value
            .as_integer()
            .and_then(|n| i32::try_from(n).ok())
            .filter(|&w| w > 0)
            .or_else(|| {
                tracing::warn!(
                    plugin_id = %id,
                    column_id = %col_id,
                    "ignoring invalid column width in plugins.toml"
                );
                None
            })
    });
    let after = table.get("after").and_then(|value| match value.as_str() {
        Some(text) => Some(text.to_owned()),
        None => {
            tracing::warn!(
                plugin_id = %id,
                column_id = %col_id,
                "ignoring invalid column after anchor in plugins.toml"
            );
            None
        }
    });
    PluginColumnOverride {
        visible,
        width,
        after,
    }
}

fn parse_plugin_settings(
    id: &str,
    raw_settings: Option<&toml::Value>,
) -> BTreeMap<String, serde_json::Value> {
    let mut settings = BTreeMap::new();
    let Some(raw_settings) = raw_settings else {
        return settings;
    };
    let Some(settings_table) = raw_settings.as_table() else {
        tracing::warn!(
            plugin_id = %id,
            "ignoring non-table settings section in plugins.toml"
        );
        return settings;
    };
    for (key, value) in settings_table {
        if let Some(json_value) = toml_to_json(value) {
            settings.insert(key.clone(), json_value);
        } else {
            tracing::warn!(
                plugin_id = %id,
                key = %key,
                "ignoring non-representable setting value in plugins.toml"
            );
        }
    }
    settings
}

fn toml_to_json(value: &toml::Value) -> Option<serde_json::Value> {
    match value {
        toml::Value::String(text) => Some(serde_json::Value::String(text.clone())),
        toml::Value::Integer(number) => Some(serde_json::Value::Number((*number).into())),
        toml::Value::Float(number) => {
            serde_json::Number::from_f64(*number).map(serde_json::Value::Number)
        }
        toml::Value::Boolean(flag) => Some(serde_json::Value::Bool(*flag)),
        toml::Value::Datetime(datetime) => Some(serde_json::Value::String(datetime.to_string())),
        toml::Value::Array(items) => {
            let converted: Vec<serde_json::Value> = items.iter().filter_map(toml_to_json).collect();
            Some(serde_json::Value::Array(converted))
        }
        toml::Value::Table(entries) => {
            let mut object = serde_json::Map::new();
            for (key, child) in entries {
                if let Some(converted) = toml_to_json(child) {
                    object.insert(key.clone(), converted);
                }
            }
            Some(serde_json::Value::Object(object))
        }
    }
}

fn json_to_toml(value: &serde_json::Value) -> Option<toml::Value> {
    match value {
        serde_json::Value::Null => None,
        serde_json::Value::Bool(flag) => Some(toml::Value::Boolean(*flag)),
        serde_json::Value::Number(number) => {
            if let Some(integer) = number.as_i64() {
                Some(toml::Value::Integer(integer))
            } else if let Some(unsigned) = number.as_u64() {
                i64::try_from(unsigned)
                    .ok()
                    .map(toml::Value::Integer)
                    .or_else(|| number.as_f64().map(toml::Value::Float))
            } else {
                number
                    .as_f64()
                    .filter(|float| float.is_finite())
                    .map(toml::Value::Float)
            }
        }
        serde_json::Value::String(text) => Some(toml::Value::String(text.clone())),
        serde_json::Value::Array(items) => Some(toml::Value::Array(
            items.iter().filter_map(json_to_toml).collect(),
        )),
        serde_json::Value::Object(entries) => {
            let mut table = toml::Table::new();
            for (key, child) in entries {
                if let Some(converted) = json_to_toml(child) {
                    table.insert(key.clone(), converted);
                }
            }
            Some(toml::Value::Table(table))
        }
    }
}

fn plugins_to_toml_table(config: &PluginsConfig) -> toml::Table {
    let mut plugins = toml::Table::new();
    for (id, entry) in &config.plugins {
        let mut entry_table = toml::Table::new();
        if let Some(enabled) = entry.enabled {
            entry_table.insert("enabled".to_owned(), toml::Value::Boolean(enabled));
        }
        if !entry.granted.is_empty() {
            let granted = entry.granted.iter().cloned().map(toml::Value::String);
            entry_table.insert("granted".to_owned(), toml::Value::Array(granted.collect()));
        }
        if let Some(override_builtin) = entry.override_builtin {
            entry_table.insert(
                "override_builtin".to_owned(),
                toml::Value::Boolean(override_builtin),
            );
        }
        let mut settings_table = toml::Table::new();
        for (key, value) in &entry.settings {
            if let Some(toml_value) = json_to_toml(value) {
                settings_table.insert(key.clone(), toml_value);
            }
        }
        if !settings_table.is_empty() {
            entry_table.insert("settings".to_owned(), toml::Value::Table(settings_table));
        }
        let columns_table = columns_to_toml_table(&entry.columns);
        if !columns_table.is_empty() {
            entry_table.insert("columns".to_owned(), toml::Value::Table(columns_table));
        }
        let sidebar_sections_table = sidebar_sections_to_toml_table(&entry.sidebar_sections);
        if !sidebar_sections_table.is_empty() {
            entry_table.insert(
                "sidebar_sections".to_owned(),
                toml::Value::Table(sidebar_sections_table),
            );
        }
        if !entry_table.is_empty() {
            plugins.insert(id.clone(), toml::Value::Table(entry_table));
        }
    }
    plugins
}

fn sidebar_sections_to_toml_table(sections: &BTreeMap<String, bool>) -> toml::Table {
    let mut table = toml::Table::new();
    for (section_id, &collapsed) in sections {
        table.insert(section_id.clone(), toml::Value::Boolean(collapsed));
    }
    table
}

fn columns_to_toml_table(columns: &BTreeMap<String, PluginColumnOverride>) -> toml::Table {
    let mut table = toml::Table::new();
    for (col_id, col_override) in columns {
        let mut col_table = toml::Table::new();
        if let Some(visible) = col_override.visible {
            col_table.insert("visible".to_owned(), toml::Value::Boolean(visible));
        }
        if let Some(width) = col_override.width {
            col_table.insert("width".to_owned(), toml::Value::Integer(i64::from(width)));
        }
        if let Some(ref after) = col_override.after {
            col_table.insert("after".to_owned(), toml::Value::String(after.clone()));
        }
        if !col_table.is_empty() {
            table.insert(col_id.clone(), toml::Value::Table(col_table));
        }
    }
    table
}

fn merged_plugins_toml_locked(
    path: &Path,
    config: &PluginsConfig,
) -> io::Result<(Vec<u8>, Option<fs::File>)> {
    let lock = lock_saves(path, PLUGINS_LOCK_WAIT)
        .inspect_err(|error| {
            tracing::debug!(%error, path = %path.display(), "saving plugins config unlocked");
        })
        .ok();
    // Anything other than a readable file is left for atomic_write_config to report.
    let mut root = if path.is_file() {
        match read_state_file(path)? {
            Some(contents) => toml::from_str::<toml::Table>(&contents)
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?,
            None => toml::Table::new(),
        }
    } else {
        toml::Table::new()
    };
    let plugins_table = plugins_to_toml_table(config);
    if plugins_table.is_empty() {
        root.remove("plugins");
    } else {
        root.insert("plugins".to_owned(), toml::Value::Table(plugins_table));
    }
    let contents = toml::to_string_pretty(&root).map_err(io::Error::other)?;
    Ok((contents.into_bytes(), lock))
}

/// Atomically persists `config` to `path`, preserving unknown top-level TOML keys and
/// following user-owned symlinks via [`crate::storage::atomic_write_config`].
pub fn save_plugins_config(path: &Path, config: &PluginsConfig) -> io::Result<()> {
    let (bytes, _lock) = merged_plugins_toml_locked(path, config)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    crate::storage::atomic_write_config(path, &bytes)?;
    writer::note(path, file_stamp(path));
    Ok(())
}

pub fn queue_save_plugins_config(
    path: PathBuf,
    config: PluginsConfig,
) -> impl Future<Output = io::Result<()>> + Send + 'static {
    let saved = writer::save_locked(
        path,
        Policy::Config,
        move |target| merged_plugins_toml_locked(target, &config),
        |_, _| {},
    );
    async move {
        match saved.await {
            Ok(Ok(_stamp)) => Ok(()),
            Ok(Err(error)) => {
                tracing::warn!(%error, "unable to save plugins configuration");
                Err(error)
            }
            Err(_) => Err(io::Error::from(rustix::io::Errno::CANCELED)),
        }
    }
}

#[cfg(test)]
mod tests;
