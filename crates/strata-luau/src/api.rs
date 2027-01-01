// SPDX-License-Identifier: MIT

use std::collections::{BTreeMap, HashSet};
use std::path::{Component, Path};
use std::sync::{Arc, Mutex};

use mlua::{Lua, LuaSerdeExt, SerializeOptions, Table, Value};
use serde::Serialize;
use strata_plugin_ir::{
    CURRENT_PLUGIN_API_VERSION, Capability, ExtraMessages, MAX_UNIX_HTTP_QUERY_PAIRS, PluginSource,
    PreviewFileInfo, encode_unix_http_query, validate_unix_http_host,
};

use crate::error::{HostError, HostResult};
use crate::fs_scope::FsScope;
use crate::host_bridge::{FsStat, PluginHostBridge, ProcessRunRequest, UnixHttpGetRequest};
use crate::json_decode::{MAX_JSON_INPUT_BYTES, decode_json_to_lua};
use crate::runtime::InterruptBudget;
use crate::runtime::budget::AbortReason;

pub const MAX_PROCESS_RUNS_PER_ANNOTATE: usize = strata_plugin_ir::MAX_PROCESS_RUNS_PER_ANNOTATE;
pub const MAX_UNIX_HTTP_CALLS_PER_HOOK: usize = strata_plugin_ir::MAX_UNIX_HTTP_CALLS_PER_HOOK;

const DEFAULT_TEXT_LIMIT: usize = 1024 * 1024;
const HARD_BYTE_LIMIT: usize = 4 * 1024 * 1024;
const DEFAULT_READ_BYTES: usize = 65_536;
const DEFAULT_MAX_LINES: usize = 1_000;
const DEFAULT_UNIX_HTTP_TIMEOUT_MS: u64 = 2_000;
const MIN_UNIX_HTTP_TIMEOUT_MS: u64 = 100;
const MAX_UNIX_HTTP_TIMEOUT_MS: u64 = 5_000;

#[derive(Debug, Default)]
pub(crate) struct ProcessRunLimiter {
    state: Mutex<Option<(usize, usize)>>,
}

impl ProcessRunLimiter {
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub(crate) fn enter(self: &Arc<Self>, max_runs: usize) -> ProcessRunLimitGuard {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard = Some((0, max_runs));
        ProcessRunLimitGuard {
            limiter: Arc::clone(self),
        }
    }

    fn try_consume(&self) -> HostResult<()> {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some((used, limit)) = guard.as_mut() else {
            return Ok(());
        };
        if *used >= *limit {
            return Err(HostError::Denied(format!(
                "exceeded maximum process runs per annotate ({limit})"
            )));
        }
        *used += 1;
        Ok(())
    }
}

pub(crate) struct ProcessRunLimitGuard {
    limiter: Arc<ProcessRunLimiter>,
}

impl Drop for ProcessRunLimitGuard {
    fn drop(&mut self) {
        let mut guard = self
            .limiter
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard = None;
    }
}

#[derive(Debug, Default)]
pub(crate) struct UnixHttpLimiter {
    state: Mutex<Option<(usize, usize)>>,
}

impl UnixHttpLimiter {
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub(crate) fn enter(self: &Arc<Self>, max_calls: usize) -> UnixHttpLimitGuard {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard = Some((0, max_calls));
        UnixHttpLimitGuard {
            limiter: Arc::clone(self),
        }
    }

    fn try_consume(&self) -> HostResult<()> {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some((used, limit)) = guard.as_mut() else {
            return Ok(());
        };
        if *used >= *limit {
            return Err(HostError::Denied(format!(
                "exceeded maximum unix_http calls per hook ({limit})"
            )));
        }
        *used += 1;
        Ok(())
    }
}

pub(crate) struct UnixHttpLimitGuard {
    limiter: Arc<UnixHttpLimiter>,
}

impl Drop for UnixHttpLimitGuard {
    fn drop(&mut self) {
        let mut guard = self
            .limiter
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard = None;
    }
}

#[derive(Clone)]
pub(crate) struct ApiContext {
    pub plugin_id: Arc<str>,
    pub source: PluginSource,
    pub messages: ExtraMessages,
    pub capabilities: Arc<HashSet<Capability>>,
    pub config: Arc<Mutex<serde_json::Map<String, serde_json::Value>>>,
    pub active_file: Arc<Mutex<Option<PreviewFileInfo>>>,
    pub fs_scope: Arc<FsScope>,
    pub process_run_limit: Arc<ProcessRunLimiter>,
    pub unix_http_limit: Arc<UnixHttpLimiter>,
    pub host: Arc<dyn PluginHostBridge>,
    pub interrupt_budget: Arc<InterruptBudget>,
}

impl ApiContext {
    fn check_wall_clock(&self) -> mlua::Result<()> {
        if let Some(err) = self.interrupt_budget.abort_error() {
            return Err(err);
        }
        if self.interrupt_budget.is_wall_clock_exceeded() {
            self.interrupt_budget.mark_aborted(AbortReason::TimedOut);
            return Err(self.interrupt_budget.abort_error().unwrap_or_else(|| {
                mlua::Error::RuntimeError("wall-clock budget exceeded".into())
            }));
        }
        Ok(())
    }

    fn with_host_io<T>(&self, f: impl FnOnce() -> T) -> mlua::Result<T> {
        self.check_wall_clock()?;
        let out = {
            let _pause = self.interrupt_budget.pause();
            f()
        };
        self.check_wall_clock()?;
        Ok(out)
    }

    fn call_host<T>(&self, f: impl FnOnce() -> HostResult<T>) -> mlua::Result<T> {
        self.check_wall_clock()?;
        let res = {
            let _pause = self.interrupt_budget.pause();
            f()
        };
        match res {
            Ok(val) => {
                self.check_wall_clock()?;
                Ok(val)
            }
            Err(HostError::Cancelled) => {
                self.interrupt_budget.mark_aborted(AbortReason::Cancelled);
                Err(host_err(HostError::Cancelled))
            }
            Err(err) => {
                self.check_wall_clock()?;
                Err(host_err(err))
            }
        }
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

pub(crate) fn register_strata_module(lua: &Lua, ctx: ApiContext) -> mlua::Result<Table> {
    let strata = lua.create_table()?;
    strata.set("api_version", CURRENT_PLUGIN_API_VERSION)?;
    strata.set("log", build_log_table(lua, &ctx)?)?;
    strata.set("config", build_config_table(lua, &ctx)?)?;
    strata.set("theme", build_theme_table(lua, &ctx)?)?;
    strata.set("i18n", build_i18n_table(lua, &ctx)?)?;
    strata.set("file", build_file_table(lua, &ctx)?)?;
    strata.set("clipboard", build_clipboard_table(lua, &ctx)?)?;
    strata.set("fs", build_fs_table(lua, &ctx)?)?;
    strata.set("process", build_process_table(lua, &ctx)?)?;
    strata.set("timer", build_timer_table(lua, &ctx)?)?;
    strata.set("unix_http", build_unix_http_table(lua, &ctx)?)?;
    strata.set("json", build_json_table(lua, &ctx)?)?;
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
        lua.create_function(move |_, ()| Ok(c.with_host_io(|| c.host.theme_info())?.is_light))?,
    )?;

    let c = ctx.clone();
    tbl.set(
        "name",
        lua.create_function(move |_, ()| Ok(c.with_host_io(|| c.host.theme_info())?.name))?,
    )?;

    let c = ctx.clone();
    tbl.set(
        "tokens",
        lua.create_function(move |lua, ()| {
            let info = c.with_host_io(|| c.host.theme_info())?;
            to_lua_value(lua, &info.tokens)
        })?,
    )?;

    Ok(tbl)
}

fn build_i18n_table(lua: &Lua, ctx: &ApiContext) -> mlua::Result<Table> {
    let tbl = lua.create_table()?;
    let c = ctx.clone();
    // The language is fixed until Strata restarts.
    let locale = ctx.host.locale();
    tbl.set(
        "tr",
        lua.create_function(move |_, key: String| {
            if let Some(own) = c.messages.get(&locale, &key) {
                Ok(own.to_owned())
            } else if c.source == PluginSource::Bundled {
                c.with_host_io(|| c.host.i18n_tr(&key))
            } else {
                Ok(key)
            }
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
            c.call_host(|| c.host.file_read_text(&c.plugin_id, &file.path, limit))
        })?,
    )?;

    let c = ctx.clone();
    tbl.set(
        "read_bytes",
        lua.create_function(move |lua, (offset, len): (Option<u64>, Option<usize>)| {
            let file = c.current_file()?;
            let off = offset.unwrap_or(0);
            let count = clamp_bytes(len, DEFAULT_READ_BYTES);
            let bytes =
                c.call_host(|| c.host.file_read_bytes(&c.plugin_id, &file.path, off, count))?;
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
                let text =
                    c.call_host(|| c.host.file_read_text(&c.plugin_id, &file.path, limit))?;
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
            c.call_host(|| c.host.clipboard_copy(&c.plugin_id, &text))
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
            c.call_host(|| match c.fs_scope.resolve(&path)? {
                Some(path) => c.host.fs_exists(&c.plugin_id, &path),
                None => Ok(false),
            })
        })?,
    )?;

    let c = ctx.clone();
    tbl.set(
        "read_text",
        lua.create_function(move |_, (path, max_bytes): (String, Option<usize>)| {
            c.require_cap(Capability::Fs, "strata.fs.read_text")?;
            let limit = clamp_bytes(max_bytes, DEFAULT_TEXT_LIMIT);
            c.call_host(|| {
                let path = c.fs_scope.existing(&path)?;
                c.host.fs_read_text(&c.plugin_id, &path, limit)
            })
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
                let bytes = c.call_host(|| {
                    let path = c.fs_scope.existing(&path)?;
                    c.host.fs_read_bytes(&c.plugin_id, &path, off, count)
                })?;
                lua.create_buffer(&bytes)
            },
        )?,
    )?;

    let c = ctx.clone();
    tbl.set(
        "list_dir",
        lua.create_function(move |lua, path: String| {
            c.require_cap(Capability::Fs, "strata.fs.list_dir")?;
            let entries = c.call_host(|| {
                let path = c.fs_scope.existing(&path)?;
                c.host.fs_list_dir(&c.plugin_id, &path)
            })?;
            to_lua_value(lua, &entries)
        })?,
    )?;

    let c = ctx.clone();
    tbl.set(
        "stat",
        lua.create_function(move |lua, path: String| {
            c.require_cap(Capability::Fs, "strata.fs.stat")?;
            let stat = c.call_host(|| match c.fs_scope.resolve(&path)? {
                Some(path) => c.host.fs_stat(&c.plugin_id, &path),
                None => Ok(FsStat::default()),
            })?;
            to_lua_value(lua, &stat)
        })?,
    )?;

    Ok(tbl)
}

fn validate_process_cwd(cwd: &str) -> mlua::Result<()> {
    if cwd.contains('\0') || cwd.contains('\\') || cwd.starts_with('/') {
        return Err(mlua::Error::RuntimeError(format!(
            "strata.process.run: invalid cwd '{cwd}'"
        )));
    }
    for comp in Path::new(cwd).components() {
        if matches!(
            comp,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        ) {
            return Err(mlua::Error::RuntimeError(format!(
                "strata.process.run: cwd '{cwd}' must stay inside workspace"
            )));
        }
    }
    Ok(())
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
            let cwd: Option<String> = spec.get("cwd")?;
            if let Some(ref rel_cwd) = cwd {
                validate_process_cwd(rel_cwd)?;
            }
            c.process_run_limit.try_consume().map_err(host_err)?;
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
                cwd,
                active_file,
            };
            let out = c.call_host(|| c.host.process_run(&c.plugin_id, req))?;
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
            c.call_host(|| c.host.timer_after_ms(&c.plugin_id, delay_ms, &action_id))
        })?,
    )?;

    let c = ctx.clone();
    tbl.set(
        "cancel",
        lua.create_function(move |_, timer_id: u64| {
            c.require_cap(Capability::Timer, "strata.timer.cancel")?;
            c.call_host(|| c.host.timer_cancel(&c.plugin_id, timer_id))
        })?,
    )?;

    Ok(tbl)
}

fn parse_unix_http_timeout(spec: &Table) -> mlua::Result<u64> {
    let raw = match spec.get::<Value>("timeout_ms")? {
        Value::Nil => DEFAULT_UNIX_HTTP_TIMEOUT_MS,
        Value::Integer(i) => i.max(0) as u64,
        Value::Number(n) if n.is_finite() => n.clamp(0.0, MAX_UNIX_HTTP_TIMEOUT_MS as f64) as u64,
        other => {
            return Err(mlua::Error::RuntimeError(format!(
                "strata.unix_http.get: timeout_ms must be a finite number, got {}",
                other.type_name()
            )));
        }
    };
    Ok(raw.clamp(MIN_UNIX_HTTP_TIMEOUT_MS, MAX_UNIX_HTTP_TIMEOUT_MS))
}

/// Reads the optional `query` table of string keys to string values, rejecting it here when the
/// host would, so the error names the Luau call.
fn parse_unix_http_query(spec: &Table) -> mlua::Result<BTreeMap<String, String>> {
    let bad = |reason: String| mlua::Error::RuntimeError(format!("strata.unix_http.get: {reason}"));
    let table = match spec.get::<Value>("query")? {
        Value::Nil => return Ok(BTreeMap::new()),
        Value::Table(table) => table,
        other => {
            return Err(bad(format!(
                "query must be a table of string keys to string values, got {}",
                other.type_name()
            )));
        }
    };
    let mut query = BTreeMap::new();
    for pair in table.pairs::<Value, Value>() {
        let (key, value) = pair?;
        let (Value::String(key), Value::String(value)) = (&key, &value) else {
            return Err(bad(format!(
                "query entries must map strings to strings, got {} = {}",
                key.type_name(),
                value.type_name()
            )));
        };
        if query.len() == MAX_UNIX_HTTP_QUERY_PAIRS {
            return Err(bad(format!(
                "query may have at most {MAX_UNIX_HTTP_QUERY_PAIRS} parameters"
            )));
        }
        query.insert(key.to_str()?.to_owned(), value.to_str()?.to_owned());
    }
    encode_unix_http_query(&query).map_err(bad)?;
    Ok(query)
}

fn build_unix_http_table(lua: &Lua, ctx: &ApiContext) -> mlua::Result<Table> {
    let tbl = lua.create_table()?;
    let c = ctx.clone();
    tbl.set(
        "get",
        lua.create_function(move |lua, spec: Table| {
            c.require_cap(Capability::UnixHttp, "strata.unix_http.get")?;
            let socket: String = spec.get("socket")?;
            let path: String = spec.get("path")?;
            let host: Option<String> = spec.get("host")?;
            if let Some(ref h) = host
                && let Err(reason) = validate_unix_http_host(h)
            {
                return Err(mlua::Error::RuntimeError(format!(
                    "strata.unix_http.get: {reason}"
                )));
            }

            let query = parse_unix_http_query(&spec)?;
            let mut timeout_ms = parse_unix_http_timeout(&spec)?;
            c.check_wall_clock()?;
            if let Some(remaining) = c.interrupt_budget.remaining_wall_clock() {
                if remaining.is_zero() {
                    c.interrupt_budget.mark_aborted(AbortReason::TimedOut);
                    return Err(c.interrupt_budget.abort_error().unwrap_or_else(|| {
                        mlua::Error::RuntimeError("wall-clock budget exceeded".into())
                    }));
                }
                let remaining_ms = u64::try_from(remaining.as_millis())
                    .unwrap_or(u64::MAX)
                    .max(1);
                timeout_ms = timeout_ms.min(remaining_ms);
            }

            c.unix_http_limit.try_consume().map_err(host_err)?;
            let req = UnixHttpGetRequest {
                socket,
                path,
                query,
                host,
                timeout_ms: Some(timeout_ms),
            };
            let resp = c.call_host(|| c.host.unix_http_get(&c.plugin_id, req))?;
            let out = lua.create_table()?;
            out.set("status", resp.status)?;
            out.set("body", resp.body)?;
            out.set("truncated", resp.truncated)?;
            Ok(Value::Table(out))
        })?,
    )?;
    Ok(tbl)
}

fn build_json_table(lua: &Lua, ctx: &ApiContext) -> mlua::Result<Table> {
    let tbl = lua.create_table()?;
    let budget = Arc::clone(&ctx.interrupt_budget);
    tbl.set(
        "decode",
        lua.create_function(move |lua, raw: mlua::String| {
            if raw.as_bytes().len() > MAX_JSON_INPUT_BYTES {
                return Err(mlua::Error::RuntimeError(format!(
                    "strata.json.decode: input exceeds maximum size ({MAX_JSON_INPUT_BYTES} bytes)"
                )));
            }
            let text = raw.to_str().map_err(|e| {
                mlua::Error::RuntimeError(format!("strata.json.decode: invalid UTF-8: {e}"))
            })?;
            decode_json_to_lua(lua, &text, &budget)
        })?,
    )?;
    Ok(tbl)
}
