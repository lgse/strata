// SPDX-License-Identifier: MIT

//! Checks a plugin directory: what `strata --check-plugin` reports.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::Arc,
};

use mlua::{Lua, LuaOptions, StdLib};
use strata_plugin_ir::PluginSource;

use super::{
    PluginManager, load_manifest_file,
    sandbox::{read_confined_entry, text_chunk},
};
use crate::{host_bridge::NoopHostBridge, locales};

const MANIFEST: &str = "manifest.toml";
const MODULE_SUFFIX: &str = ".luau";
/// Luau definition files declare types for editors; they are not modules and do not compile.
const DEFINITION_SUFFIX: &str = ".d.luau";

/// Every problem that would stop the plugin in `dir` from loading before its code runs: an
/// invalid `manifest.toml`, an entry script that is missing or escapes the directory, and an
/// entry script or Luau module that does not compile; and every translation file it would ignore.
/// Empty when there is none. No plugin code is run, so errors that only running it shows are left
/// to [`check_plugin_load`].
///
/// The directory may come from an untrusted pull request, and a manifest error quotes the
/// manifest. So a manifest linked from outside the directory is a problem here, although the
/// plugin loader follows the link.
#[must_use]
pub fn check_plugin_dir(dir: &Path) -> Vec<String> {
    if !dir.is_dir() {
        return vec!["not a directory".to_owned()];
    }
    let root = match std::fs::canonicalize(dir) {
        Ok(root) => root,
        Err(error) => return vec![error.to_string()],
    };
    let manifest = match std::fs::canonicalize(root.join(MANIFEST)) {
        Ok(path) if !path.starts_with(&root) => {
            return vec![format!("{MANIFEST} escapes plugin directory")];
        }
        Ok(path) if path.is_file() => path,
        _ => return vec![format!("{MANIFEST} is missing")],
    };
    let mut problems = Vec::new();
    let mut scripts = modules(&root);
    match load_manifest_file(&manifest) {
        Ok(manifest) => match read_confined_entry(dir, &manifest.entry) {
            // The entry may have any name, so the search for modules can miss it.
            Ok(_) => scripts.extend(std::fs::canonicalize(root.join(&manifest.entry))),
            Err(failure) => problems.push(failure.into_luau_error(&manifest.id).to_string()),
        },
        Err(error) => problems.push(error.to_string().trim_end().to_owned()),
    }
    problems.extend(compile(&root, &scripts));
    problems.extend(locales::problems(&root));
    problems
}

/// [`check_plugin_dir`], and when it finds nothing, the problem that stops the plugin's code from
/// loading, if there is one: an error it raises, a module it requires that is missing or outside
/// the directory, or a script that takes too long or too much memory.
///
/// The code runs in the sandbox and limits Strata loads it with, but with no host behind it, so
/// it cannot read files, start programs or reach anything else; such a call fails.
#[must_use]
pub fn check_plugin_load(dir: &Path) -> Vec<String> {
    let problems = check_plugin_dir(dir);
    if !problems.is_empty() {
        return problems;
    }
    PluginManager::new(Arc::new(NoopHostBridge))
        .load_plugin_dir(dir, PluginSource::User, true, serde_json::Map::new())
        .err()
        .map(|error| error.to_string().trim_end().to_owned())
        .into_iter()
        .collect()
}

/// Compiles `scripts` without running them, as the plugin VM loads them: as source text, never
/// bytecode.
fn compile(root: &Path, scripts: &BTreeSet<PathBuf>) -> Vec<String> {
    let lua = match Lua::new_with(StdLib::ALL_SAFE, LuaOptions::default()) {
        Ok(lua) => lua,
        Err(error) => return vec![format!("could not start Luau: {error}")],
    };
    let mut problems = Vec::new();
    for path in scripts {
        let name = path
            .strip_prefix(root)
            .unwrap_or(path)
            .display()
            .to_string();
        let compiled = std::fs::read_to_string(path)
            .map_err(|error| error.to_string())
            .and_then(|source| {
                text_chunk(&lua, &source, &format!("@{name}"))
                    .into_function()
                    .map(drop)
                    .map_err(|error| error.to_string())
            });
        if let Err(error) = compiled {
            problems.push(format!("{name}: {error}"));
        }
    }
    problems
}

/// The `.luau` regular files under `dir`, skipping hidden directories, symlinks and definition
/// files.
fn modules(dir: &Path) -> BTreeSet<PathBuf> {
    let mut found = BTreeSet::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(directory) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&directory) else {
            continue;
        };
        for entry in entries.filter_map(Result::ok) {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if kind.is_dir() && !name.starts_with('.') {
                pending.push(entry.path());
            } else if kind.is_file()
                && name.ends_with(MODULE_SUFFIX)
                && !name.ends_with(DEFINITION_SUFFIX)
            {
                found.insert(entry.path());
            }
        }
    }
    found
}

#[cfg(test)]
mod tests;
