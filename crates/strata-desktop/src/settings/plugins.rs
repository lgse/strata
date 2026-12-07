// SPDX-License-Identifier: MIT

//! Persistence and discovery paths for Luau plugins (`plugins.toml`).

use std::{
    collections::BTreeMap,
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

const PLUGINS_DIR_NAME: &str = "plugins";
const PLUGINS_CONFIG_FILE: &str = "plugins.toml";
const BUNDLED_PLUGINS_ENV: &str = "STRATA_BUNDLED_PLUGINS_DIR";
const DEFAULT_XDG_DATA_DIRS: &str = "/usr/local/share:/usr/share";
const PLUGINS_LOCK_WAIT: Duration = Duration::from_millis(500);
const MAX_EXE_ANCESTORS: usize = 4;

/// Per-plugin persisted user overrides stored under `[plugins.<id>]` in `plugins.toml`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PluginStoredConfig {
    /// Explicit enable override; `None` follows source default (`false` for bundled, `true` for user).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    /// Explicit preview precedence override; `None` follows the plugin manifest default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub override_builtin: Option<bool>,
    /// User setting overrides merged on top of the plugin manifest's `[defaults]`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub settings: BTreeMap<String, serde_json::Value>,
}

impl PluginStoredConfig {
    pub fn is_empty(&self) -> bool {
        self.enabled.is_none() && self.override_builtin.is_none() && self.settings.is_empty()
    }
}

/// Root document persisted in `$XDG_CONFIG_HOME/strata/plugins.toml`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PluginsConfig {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub plugins: BTreeMap<String, PluginStoredConfig>,
}

impl PluginsConfig {
    /// Returns whether plugin `id` is effectively enabled.
    ///
    /// When no explicit choice is stored, bundled plugins default to disabled (`false`)
    /// and user-installed plugins default to enabled (`true`).
    pub fn effective_enabled(&self, id: &str, is_bundled: bool) -> bool {
        self.plugins
            .get(id)
            .and_then(|entry| entry.enabled)
            .unwrap_or(!is_bundled)
    }

    /// Returns whether plugin `id` overrides built-in previews, falling back to `manifest_default`.
    pub fn effective_override_builtin(&self, id: &str, manifest_default: bool) -> bool {
        self.plugins
            .get(id)
            .and_then(|entry| entry.override_builtin)
            .unwrap_or(manifest_default)
    }

    pub fn set_enabled(&mut self, id: &str, enabled: bool) {
        self.plugins.entry(id.to_owned()).or_default().enabled = Some(enabled);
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

    /// Merges saved setting overrides on top of `defaults` for plugin `id`.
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

/// Path to the plugin configuration file (`$XDG_CONFIG_HOME/strata/plugins.toml`).
pub fn plugins_config_path() -> PathBuf {
    config_root().join(PLUGINS_CONFIG_FILE)
}

/// Candidate directories searched for bundled first-party plugins in priority order.
///
/// Checks `STRATA_BUNDLED_PLUGINS_DIR`, relative `data/plugins` beside the executable or
/// workspace root (when present), and `$XDG_DATA_DIRS/strata/plugins`.
pub fn bundled_plugins_dirs() -> Vec<PathBuf> {
    bundled_plugins_dirs_from(
        std::env::var_os(BUNDLED_PLUGINS_ENV),
        std::env::current_exe().ok(),
        std::env::var_os("XDG_DATA_DIRS"),
    )
}

fn push_unique(dirs: &mut Vec<PathBuf>, candidate: PathBuf) {
    if !candidate.as_os_str().is_empty() && !dirs.contains(&candidate) {
        dirs.push(candidate);
    }
}

fn push_exe_relative_bundled_dirs(dirs: &mut Vec<PathBuf>, exe_path: &Path) {
    let Some(exe_dir) = exe_path.parent() else {
        return;
    };
    let installed_share = exe_dir.join("../share/strata/plugins");
    if installed_share.is_dir() {
        push_unique(
            dirs,
            installed_share.canonicalize().unwrap_or(installed_share),
        );
    }
    for ancestor in exe_dir.ancestors().take(MAX_EXE_ANCESTORS) {
        let candidate = ancestor.join("data").join(PLUGINS_DIR_NAME);
        if candidate.is_dir() {
            push_unique(dirs, candidate.canonicalize().unwrap_or(candidate));
        }
    }
}

fn bundled_plugins_dirs_from(
    env_override: Option<OsString>,
    exe_path: Option<PathBuf>,
    xdg_data_dirs: Option<OsString>,
) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(override_dirs) = env_override.filter(|value| !value.is_empty()) {
        for dir in std::env::split_paths(&override_dirs) {
            push_unique(&mut dirs, dir);
        }
    }
    if let Some(exe) = exe_path {
        push_exe_relative_bundled_dirs(&mut dirs, &exe);
    }
    let data_dirs = xdg_data_dirs
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| OsString::from(DEFAULT_XDG_DATA_DIRS));
    for dir in std::env::split_paths(&data_dirs) {
        if !dir.as_os_str().is_empty() {
            push_unique(&mut dirs, dir.join("strata").join(PLUGINS_DIR_NAME));
        }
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

/// Parses TOML text into [`PluginsConfig`], salvaging valid plugin entries.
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
    PluginStoredConfig {
        enabled,
        override_builtin,
        settings,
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
        if !entry_table.is_empty() {
            plugins.insert(id.clone(), toml::Value::Table(entry_table));
        }
    }
    plugins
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

/// Queues a symlink-safe atomic save of `config` on Strata's background settings writer.
pub fn queue_save_plugins_config(
    path: PathBuf,
    config: PluginsConfig,
) -> impl Future<Output = io::Result<()>> + Send + 'static {
    let target = path.clone();
    let saved = writer::save_locked(path, Policy::Config, move || {
        merged_plugins_toml_locked(&target, &config)
    });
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
