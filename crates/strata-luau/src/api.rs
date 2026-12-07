// SPDX-License-Identifier: MIT

//! Registers the `strata` global Luau API (`log`, `config`, `theme`, scoped `file`,
//! and capability-gated `clipboard`, `fs`, `process`, `timer`).

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use mlua::{Lua, LuaSerdeExt, SerializeOptions, Table, Value};
use serde::Serialize;
use strata_plugin_ir::{CURRENT_PLUGIN_API_VERSION, Capability, PreviewFileInfo};

use crate::error::HostError;
use crate::host_bridge::{PluginHostBridge, ProcessRunRequest};
use crate::runtime::InterruptBudget;

const DEFAULT_TEXT_LIMIT: usize = 1024 * 1024;
const HARD_BYTE_LIMIT: usize = 4 * 1024 * 1024;
const DEFAULT_READ_BYTES: usize = 65_536;
const DEFAULT_MAX_LINES: usize = 1_000;

/// Shared context captured by `strata.*` Luau closures inside a single plugin VM.
#[derive(Clone)]
pub(crate) struct ApiContext {
    pub plugin_id: Arc<str>,
    pub capabilities: Arc<HashSet<Capability>>,
    pub config: Arc<Mutex<serde_json::Map<String, serde_json::Value>>>,
    pub active_file: Arc<Mutex<Option<PreviewFileInfo>>>,
    pub host: Arc<dyn PluginHostBridge>,
    pub interrupt_budget: Arc<InterruptBudget>,
}

impl ApiContext {
    fn with_host_io<T>(&self, f: impl FnOnce() -> T) -> T {
        let _pause = self.interrupt_budget.pause();
        f()
    }

    fn require_cap(&self, cap: Capability, api: &str) -> mlua::Result<()> {
        if self.capabilities.contains(&cap) {
            Ok(())
        } else {
            Err(mlua::Error::RuntimeError(format!(
                "capability denied: plugin '{}' is missing required capability '{}' for {api}",
                self.plugin_id,
                cap.as_str()
            )))
        }
    }

    fn current_file(&self) -> mlua::Result<PreviewFileInfo> {
        let guard = self
            .active_file
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.clone().ok_or_else(|| {
            mlua::Error::RuntimeError(
                "strata.file is only available during an active preview".to_owned(),
            )
        })
    }
}

/// Serializes a Rust value into a Luau [`Value`], mapping `None` and unit/`null` to Luau `nil`
/// rather than the truthy `Value::NULL` light-userdata sentinel.
pub fn to_lua_value<T: Serialize + ?Sized>(lua: &Lua, value: &T) -> mlua::Result<Value> {
    let opts = SerializeOptions::new()
        .serialize_none_to_null(false)
        .serialize_unit_to_null(false);
    lua.to_value_with(value, opts)
}

/// Merges manifest `defaults` under user configuration `overrides`.
#[must_use]
pub fn merge_config(
    defaults: &serde_json::Map<String, serde_json::Value>,
    overrides: &serde_json::Map<String, serde_json::Value>,
) -> serde_json::Map<String, serde_json::Value> {
    let mut merged = defaults.clone();
    for (k, v) in overrides {
        merged.insert(k.clone(), v.clone());
    }
    merged
}

/// Registers the `strata` global table on `lua`.
pub(crate) fn register_strata_module(lua: &Lua, ctx: ApiContext) -> mlua::Result<Table> {
    let strata = lua.create_table()?;
    strata.set("api_version", CURRENT_PLUGIN_API_VERSION)?;
    strata.set("log", build_log_table(lua, &ctx)?)?;
    strata.set("config", build_config_table(lua, &ctx)?)?;
    strata.set("theme", build_theme_table(lua, &ctx)?)?;
    strata.set("file", build_file_table(lua, &ctx)?)?;
    strata.set("clipboard", build_clipboard_table(lua, &ctx)?)?;
    strata.set("fs", build_fs_table(lua, &ctx)?)?;
    strata.set("process", build_process_table(lua, &ctx)?)?;
    strata.set("timer", build_timer_table(lua, &ctx)?)?;
    Ok(strata)
}

fn host_err(err: HostError) -> mlua::Error {
    mlua::Error::RuntimeError(err.to_string())
}

fn clamp_bytes(requested: Option<usize>, default: usize) -> usize {
    requested.unwrap_or(default).min(HARD_BYTE_LIMIT)
}

fn build_log_table(lua: &Lua, ctx: &ApiContext) -> mlua::Result<Table> {
    let tbl = lua.create_table()?;

    let id = Arc::clone(&ctx.plugin_id);
    tbl.set(
        "debug",
        lua.create_function(move |_, msg: String| {
            tracing::debug!(plugin_id = %id, "{msg}");
            Ok(())
        })?,
    )?;

    let id = Arc::clone(&ctx.plugin_id);
    tbl.set(
        "info",
        lua.create_function(move |_, msg: String| {
            tracing::info!(plugin_id = %id, "{msg}");
            Ok(())
        })?,
    )?;

    let id = Arc::clone(&ctx.plugin_id);
    tbl.set(
        "warn",
        lua.create_function(move |_, msg: String| {
            tracing::warn!(plugin_id = %id, "{msg}");
            Ok(())
        })?,
    )?;

    let id = Arc::clone(&ctx.plugin_id);
    tbl.set(
        "error",
        lua.create_function(move |_, msg: String| {
            tracing::error!(plugin_id = %id, "{msg}");
            Ok(())
        })?,
    )?;

    Ok(tbl)
}

fn build_config_table(lua: &Lua, ctx: &ApiContext) -> mlua::Result<Table> {
    let tbl = lua.create_table()?;
    let cfg = Arc::clone(&ctx.config);
    tbl.set(
        "get",
        lua.create_function(move |lua, key: Option<String>| {
            let guard = cfg
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            match key {
                None => to_lua_value(lua, &*guard),
                Some(k) => match guard.get(&k) {
                    Some(v) => to_lua_value(lua, v),
                    None => Ok(Value::Nil),
                },
            }
        })?,
    )?;
    Ok(tbl)
}

fn build_theme_table(lua: &Lua, ctx: &ApiContext) -> mlua::Result<Table> {
    let tbl = lua.create_table()?;

    let c = ctx.clone();
    tbl.set(
        "is_light",
        lua.create_function(move |_, ()| Ok(c.with_host_io(|| c.host.theme_info()).is_light))?,
    )?;

    let c = ctx.clone();
    tbl.set(
        "name",
        lua.create_function(move |_, ()| Ok(c.with_host_io(|| c.host.theme_info()).name))?,
    )?;

    let c = ctx.clone();
    tbl.set(
        "tokens",
        lua.create_function(move |lua, ()| {
            let info = c.with_host_io(|| c.host.theme_info());
            to_lua_value(lua, &info.tokens)
        })?,
    )?;

    Ok(tbl)
}

fn build_file_table(lua: &Lua, ctx: &ApiContext) -> mlua::Result<Table> {
    let tbl = lua.create_table()?;

    let c = ctx.clone();
    tbl.set(
        "info",
        lua.create_function(move |lua, ()| {
            let file = c.current_file()?;
            to_lua_value(lua, &file)
        })?,
    )?;

    let c = ctx.clone();
    tbl.set(
        "read_text",
        lua.create_function(move |_, max_bytes: Option<usize>| {
            let file = c.current_file()?;
            let limit = clamp_bytes(max_bytes, DEFAULT_TEXT_LIMIT);
            c.with_host_io(|| c.host.file_read_text(&c.plugin_id, &file.path, limit))
                .map_err(host_err)
        })?,
    )?;

    let c = ctx.clone();
    tbl.set(
        "read_bytes",
        lua.create_function(move |lua, (offset, len): (Option<u64>, Option<usize>)| {
            let file = c.current_file()?;
            let off = offset.unwrap_or(0);
            let count = clamp_bytes(len, DEFAULT_READ_BYTES);
            let bytes = c
                .with_host_io(|| c.host.file_read_bytes(&c.plugin_id, &file.path, off, count))
                .map_err(host_err)?;
            lua.create_buffer(&bytes)
        })?,
    )?;

    let c = ctx.clone();
    tbl.set(
        "lines",
        lua.create_function(
            move |lua, (max_lines, max_bytes): (Option<usize>, Option<usize>)| {
                let file = c.current_file()?;
                let limit = clamp_bytes(max_bytes, DEFAULT_TEXT_LIMIT);
                let line_cap = max_lines.unwrap_or(DEFAULT_MAX_LINES);
                let text = c
                    .with_host_io(|| c.host.file_read_text(&c.plugin_id, &file.path, limit))
                    .map_err(host_err)?;
                let out = lua.create_table()?;
                for (idx, line) in text.lines().take(line_cap).enumerate() {
                    out.raw_set(idx + 1, line)?;
                }
                Ok(out)
            },
        )?,
    )?;

    Ok(tbl)
}

fn build_clipboard_table(lua: &Lua, ctx: &ApiContext) -> mlua::Result<Table> {
    let tbl = lua.create_table()?;
    let c = ctx.clone();
    tbl.set(
        "copy",
        lua.create_function(move |_, text: String| {
            c.require_cap(Capability::Clipboard, "strata.clipboard.copy")?;
            c.with_host_io(|| c.host.clipboard_copy(&c.plugin_id, &text))
                .map_err(host_err)
        })?,
    )?;
    Ok(tbl)
}

fn build_fs_table(lua: &Lua, ctx: &ApiContext) -> mlua::Result<Table> {
    let tbl = lua.create_table()?;

    let c = ctx.clone();
    tbl.set(
        "exists",
        lua.create_function(move |_, path: String| {
            c.require_cap(Capability::Fs, "strata.fs.exists")?;
            c.with_host_io(|| c.host.fs_exists(&c.plugin_id, &path))
                .map_err(host_err)
        })?,
    )?;

    let c = ctx.clone();
    tbl.set(
        "read_text",
        lua.create_function(move |_, (path, max_bytes): (String, Option<usize>)| {
            c.require_cap(Capability::Fs, "strata.fs.read_text")?;
            let limit = clamp_bytes(max_bytes, DEFAULT_TEXT_LIMIT);
            c.with_host_io(|| c.host.fs_read_text(&c.plugin_id, &path, limit))
                .map_err(host_err)
        })?,
    )?;

    let c = ctx.clone();
    tbl.set(
        "read_bytes",
        lua.create_function(
            move |lua, (path, offset, len): (String, Option<u64>, Option<usize>)| {
                c.require_cap(Capability::Fs, "strata.fs.read_bytes")?;
                let off = offset.unwrap_or(0);
                let count = clamp_bytes(len, DEFAULT_READ_BYTES);
                let bytes = c
                    .with_host_io(|| c.host.fs_read_bytes(&c.plugin_id, &path, off, count))
                    .map_err(host_err)?;
                lua.create_buffer(&bytes)
            },
        )?,
    )?;

    let c = ctx.clone();
    tbl.set(
        "list_dir",
        lua.create_function(move |lua, path: String| {
            c.require_cap(Capability::Fs, "strata.fs.list_dir")?;
            let entries = c
                .with_host_io(|| c.host.fs_list_dir(&c.plugin_id, &path))
                .map_err(host_err)?;
            to_lua_value(lua, &entries)
        })?,
    )?;

    let c = ctx.clone();
    tbl.set(
        "stat",
        lua.create_function(move |lua, path: String| {
            c.require_cap(Capability::Fs, "strata.fs.stat")?;
            let stat = c
                .with_host_io(|| c.host.fs_stat(&c.plugin_id, &path))
                .map_err(host_err)?;
            to_lua_value(lua, &stat)
        })?,
    )?;

    Ok(tbl)
}

fn build_process_table(lua: &Lua, ctx: &ApiContext) -> mlua::Result<Table> {
    let tbl = lua.create_table()?;
    let c = ctx.clone();
    tbl.set(
        "run",
        lua.create_function(move |lua, spec: Table| {
            c.require_cap(Capability::Process, "strata.process.run")?;
            let program: String = spec.get("program")?;
            let args: Vec<String> = spec.get::<Option<Vec<String>>>("args")?.unwrap_or_default();
            let (stdin, stdin_bytes) = match spec.get::<Value>("stdin")? {
                Value::Nil => (None, None),
                Value::String(s) => (Some(s.to_str()?.to_owned()), None),
                Value::Buffer(buf) => (None, Some(buf.to_vec())),
                other => {
                    return Err(mlua::Error::RuntimeError(format!(
                        "strata.process.run: stdin must be string or buffer, got {}",
                        other.type_name()
                    )));
                }
            };
            let binary: bool = spec.get::<Option<bool>>("binary")?.unwrap_or(false);
            let timeout_ms: Option<u64> = spec.get("timeout_ms")?;
            let active_file = c
                .active_file
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .as_ref()
                .map(|f| f.path.clone());
            let req = ProcessRunRequest {
                program,
                args,
                stdin,
                stdin_bytes,
                binary,
                timeout_ms,
                active_file,
            };
            let out = c
                .with_host_io(|| c.host.process_run(&c.plugin_id, req))
                .map_err(host_err)?;
            let res = lua.create_table()?;
            res.set("exit_code", out.exit_code)?;
            res.set("stdout", out.stdout)?;
            res.set("stderr", out.stderr)?;
            res.set("timed_out", out.timed_out)?;
            if let Some(bytes) = out.stdout_bytes {
                res.set("stdout_bytes", lua.create_buffer(&bytes)?)?;
            }
            Ok(Value::Table(res))
        })?,
    )?;
    Ok(tbl)
}

fn build_timer_table(lua: &Lua, ctx: &ApiContext) -> mlua::Result<Table> {
    let tbl = lua.create_table()?;

    let c = ctx.clone();
    tbl.set(
        "after_ms",
        lua.create_function(move |_, (delay_ms, action_id): (u64, String)| {
            c.require_cap(Capability::Timer, "strata.timer.after_ms")?;
            c.with_host_io(|| c.host.timer_after_ms(&c.plugin_id, delay_ms, &action_id))
                .map_err(host_err)
        })?,
    )?;

    let c = ctx.clone();
    tbl.set(
        "cancel",
        lua.create_function(move |_, timer_id: u64| {
            c.require_cap(Capability::Timer, "strata.timer.cancel")?;
            c.with_host_io(|| c.host.timer_cancel(&c.plugin_id, timer_id))
                .map_err(host_err)
        })?,
    )?;

    Ok(tbl)
}
