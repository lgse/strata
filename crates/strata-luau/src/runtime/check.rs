// SPDX-License-Identifier: MIT

//! Checks a plugin directory without running it: what `strata --check-plugin` reports.

use std::path::{Path, PathBuf};

use mlua::{Lua, LuaOptions, StdLib};

use super::{
    load_manifest_file,
    sandbox::{read_confined_entry, text_chunk},
};

const MANIFEST: &str = "manifest.toml";
const MODULE_EXTENSION: &str = "luau";

/// Every problem that would stop the plugin in `dir` from loading before its code runs: an
/// invalid `manifest.toml`, an entry script that is missing or escapes the directory, and Luau
/// modules that do not compile. Empty when the plugin would load. No plugin code is run.
#[must_use]
pub fn check_plugin_dir(dir: &Path) -> Vec<String> {
    if !dir.is_dir() {
        return vec!["not a directory".to_owned()];
    }
    if !dir.join(MANIFEST).is_file() {
        return vec![format!("{MANIFEST} is missing")];
    }
    let mut problems = Vec::new();
    match load_manifest_file(&dir.join(MANIFEST)) {
        Ok(manifest) => {
            if let Err(failure) = read_confined_entry(dir, &manifest.entry) {
                problems.push(failure.into_luau_error(&manifest.id).to_string());
            }
        }
        Err(error) => problems.push(error.to_string()),
    }
    problems.extend(compile_modules(dir));
    problems
}

/// Compiles, without running, every `.luau` file under `dir`, as the plugin VM loads them: as
/// source text, never bytecode.
fn compile_modules(dir: &Path) -> Vec<String> {
    let lua = match Lua::new_with(StdLib::ALL_SAFE, LuaOptions::default()) {
        Ok(lua) => lua,
        Err(error) => return vec![format!("could not start Luau: {error}")],
    };
    let mut problems = Vec::new();
    for path in modules(dir) {
        let name = path
            .strip_prefix(dir)
            .unwrap_or(&path)
            .display()
            .to_string();
        let compiled = std::fs::read_to_string(&path)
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

/// The `.luau` regular files under `dir`, sorted, skipping hidden directories and symlinks.
fn modules(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(directory) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&directory) else {
            continue;
        };
        for entry in entries.filter_map(Result::ok) {
            let path = entry.path();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let hidden = entry.file_name().to_string_lossy().starts_with('.');
            if kind.is_dir() && !hidden {
                pending.push(path);
            } else if kind.is_file()
                && path
                    .extension()
                    .is_some_and(|extension| extension == MODULE_EXTENSION)
            {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

#[cfg(test)]
mod tests;
