// SPDX-License-Identifier: MIT

use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use mlua::{ChunkMode, Function, Lua, LuaOptions, MultiValue, StdLib, Table, Value};
use strata_plugin_ir::PluginManifest;

use crate::api::{ApiContext, register_strata_module};
use crate::error::LuauError;
use crate::runtime::budget::{AbortReason, InterruptBudget, InterruptGuard};
use crate::view_parse::register_ui_module;

pub(crate) const MODULE_KEY: &str = "__strata_plugin_module";
pub(crate) const SESSION_STATE_KEY: &str = "__strata_plugin_session_state";
const LOADED_MODULES_KEY: &str = "__strata_plugin_loaded_modules";
const MAX_PRINT_BYTES: usize = 16 * 1024;

#[derive(Debug)]
pub(crate) enum VmFailure {
    Cancelled,
    TimedOut { budget_ms: u64 },
    MemoryLimit { message: String },
    Runtime { message: String, traceback: String },
}

impl VmFailure {
    pub(crate) fn into_luau_error(self, plugin_id: &str) -> LuauError {
        match self {
            Self::Cancelled => LuauError::Cancelled {
                plugin_id: plugin_id.to_owned(),
            },
            Self::TimedOut { budget_ms } => LuauError::InterruptTimeout {
                plugin_id: plugin_id.to_owned(),
                budget_ms,
            },
            Self::MemoryLimit { message } => LuauError::MemoryLimit {
                plugin_id: plugin_id.to_owned(),
                message,
            },
            Self::Runtime { message, traceback } => LuauError::Runtime {
                plugin_id: plugin_id.to_owned(),
                message,
                traceback,
            },
        }
    }

    pub(crate) fn health_details(&self) -> (String, String) {
        match self {
            Self::Cancelled => ("execution cancelled".to_owned(), String::new()),
            Self::TimedOut { budget_ms } => (
                format!("exceeded interrupt budget ({budget_ms}ms)"),
                String::new(),
            ),
            Self::MemoryLimit { message } => {
                (format!("memory limit exceeded: {message}"), String::new())
            }
            Self::Runtime { message, traceback } => (message.clone(), traceback.clone()),
        }
    }
}

pub(crate) fn classify_lua_error(
    err: &mlua::Error,
    abort: AbortReason,
    budget: Duration,
) -> VmFailure {
    match abort {
        AbortReason::Cancelled => return VmFailure::Cancelled,
        AbortReason::TimedOut => {
            return VmFailure::TimedOut {
                budget_ms: budget.as_millis() as u64,
            };
        }
        AbortReason::None => {}
    }
    match err {
        mlua::Error::MemoryError(msg) => VmFailure::MemoryLimit {
            message: msg.clone(),
        },
        mlua::Error::CallbackError { traceback, cause } => {
            if let mlua::Error::MemoryError(msg) = cause.as_ref() {
                VmFailure::MemoryLimit {
                    message: msg.clone(),
                }
            } else {
                VmFailure::Runtime {
                    message: cause.to_string(),
                    traceback: traceback.clone(),
                }
            }
        }
        other => VmFailure::Runtime {
            message: other.to_string(),
            traceback: String::new(),
        },
    }
}

pub(crate) fn spawn_plugin_vm(
    manifest: &PluginManifest,
    dir: &Path,
    api_ctx: ApiContext,
    memory_limit: usize,
    load_budget: Duration,
    interrupt_budget: &Arc<InterruptBudget>,
) -> Result<Lua, VmFailure> {
    let lua = Lua::new_with(StdLib::ALL_SAFE, LuaOptions::default())
        .map_err(|e| classify_lua_error(&e, AbortReason::None, load_budget))?;
    lua.set_memory_limit(memory_limit)
        .map_err(|e| classify_lua_error(&e, AbortReason::None, load_budget))?;

    let ui_table = register_ui_module(&lua)
        .map_err(|e| classify_lua_error(&e, AbortReason::None, load_budget))?;
    let strata_table = register_strata_module(&lua, api_ctx)
        .map_err(|e| classify_lua_error(&e, AbortReason::None, load_budget))?;
    let require_fn = register_sandboxed_require(&lua, dir)
        .map_err(|e| classify_lua_error(&e, AbortReason::None, load_budget))?;

    let globals = lua.globals();
    for blocked in ["debug", "io", "package", "dofile", "loadfile"] {
        globals
            .set(blocked, Value::Nil)
            .map_err(|e| classify_lua_error(&e, AbortReason::None, load_budget))?;
    }
    wrap_protected_calls(&lua, &globals, interrupt_budget)
        .map_err(|e| classify_lua_error(&e, AbortReason::None, load_budget))?;
    let print = logged_print(&lua, &globals, &manifest.id)
        .map_err(|e| classify_lua_error(&e, AbortReason::None, load_budget))?;
    globals
        .set("print", print)
        .map_err(|e| classify_lua_error(&e, AbortReason::None, load_budget))?;
    globals
        .set("ui", ui_table)
        .map_err(|e| classify_lua_error(&e, AbortReason::None, load_budget))?;
    globals
        .set("strata", strata_table)
        .map_err(|e| classify_lua_error(&e, AbortReason::None, load_budget))?;
    globals
        .set("require", require_fn)
        .map_err(|e| classify_lua_error(&e, AbortReason::None, load_budget))?;

    lua.sandbox(true)
        .map_err(|e| classify_lua_error(&e, AbortReason::None, load_budget))?;

    let script = read_confined_entry(dir, &manifest.entry)?;
    let chunk_name = format!("@{}/{}", manifest.id, manifest.entry);

    let guard = InterruptGuard::new(&lua, interrupt_budget, load_budget, None);
    let module_val: Value = text_chunk(&lua, &script, &chunk_name)
        .eval()
        .map_err(|e| classify_lua_error(&e, guard.abort_reason(), load_budget))?;
    if guard.abort_reason() != AbortReason::None {
        return Err(classify_lua_error(
            &mlua::Error::RuntimeError("aborted".to_owned()),
            guard.abort_reason(),
            load_budget,
        ));
    }
    drop(guard);

    let Value::Table(module) = module_val else {
        return Err(VmFailure::Runtime {
            message: format!(
                "plugin entry '{}' must return a module table, got {}",
                manifest.entry,
                module_val.type_name()
            ),
            traceback: String::new(),
        });
    };

    lua.set_named_registry_value(MODULE_KEY, module)
        .map_err(|e| classify_lua_error(&e, AbortReason::None, load_budget))?;
    Ok(lua)
}

/// Plugin code loads as source only. Left to detect the mode, mlua hands a chunk that starts with
/// a control byte to the VM as bytecode, which Luau runs without verifying.
pub(super) fn text_chunk<'a>(lua: &Lua, source: &'a str, name: &str) -> mlua::Chunk<'a> {
    lua.load(source).set_name(name).set_mode(ChunkMode::Text)
}

/// Luau's own `print` writes to standard output, which is Strata's: `strata --check-plugin
/// --load` reports there. A plugin's `print` is logged like `strata.log.info`, cut to
/// [`MAX_PRINT_BYTES`] since the line is built outside the VM's memory limit.
fn logged_print(lua: &Lua, globals: &Table, plugin_id: &str) -> mlua::Result<Function> {
    let tostring: Function = globals.get("tostring")?;
    let plugin_id = plugin_id.to_owned();
    lua.create_function(move |_, values: MultiValue| {
        let mut line = Vec::new();
        for (index, value) in values.into_iter().enumerate() {
            if index > 0 {
                line.push(b'\t');
            }
            let text = tostring.call::<mlua::String>(value)?;
            let text = text.as_bytes();
            let room = MAX_PRINT_BYTES.saturating_sub(line.len());
            line.extend_from_slice(&text[..text.len().min(room)]);
        }
        tracing::info!(plugin_id = %plugin_id, "{}", String::from_utf8_lossy(&line));
        Ok(())
    })
}

/// Wraps `pcall` and `xpcall` so interrupt timeout and cancellation errors cannot be trapped
/// or swallowed by plugin scripts.
fn wrap_protected_calls(
    lua: &Lua,
    globals: &Table,
    budget: &Arc<InterruptBudget>,
) -> mlua::Result<()> {
    if let Ok(orig_pcall) = globals.get::<Function>("pcall") {
        let budget_cb = Arc::clone(budget);
        globals.set(
            "pcall",
            lua.create_function(move |_, args: MultiValue| {
                if let Some(err) = budget_cb.abort_error() {
                    return Err(err);
                }
                let res: MultiValue = orig_pcall.call(args)?;
                if let Some(err) = budget_cb.abort_error() {
                    return Err(err);
                }
                Ok(res)
            })?,
        )?;
    }

    if let Ok(orig_xpcall) = globals.get::<Function>("xpcall") {
        let budget_cb = Arc::clone(budget);
        globals.set(
            "xpcall",
            lua.create_function(move |lua, args: MultiValue| {
                if let Some(err) = budget_cb.abort_error() {
                    return Err(err);
                }
                let mut items: Vec<Value> = args.into_vec();
                if items.len() >= 2
                    && let Value::Function(err_fn) = items[1].clone()
                {
                    let inner_budget = Arc::clone(&budget_cb);
                    let guarded_handler = lua.create_function(move |_, h_args: MultiValue| {
                        if let Some(err) = inner_budget.abort_error() {
                            return Err(err);
                        }
                        err_fn.call::<MultiValue>(h_args)
                    })?;
                    items[1] = Value::Function(guarded_handler);
                }
                let res: MultiValue = orig_xpcall.call(MultiValue::from_vec(items))?;
                if let Some(err) = budget_cb.abort_error() {
                    return Err(err);
                }
                Ok(res)
            })?,
        )?;
    }

    Ok(())
}

pub(super) fn read_confined_entry(dir: &Path, entry: &str) -> Result<String, VmFailure> {
    let canonical_root = std::fs::canonicalize(dir).map_err(|e| VmFailure::Runtime {
        message: format!("failed to canonicalize plugin dir {}: {e}", dir.display()),
        traceback: String::new(),
    })?;
    let entry_path = dir.join(entry);
    let canonical_entry = std::fs::canonicalize(&entry_path).map_err(|e| VmFailure::Runtime {
        message: format!("failed to resolve entry {}: {e}", entry_path.display()),
        traceback: String::new(),
    })?;
    if !canonical_entry.starts_with(&canonical_root) {
        return Err(VmFailure::Runtime {
            message: format!("manifest entry '{entry}' escapes plugin directory"),
            traceback: String::new(),
        });
    }
    std::fs::read_to_string(&canonical_entry).map_err(|e| VmFailure::Runtime {
        message: format!("failed to read {}: {e}", canonical_entry.display()),
        traceback: String::new(),
    })
}

fn register_sandboxed_require(lua: &Lua, plugin_root: &Path) -> mlua::Result<Function> {
    lua.set_named_registry_value(LOADED_MODULES_KEY, lua.create_table()?)?;
    let canonical_root = std::fs::canonicalize(plugin_root).map_err(|e| {
        mlua::Error::RuntimeError(format!(
            "failed to canonicalize plugin root {}: {e}",
            plugin_root.display()
        ))
    })?;

    lua.create_function(move |lua, module_name: String| {
        let resolved = resolve_sandboxed_module_path(&canonical_root, &module_name)?;
        let cache_key = resolved.to_string_lossy().into_owned();

        let loaded: Table = lua.named_registry_value(LOADED_MODULES_KEY)?;
        if let Ok(cached) = loaded.get::<Value>(cache_key.as_str())
            && !matches!(cached, Value::Nil)
        {
            return Ok(cached);
        }

        let source = std::fs::read_to_string(&resolved).map_err(|e| {
            mlua::Error::RuntimeError(format!("require('{module_name}') failed to read file: {e}"))
        })?;

        // Sentinel breaks circular require recursion.
        loaded.set(cache_key.as_str(), Value::Boolean(true))?;
        let chunk_name = format!("@{module_name}.luau");
        let eval_res: mlua::Result<MultiValue> = text_chunk(lua, &source, &chunk_name).eval();
        match eval_res {
            Ok(results) => {
                let export = results.into_iter().next().unwrap_or(Value::Boolean(true));
                loaded.set(cache_key.as_str(), export.clone())?;
                Ok(export)
            }
            Err(err) => {
                let _ = loaded.set(cache_key.as_str(), Value::Nil);
                Err(err)
            }
        }
    })
}

fn resolve_sandboxed_module_path(
    canonical_root: &Path,
    module_name: &str,
) -> mlua::Result<PathBuf> {
    let trimmed = module_name.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return Err(mlua::Error::RuntimeError(
            "require() module name must be non-empty".to_owned(),
        ));
    }
    let without_prefix = trimmed.strip_prefix("./").unwrap_or(trimmed);
    let normalized = without_prefix
        .strip_suffix(".luau")
        .unwrap_or(without_prefix);
    if normalized.is_empty()
        || normalized.starts_with('/')
        || normalized.starts_with('\\')
        || normalized.contains("..")
        || normalized.contains('\\')
    {
        return Err(mlua::Error::RuntimeError(format!(
            "require('{module_name}') denied: path must stay within the plugin directory"
        )));
    }

    let rel_str = if normalized.contains('/') {
        normalized.to_owned()
    } else {
        normalized.replace('.', "/")
    };
    let rel_path = Path::new(&rel_str);
    for comp in rel_path.components() {
        if !matches!(comp, Component::Normal(_)) {
            return Err(mlua::Error::RuntimeError(format!(
                "require('{module_name}') denied: invalid path component"
            )));
        }
    }

    let candidates = [
        canonical_root.join(format!("{rel_str}.luau")),
        canonical_root.join(&rel_str).join("init.luau"),
    ];
    for candidate in candidates {
        if candidate.is_file() {
            let canonical = std::fs::canonicalize(&candidate).map_err(|e| {
                mlua::Error::RuntimeError(format!("require('{module_name}') failed: {e}"))
            })?;
            if !canonical.starts_with(canonical_root) {
                return Err(mlua::Error::RuntimeError(format!(
                    "require('{module_name}') denied: symlink escapes plugin directory"
                )));
            }
            return Ok(canonical);
        }
    }

    Err(mlua::Error::RuntimeError(format!(
        "require('{module_name}'): module not found inside plugin directory"
    )))
}
