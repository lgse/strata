// SPDX-License-Identifier: MIT

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use serde::Deserialize;
use serde_json::Value;

use crate::{REPOSITORY, fixture::validate_relative_path};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PluginStep {
    pub(crate) plugin: PluginAction,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PluginAction {
    pub(crate) enable: Option<String>,
    pub(crate) add: Option<String>,
    pub(crate) disable: Option<String>,
    pub(crate) files: Option<BTreeMap<String, String>>,
    pub(crate) enabled: Option<bool>,
    /// What `plugins.toml` records the user as having allowed a plugin that `add` turns on. A
    /// user plugin runs only when this covers everything its manifest asks for.
    #[serde(default)]
    pub(crate) granted: Vec<String>,
    #[serde(default)]
    pub(crate) settings: BTreeMap<String, Value>,
}

struct Stored<'a> {
    enabled: Option<bool>,
    granted: &'a [String],
    settings: &'a BTreeMap<String, Value>,
}

pub(crate) struct PluginPaths<'a> {
    pub(crate) home: &'a Path,
    pub(crate) bundled_dst: &'a Path,
    pub(crate) bundled_src_root: &'a Path,
}

impl PluginStep {
    pub(crate) fn check(&self) -> Result<(), String> {
        self.plugin.check()
    }

    pub(crate) fn run(&self, home: &Path, bundled_dst: &Path) -> Result<(), String> {
        let bundled_src_root = Path::new(REPOSITORY).join("data/plugins");
        let paths = PluginPaths {
            home,
            bundled_dst,
            bundled_src_root: &bundled_src_root,
        };
        self.run_in(&paths)
    }

    pub(crate) fn run_in(&self, paths: &PluginPaths<'_>) -> Result<(), String> {
        self.check()?;
        let action = &self.plugin;
        if let Some(id) = &action.enable {
            return run_enable(id, &action.settings, paths);
        }
        if let Some(id) = &action.add {
            let files = action
                .files
                .as_ref()
                .ok_or_else(|| "plugin add requires non-empty files".to_owned())?;
            return run_add(id, files, action, paths.home);
        }
        if let Some(id) = &action.disable {
            let off = Stored {
                enabled: Some(false),
                granted: &[],
                settings: &BTreeMap::new(),
            };
            return update_plugins_toml(paths.home, id, &off);
        }
        Err("plugin takes exactly one of enable, add, or disable".to_owned())
    }
}

impl PluginAction {
    pub(crate) fn activates_plugins(&self) -> bool {
        self.enable.is_some() || self.add.is_some()
    }

    pub(crate) fn check(&self) -> Result<(), String> {
        let kinds = [&self.enable, &self.add, &self.disable]
            .into_iter()
            .filter(|field| field.is_some())
            .count();
        if kinds != 1 {
            return Err("plugin takes exactly one of enable, add, or disable".to_owned());
        }
        if let Some(id) = &self.enable {
            return self.check_enable(id);
        }
        if let Some(id) = &self.add {
            return self.check_add(id);
        }
        if let Some(id) = &self.disable {
            return self.check_disable(id);
        }
        Err("plugin takes exactly one of enable, add, or disable".to_owned())
    }

    fn check_enable(&self, id: &str) -> Result<(), String> {
        validate_plugin_id(id)?;
        if self.files.is_some() || self.enabled.is_some() || !self.granted.is_empty() {
            return Err("plugin enable does not take files, enabled, or granted".to_owned());
        }
        validate_settings(&self.settings)
    }

    fn check_add(&self, id: &str) -> Result<(), String> {
        validate_plugin_id(id)?;
        let Some(files) = &self.files else {
            return Err("plugin add requires non-empty files".to_owned());
        };
        if files.is_empty() {
            return Err("plugin add requires non-empty files".to_owned());
        }
        for path in files.keys() {
            validate_relative_path(path)?;
        }
        if !self.granted.is_empty() && self.enabled != Some(true) {
            return Err("plugin granted needs enabled true".to_owned());
        }
        validate_settings(&self.settings)
    }

    fn check_disable(&self, id: &str) -> Result<(), String> {
        validate_plugin_id(id)?;
        let empty = self.files.is_none() && self.enabled.is_none() && self.granted.is_empty();
        if !empty || !self.settings.is_empty() {
            return Err("plugin disable takes no files, enabled, granted, or settings".to_owned());
        }
        Ok(())
    }
}

pub(crate) fn run_setup(step: &Value, home: &Path, bundled_dst: &Path) -> Result<(), String> {
    let parsed: PluginStep = serde_json::from_value(step.clone())
        .map_err(|error| format!("invalid plugin step: {error}"))?;
    parsed.run(home, bundled_dst)
}

pub(crate) fn validate_plugin_id(id: &str) -> Result<(), String> {
    if id.is_empty()
        || id == "."
        || id.contains("..")
        || id.contains('/')
        || id.contains('\\')
        || id.contains('\0')
    {
        return Err(format!("invalid plugin id {id:?}"));
    }
    Ok(())
}

fn validate_settings(settings: &BTreeMap<String, Value>) -> Result<(), String> {
    for (key, value) in settings {
        if key.is_empty() {
            return Err("plugin setting key cannot be empty".to_owned());
        }
        json_to_toml(value).map_err(|error| format!("plugin setting {key:?}: {error}"))?;
    }
    Ok(())
}

fn run_enable(
    id: &str,
    settings: &BTreeMap<String, Value>,
    paths: &PluginPaths<'_>,
) -> Result<(), String> {
    let source = paths.bundled_src_root.join(id);
    let meta = fs::symlink_metadata(&source).map_err(|error| {
        format!(
            "bundled plugin {id:?} not found at {}: {error}",
            source.display()
        )
    })?;
    if !meta.file_type().is_dir() {
        return Err(format!(
            "bundled plugin {id:?} at {} is not a directory",
            source.display()
        ));
    }
    fs::create_dir_all(paths.bundled_dst)
        .map_err(|error| format!("cannot create {}: {error}", paths.bundled_dst.display()))?;
    let destination = paths.bundled_dst.join(id);
    if destination.exists() {
        fs::remove_dir_all(&destination)
            .map_err(|error| format!("cannot replace {}: {error}", destination.display()))?;
    }
    copy_dir_recursive(&source, &destination)?;
    let stored = Stored {
        enabled: Some(true),
        granted: &[],
        settings,
    };
    update_plugins_toml(paths.home, id, &stored)
}

fn run_add(
    id: &str,
    files: &BTreeMap<String, String>,
    action: &PluginAction,
    home: &Path,
) -> Result<(), String> {
    let plugin_dir = home.join("config/strata/plugins").join(id);
    fs::create_dir_all(&plugin_dir)
        .map_err(|error| format!("cannot create {}: {error}", plugin_dir.display()))?;
    for (rel_path, contents) in files {
        let target = plugin_dir.join(rel_path);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| format!("cannot create {}: {error}", parent.display()))?;
        }
        fs::write(&target, contents)
            .map_err(|error| format!("cannot write {}: {error}", target.display()))?;
    }
    if action.enabled.is_none() && action.settings.is_empty() {
        return Ok(());
    }
    let stored = Stored {
        enabled: action.enabled,
        granted: &action.granted,
        settings: &action.settings,
    };
    update_plugins_toml(home, id, &stored)
}

fn copy_dir_recursive(source: &Path, destination: &Path) -> Result<(), String> {
    fs::create_dir_all(destination)
        .map_err(|error| format!("cannot create {}: {error}", destination.display()))?;
    let mut entries: Vec<PathBuf> = fs::read_dir(source)
        .map_err(|error| format!("cannot read {}: {error}", source.display()))?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("cannot read {}: {error}", source.display()))?;
    entries.sort();
    for entry_path in entries {
        copy_entry(&entry_path, destination)?;
    }
    Ok(())
}

fn copy_entry(entry_path: &Path, destination: &Path) -> Result<(), String> {
    let file_type = fs::symlink_metadata(entry_path)
        .map_err(|error| format!("cannot stat {}: {error}", entry_path.display()))?
        .file_type();
    if file_type.is_symlink() {
        return Err(format!(
            "bundled plugin contains symlink {}",
            entry_path.display()
        ));
    }
    let Some(name) = entry_path.file_name() else {
        return Ok(());
    };
    let target = destination.join(name);
    if file_type.is_dir() {
        return copy_dir_recursive(entry_path, &target);
    }
    if file_type.is_file() {
        fs::copy(entry_path, &target).map_err(|error| {
            format!(
                "cannot copy {} to {}: {error}",
                entry_path.display(),
                target.display()
            )
        })?;
    }
    Ok(())
}

fn plugins_toml_path(home: &Path) -> PathBuf {
    home.join("config/strata/plugins.toml")
}

fn read_plugins_table(path: &Path) -> Result<toml::Table, String> {
    if !path.is_file() {
        return Ok(toml::Table::new());
    }
    let text = fs::read_to_string(path)
        .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    toml::from_str(&text).map_err(|error| format!("cannot parse {}: {error}", path.display()))
}

fn update_plugins_toml(home: &Path, id: &str, stored: &Stored<'_>) -> Result<(), String> {
    let path = plugins_toml_path(home);
    let mut root = read_plugins_table(&path)?;
    let plugins = ensure_table(&mut root, "plugins")?;
    let entry = ensure_table(plugins, id)?;
    if let Some(flag) = stored.enabled {
        entry.insert("enabled".to_owned(), toml::Value::Boolean(flag));
        entry.remove("granted");
        if flag && !stored.granted.is_empty() {
            let granted = stored.granted.iter().cloned().map(toml::Value::String);
            entry.insert("granted".to_owned(), toml::Value::Array(granted.collect()));
        }
    }
    if !stored.settings.is_empty() {
        let settings_table = ensure_table(entry, "settings")?;
        for (key, value) in stored.settings {
            let converted =
                json_to_toml(value).map_err(|error| format!("plugin setting {key:?}: {error}"))?;
            settings_table.insert(key.clone(), converted);
        }
    }
    let rendered = toml::to_string_pretty(&root)
        .map_err(|error| format!("cannot serialize {}: {error}", path.display()))?;
    write_atomic(&path, rendered.as_bytes())
}

fn ensure_table<'a>(table: &'a mut toml::Table, key: &str) -> Result<&'a mut toml::Table, String> {
    let value = table
        .entry(key.to_owned())
        .or_insert_with(|| toml::Value::Table(toml::Table::new()));
    value
        .as_table_mut()
        .ok_or_else(|| format!("plugins.toml entry {key:?} is not a table"))
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("cannot create {}: {error}", parent.display()))?;
    }
    let temp = path.with_extension("toml.tmp");
    fs::write(&temp, bytes).map_err(|error| format!("cannot write {}: {error}", temp.display()))?;
    fs::rename(&temp, path).map_err(|error| {
        format!(
            "cannot replace {} with {}: {error}",
            path.display(),
            temp.display()
        )
    })
}

fn json_to_toml(value: &Value) -> Result<toml::Value, String> {
    match value {
        Value::Null => Err("TOML cannot represent null".to_owned()),
        Value::Bool(flag) => Ok(toml::Value::Boolean(*flag)),
        Value::Number(number) => number_to_toml(number),
        Value::String(text) => Ok(toml::Value::String(text.clone())),
        Value::Array(items) => items
            .iter()
            .map(json_to_toml)
            .collect::<Result<Vec<_>, _>>()
            .map(toml::Value::Array),
        Value::Object(entries) => {
            let mut table = toml::Table::new();
            for (key, child) in entries {
                table.insert(key.clone(), json_to_toml(child)?);
            }
            Ok(toml::Value::Table(table))
        }
    }
}

fn number_to_toml(number: &serde_json::Number) -> Result<toml::Value, String> {
    if let Some(integer) = number.as_i64() {
        return Ok(toml::Value::Integer(integer));
    }
    if let Some(unsigned) = number.as_u64() {
        return i64::try_from(unsigned)
            .map(toml::Value::Integer)
            .or_else(|_| {
                number
                    .as_f64()
                    .filter(|float| float.is_finite())
                    .map(toml::Value::Float)
                    .ok_or_else(|| format!("number {number} is out of TOML range"))
            });
    }
    number
        .as_f64()
        .filter(|float| float.is_finite())
        .map(toml::Value::Float)
        .ok_or_else(|| format!("number {number} is not finite"))
}
