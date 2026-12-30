// SPDX-License-Identifier: MIT

use std::collections::HashSet;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use mlua::{Function, Lua, Table, Value};
use strata_plugin_ir::{
    DirectoryAnnotateCtx, DirectoryAnnotation, PanelCtx, PanelPreview, PluginFindStatus,
    PluginKeyEvent, PluginPreviewOutput, PreviewCtx, PreviewFileInfo, SearchResponse,
    SidebarActionCtx, SidebarActionResult, SidebarRefreshCtx, SidebarSnapshot,
};

use crate::annotate_parse::parse_directory_annotation;
use crate::api::to_lua_value;
use crate::runtime::budget::{AbortReason, InterruptBudget, InterruptGuard};
use crate::runtime::sandbox::{MODULE_KEY, SESSION_STATE_KEY, VmFailure, classify_lua_error};
use crate::search_parse::parse_search_response;
use crate::sidebar_parse::{parse_sidebar_action_result, parse_sidebar_snapshot};
use crate::view_parse::{parse_panel_output, parse_simple_preview};

/// A raw lookup: a metatable on the module table would otherwise run plugin code here, before any
/// interrupt is installed, with no budget and no cancellation.
fn hook(module: &Table, name: &str) -> mlua::Result<Option<Function>> {
    module.raw_get(name)
}

pub(crate) fn set_active_file(
    slot: &Arc<Mutex<Option<PreviewFileInfo>>>,
    file: Option<PreviewFileInfo>,
) {
    let mut guard = slot
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    *guard = file;
}

pub(crate) fn invoke_can_preview(
    lua: &Lua,
    budget_tracker: &Arc<InterruptBudget>,
    budget: Duration,
    file: &PreviewFileInfo,
) -> Result<bool, VmFailure> {
    let module: Table = lua
        .named_registry_value(MODULE_KEY)
        .map_err(|e| classify_lua_error(&e, AbortReason::None, budget))?;
    let Some(func) = hook(&module, "can_preview")
        .map_err(|e| classify_lua_error(&e, AbortReason::None, budget))?
    else {
        return Ok(true);
    };
    let lua_file =
        to_lua_value(lua, file).map_err(|e| classify_lua_error(&e, AbortReason::None, budget))?;
    let guard = InterruptGuard::new(lua, budget_tracker, budget, None);
    let ret: Value = func
        .call(lua_file)
        .map_err(|e| classify_lua_error(&e, guard.abort_reason(), budget))?;
    check_guard(&guard, budget)?;
    match ret {
        Value::Boolean(b) => Ok(b),
        Value::Nil => Ok(false),
        other => Err(VmFailure::Runtime {
            message: format!(
                "can_preview() must return boolean or nil, got {}",
                other.type_name()
            ),
            traceback: String::new(),
        }),
    }
}

pub(crate) fn invoke_open_preview(
    lua: &Lua,
    budget_tracker: &Arc<InterruptBudget>,
    open_budget: Duration,
    render_budget: Duration,
    ctx: &PreviewCtx,
    cancel: Arc<AtomicBool>,
) -> Result<(PluginPreviewOutput, bool, u64), VmFailure> {
    let started = Instant::now();
    let module: Table = lua
        .named_registry_value(MODULE_KEY)
        .map_err(|e| classify_lua_error(&e, AbortReason::None, open_budget))?;
    let lua_ctx = to_lua_value(lua, ctx)
        .map_err(|e| classify_lua_error(&e, AbortReason::None, open_budget))?;

    if let Some(open_fn) =
        hook(&module, "open").map_err(|e| classify_lua_error(&e, AbortReason::None, open_budget))?
    {
        let guard =
            InterruptGuard::new(lua, budget_tracker, open_budget, Some(Arc::clone(&cancel)));
        let state: Value = open_fn
            .call(lua_ctx)
            .map_err(|e| classify_lua_error(&e, guard.abort_reason(), open_budget))?;
        check_guard(&guard, open_budget)?;
        drop(guard);

        if matches!(state, Value::Nil) {
            return Ok((PluginPreviewOutput::Fallback, false, 0));
        }

        lua.set_named_registry_value(SESSION_STATE_KEY, state)
            .map_err(|e| classify_lua_error(&e, AbortReason::None, open_budget))?;

        let panel_ctx = PanelCtx {
            viewport: ctx.viewport.clone(),
            config: ctx.config.clone(),
            find_query: None,
            wrap: false,
        };
        let panel =
            match invoke_render_panel(lua, budget_tracker, render_budget, &panel_ctx, Some(cancel))
            {
                Ok(panel) => panel,
                Err(err) => {
                    let _ = lua.set_named_registry_value(SESSION_STATE_KEY, Value::Nil);
                    return Err(err);
                }
            };
        let elapsed_us = started.elapsed().as_micros() as u64;
        return Ok((
            PluginPreviewOutput::Panel(Box::new(panel)),
            true,
            elapsed_us,
        ));
    }

    if let Some(preview_fn) = hook(&module, "preview")
        .map_err(|e| classify_lua_error(&e, AbortReason::None, open_budget))?
    {
        let guard = InterruptGuard::new(lua, budget_tracker, open_budget, Some(cancel));
        let ret: Value = preview_fn
            .call(lua_ctx)
            .map_err(|e| classify_lua_error(&e, guard.abort_reason(), open_budget))?;
        check_guard(&guard, open_budget)?;
        drop(guard);

        if matches!(ret, Value::Nil) {
            return Ok((PluginPreviewOutput::Fallback, false, 0));
        }
        let Value::Table(tbl) = ret else {
            return Err(VmFailure::Runtime {
                message: format!(
                    "preview() must return a SimplePreview table or nil, got {}",
                    ret.type_name()
                ),
                traceback: String::new(),
            });
        };
        let simple = parse_simple_preview(&tbl).map_err(|e| VmFailure::Runtime {
            message: e.to_string(),
            traceback: String::new(),
        })?;
        // Store an empty state table so optional simple-preview actions can run `on_action`.
        let empty = lua
            .create_table()
            .map_err(|e| classify_lua_error(&e, AbortReason::None, open_budget))?;
        lua.set_named_registry_value(SESSION_STATE_KEY, empty)
            .map_err(|e| classify_lua_error(&e, AbortReason::None, open_budget))?;
        let elapsed_us = started.elapsed().as_micros() as u64;
        return Ok((PluginPreviewOutput::Simple(simple), true, elapsed_us));
    }

    Ok((PluginPreviewOutput::Fallback, false, 0))
}

pub(crate) fn invoke_render_panel(
    lua: &Lua,
    budget_tracker: &Arc<InterruptBudget>,
    budget: Duration,
    ctx: &PanelCtx,
    cancel: Option<Arc<AtomicBool>>,
) -> Result<PanelPreview, VmFailure> {
    let module: Table = lua
        .named_registry_value(MODULE_KEY)
        .map_err(|e| classify_lua_error(&e, AbortReason::None, budget))?;
    let state: Value = lua
        .named_registry_value(SESSION_STATE_KEY)
        .map_err(|e| classify_lua_error(&e, AbortReason::None, budget))?;
    let render_fn: Function = hook(&module, "render")
        .map_err(|e| classify_lua_error(&e, AbortReason::None, budget))?
        .ok_or_else(|| VmFailure::Runtime {
            message: "panel plugin defines open() but is missing render()".to_owned(),
            traceback: String::new(),
        })?;
    let lua_ctx =
        to_lua_value(lua, ctx).map_err(|e| classify_lua_error(&e, AbortReason::None, budget))?;

    let guard = InterruptGuard::new(lua, budget_tracker, budget, cancel);
    let ret: Value = render_fn
        .call((state, lua_ctx))
        .map_err(|e| classify_lua_error(&e, guard.abort_reason(), budget))?;
    check_guard(&guard, budget)?;
    drop(guard);

    parse_panel_output(&ret).map_err(|e| VmFailure::Runtime {
        message: e.to_string(),
        traceback: String::new(),
    })
}

pub(crate) fn has_render_hook(lua: &Lua) -> bool {
    lua.named_registry_value::<Table>(MODULE_KEY)
        .ok()
        .and_then(|m| hook(&m, "render").ok().flatten())
        .is_some()
}

pub(crate) fn invoke_on_action(
    lua: &Lua,
    budget_tracker: &Arc<InterruptBudget>,
    budget: Duration,
    action_id: &str,
    payload: &serde_json::Value,
    ctx: &PanelCtx,
) -> Result<Option<PanelPreview>, VmFailure> {
    let module: Table = lua
        .named_registry_value(MODULE_KEY)
        .map_err(|e| classify_lua_error(&e, AbortReason::None, budget))?;
    let state: Value = lua
        .named_registry_value(SESSION_STATE_KEY)
        .map_err(|e| classify_lua_error(&e, AbortReason::None, budget))?;
    if let Some(action_fn) =
        hook(&module, "on_action").map_err(|e| classify_lua_error(&e, AbortReason::None, budget))?
    {
        let lua_payload = to_lua_value(lua, payload)
            .map_err(|e| classify_lua_error(&e, AbortReason::None, budget))?;
        let guard = InterruptGuard::new(lua, budget_tracker, budget, None);
        action_fn
            .call::<()>((state, action_id, lua_payload))
            .map_err(|e| classify_lua_error(&e, guard.abort_reason(), budget))?;
        check_guard(&guard, budget)?;
    }
    if has_render_hook(lua) {
        invoke_render_panel(lua, budget_tracker, budget, ctx, None).map(Some)
    } else {
        Ok(None)
    }
}

pub(crate) fn invoke_on_key(
    lua: &Lua,
    budget_tracker: &Arc<InterruptBudget>,
    budget: Duration,
    event: &PluginKeyEvent,
    ctx: &PanelCtx,
) -> Result<(bool, Option<PanelPreview>), VmFailure> {
    let module: Table = lua
        .named_registry_value(MODULE_KEY)
        .map_err(|e| classify_lua_error(&e, AbortReason::None, budget))?;
    let Some(key_fn) =
        hook(&module, "on_key").map_err(|e| classify_lua_error(&e, AbortReason::None, budget))?
    else {
        return Ok((false, None));
    };
    let state: Value = lua
        .named_registry_value(SESSION_STATE_KEY)
        .map_err(|e| classify_lua_error(&e, AbortReason::None, budget))?;
    let lua_event =
        to_lua_value(lua, event).map_err(|e| classify_lua_error(&e, AbortReason::None, budget))?;
    let guard = InterruptGuard::new(lua, budget_tracker, budget, None);
    let ret: Value = key_fn
        .call((state, lua_event))
        .map_err(|e| classify_lua_error(&e, guard.abort_reason(), budget))?;
    check_guard(&guard, budget)?;
    drop(guard);

    let consumed = matches!(ret, Value::Boolean(true));
    if consumed && has_render_hook(lua) {
        let panel = invoke_render_panel(lua, budget_tracker, budget, ctx, None)?;
        Ok((true, Some(panel)))
    } else {
        Ok((consumed, None))
    }
}

pub(crate) fn invoke_on_find(
    lua: &Lua,
    budget_tracker: &Arc<InterruptBudget>,
    budget: Duration,
    query: &str,
    ctx: &PanelCtx,
) -> Result<(Option<PluginFindStatus>, Option<PanelPreview>), VmFailure> {
    let module: Table = lua
        .named_registry_value(MODULE_KEY)
        .map_err(|e| classify_lua_error(&e, AbortReason::None, budget))?;
    let state: Value = lua
        .named_registry_value(SESSION_STATE_KEY)
        .map_err(|e| classify_lua_error(&e, AbortReason::None, budget))?;
    let status = if let Some(find_fn) =
        hook(&module, "on_find").map_err(|e| classify_lua_error(&e, AbortReason::None, budget))?
    {
        let guard = InterruptGuard::new(lua, budget_tracker, budget, None);
        let ret: Value = find_fn
            .call((state, query))
            .map_err(|e| classify_lua_error(&e, guard.abort_reason(), budget))?;
        check_guard(&guard, budget)?;
        parse_find_status(ret)?
    } else {
        None
    };
    let panel = if has_render_hook(lua) {
        Some(invoke_render_panel(lua, budget_tracker, budget, ctx, None)?)
    } else {
        None
    };
    Ok((status, panel))
}

pub(crate) fn invoke_on_find_step(
    lua: &Lua,
    budget_tracker: &Arc<InterruptBudget>,
    budget: Duration,
    forward: bool,
    ctx: &PanelCtx,
) -> Result<(Option<PluginFindStatus>, Option<PanelPreview>), VmFailure> {
    let module: Table = lua
        .named_registry_value(MODULE_KEY)
        .map_err(|e| classify_lua_error(&e, AbortReason::None, budget))?;
    let state: Value = lua
        .named_registry_value(SESSION_STATE_KEY)
        .map_err(|e| classify_lua_error(&e, AbortReason::None, budget))?;
    let status = if let Some(step_fn) = hook(&module, "on_find_step")
        .map_err(|e| classify_lua_error(&e, AbortReason::None, budget))?
    {
        let guard = InterruptGuard::new(lua, budget_tracker, budget, None);
        let ret: Value = step_fn
            .call((state, forward))
            .map_err(|e| classify_lua_error(&e, guard.abort_reason(), budget))?;
        check_guard(&guard, budget)?;
        parse_find_status(ret)?
    } else {
        None
    };
    let panel = if has_render_hook(lua) {
        Some(invoke_render_panel(lua, budget_tracker, budget, ctx, None)?)
    } else {
        None
    };
    Ok((status, panel))
}

pub(crate) fn invoke_on_find_end(
    lua: &Lua,
    budget_tracker: &Arc<InterruptBudget>,
    budget: Duration,
    ctx: &PanelCtx,
) -> Result<Option<PanelPreview>, VmFailure> {
    let module: Table = lua
        .named_registry_value(MODULE_KEY)
        .map_err(|e| classify_lua_error(&e, AbortReason::None, budget))?;
    let state: Value = lua
        .named_registry_value(SESSION_STATE_KEY)
        .map_err(|e| classify_lua_error(&e, AbortReason::None, budget))?;
    if let Some(end_fn) = hook(&module, "on_find_end")
        .map_err(|e| classify_lua_error(&e, AbortReason::None, budget))?
    {
        let guard = InterruptGuard::new(lua, budget_tracker, budget, None);
        end_fn
            .call::<()>(state)
            .map_err(|e| classify_lua_error(&e, guard.abort_reason(), budget))?;
        check_guard(&guard, budget)?;
    }
    if has_render_hook(lua) {
        invoke_render_panel(lua, budget_tracker, budget, ctx, None).map(Some)
    } else {
        Ok(None)
    }
}

pub(crate) fn invoke_on_config_change(
    lua: &Lua,
    budget_tracker: &Arc<InterruptBudget>,
    budget: Duration,
    merged: &serde_json::Map<String, serde_json::Value>,
) -> Result<(), VmFailure> {
    let module: Table = lua
        .named_registry_value(MODULE_KEY)
        .map_err(|e| classify_lua_error(&e, AbortReason::None, budget))?;
    let Some(cfg_fn) = hook(&module, "on_config_change")
        .map_err(|e| classify_lua_error(&e, AbortReason::None, budget))?
    else {
        return Ok(());
    };
    let state: Value = lua
        .named_registry_value(SESSION_STATE_KEY)
        .map_err(|e| classify_lua_error(&e, AbortReason::None, budget))?;
    let lua_cfg =
        to_lua_value(lua, merged).map_err(|e| classify_lua_error(&e, AbortReason::None, budget))?;
    let guard = InterruptGuard::new(lua, budget_tracker, budget, None);
    cfg_fn
        .call::<()>((state, lua_cfg))
        .map_err(|e| classify_lua_error(&e, guard.abort_reason(), budget))?;
    check_guard(&guard, budget)
}

pub(crate) fn invoke_on_close(
    lua: &Lua,
    budget_tracker: &Arc<InterruptBudget>,
    budget: Duration,
) -> Result<(), VmFailure> {
    let module: Table = lua
        .named_registry_value(MODULE_KEY)
        .map_err(|e| classify_lua_error(&e, AbortReason::None, budget))?;
    let state: Value = lua
        .named_registry_value(SESSION_STATE_KEY)
        .map_err(|e| classify_lua_error(&e, AbortReason::None, budget))?;
    if let Some(close_fn) =
        hook(&module, "on_close").map_err(|e| classify_lua_error(&e, AbortReason::None, budget))?
    {
        let guard = InterruptGuard::new(lua, budget_tracker, budget, None);
        close_fn
            .call::<()>(state)
            .map_err(|e| classify_lua_error(&e, guard.abort_reason(), budget))?;
        check_guard(&guard, budget)?;
    }
    let _ = lua.set_named_registry_value(SESSION_STATE_KEY, Value::Nil);
    Ok(())
}

pub(crate) struct AnnotateInvocation<'a> {
    pub budget_tracker: &'a Arc<InterruptBudget>,
    pub cpu_budget: Duration,
    pub wall_clock_budget: Duration,
    pub ctx: &'a DirectoryAnnotateCtx,
    pub declared_columns: &'a HashSet<&'a str>,
    pub cancel: Arc<AtomicBool>,
}

pub(crate) fn invoke_annotate_directory(
    lua: &Lua,
    req: AnnotateInvocation<'_>,
) -> Result<(Option<DirectoryAnnotation>, u64), VmFailure> {
    let started = Instant::now();
    let module: Table = lua
        .named_registry_value(MODULE_KEY)
        .map_err(|e| classify_lua_error(&e, AbortReason::None, req.cpu_budget))?;
    let Some(annotate_fn) = hook(&module, "annotate_directory")
        .map_err(|e| classify_lua_error(&e, AbortReason::None, req.cpu_budget))?
    else {
        return Ok((None, 0));
    };
    let lua_ctx = to_lua_value(lua, req.ctx)
        .map_err(|e| classify_lua_error(&e, AbortReason::None, req.cpu_budget))?;

    let guard = InterruptGuard::new_with_wall_clock(
        lua,
        req.budget_tracker,
        req.cpu_budget,
        Some(req.wall_clock_budget),
        Some(req.cancel),
    );
    let ret: Value = annotate_fn
        .call(lua_ctx)
        .map_err(|e| classify_lua_error(&e, guard.abort_reason(), req.cpu_budget))?;
    check_guard(&guard, req.cpu_budget)?;
    drop(guard);

    let parsed =
        parse_directory_annotation(&ret, req.declared_columns).map_err(|e| VmFailure::Runtime {
            message: e.to_string(),
            traceback: String::new(),
        })?;
    Ok((parsed, started.elapsed().as_micros() as u64))
}

pub(crate) struct SidebarItemsInvocation<'a> {
    pub budget_tracker: &'a Arc<InterruptBudget>,
    pub cpu_budget: Duration,
    pub wall_clock_budget: Duration,
    pub ctx: &'a SidebarRefreshCtx,
    pub declared_sections: &'a HashSet<&'a str>,
    pub has_clipboard_cap: bool,
    pub cancel: Arc<AtomicBool>,
}

pub(crate) fn invoke_sidebar_items(
    lua: &Lua,
    req: SidebarItemsInvocation<'_>,
) -> Result<(Option<SidebarSnapshot>, u64), VmFailure> {
    let started = Instant::now();
    let module: Table = lua
        .named_registry_value(MODULE_KEY)
        .map_err(|e| classify_lua_error(&e, AbortReason::None, req.cpu_budget))?;
    let Some(items_fn) = hook(&module, "sidebar_items")
        .map_err(|e| classify_lua_error(&e, AbortReason::None, req.cpu_budget))?
    else {
        return Ok((None, 0));
    };
    let lua_ctx = to_lua_value(lua, req.ctx)
        .map_err(|e| classify_lua_error(&e, AbortReason::None, req.cpu_budget))?;

    let guard = InterruptGuard::new_with_wall_clock(
        lua,
        req.budget_tracker,
        req.cpu_budget,
        Some(req.wall_clock_budget),
        Some(req.cancel),
    );
    let ret: Value = items_fn
        .call(lua_ctx)
        .map_err(|e| classify_lua_error(&e, guard.abort_reason(), req.cpu_budget))?;
    check_guard(&guard, req.cpu_budget)?;
    drop(guard);

    let parsed = parse_sidebar_snapshot(&ret, req.declared_sections, req.has_clipboard_cap)
        .map_err(|e| VmFailure::Runtime {
            message: e.to_string(),
            traceback: String::new(),
        })?;
    Ok((parsed, started.elapsed().as_micros() as u64))
}

pub(crate) struct SearchInvocation<'a> {
    pub budget_tracker: &'a Arc<InterruptBudget>,
    pub cpu_budget: Duration,
    pub wall_clock_budget: Duration,
    pub query: &'a str,
    pub cancel: Arc<AtomicBool>,
}

pub(crate) fn invoke_search(
    lua: &Lua,
    req: SearchInvocation<'_>,
) -> Result<(Option<SearchResponse>, u64), VmFailure> {
    let started = Instant::now();
    let module: Table = lua
        .named_registry_value(MODULE_KEY)
        .map_err(|e| classify_lua_error(&e, AbortReason::None, req.cpu_budget))?;
    let search_fn: Function = hook(&module, "search")
        .map_err(|e| classify_lua_error(&e, AbortReason::None, req.cpu_budget))?
        .ok_or_else(|| VmFailure::Runtime {
            message: "plugin declares kind \"search\" but defines no M.search".to_owned(),
            traceback: String::new(),
        })?;

    let guard = InterruptGuard::new_with_wall_clock(
        lua,
        req.budget_tracker,
        req.cpu_budget,
        Some(req.wall_clock_budget),
        Some(req.cancel),
    );
    let ret: Value = search_fn
        .call(req.query)
        .map_err(|e| classify_lua_error(&e, guard.abort_reason(), req.cpu_budget))?;
    check_guard(&guard, req.cpu_budget)?;
    drop(guard);

    let parsed = parse_search_response(&ret).map_err(|e| VmFailure::Runtime {
        message: e.to_string(),
        traceback: String::new(),
    })?;
    Ok((parsed, started.elapsed().as_micros() as u64))
}

pub(crate) struct SidebarActionInvocation<'a> {
    pub budget_tracker: &'a Arc<InterruptBudget>,
    pub cpu_budget: Duration,
    pub wall_clock_budget: Duration,
    pub ctx: &'a SidebarActionCtx,
    pub has_clipboard_cap: bool,
    pub cancel: Arc<AtomicBool>,
}

pub(crate) fn invoke_on_sidebar_action(
    lua: &Lua,
    req: SidebarActionInvocation<'_>,
) -> Result<Option<SidebarActionResult>, VmFailure> {
    let module: Table = lua
        .named_registry_value(MODULE_KEY)
        .map_err(|e| classify_lua_error(&e, AbortReason::None, req.cpu_budget))?;
    let Some(action_fn) = hook(&module, "on_sidebar_action")
        .map_err(|e| classify_lua_error(&e, AbortReason::None, req.cpu_budget))?
    else {
        return Ok(None);
    };
    let lua_ctx = to_lua_value(lua, req.ctx)
        .map_err(|e| classify_lua_error(&e, AbortReason::None, req.cpu_budget))?;

    let guard = InterruptGuard::new_with_wall_clock(
        lua,
        req.budget_tracker,
        req.cpu_budget,
        Some(req.wall_clock_budget),
        Some(req.cancel),
    );
    let ret: Value = action_fn
        .call(lua_ctx)
        .map_err(|e| classify_lua_error(&e, guard.abort_reason(), req.cpu_budget))?;
    check_guard(&guard, req.cpu_budget)?;
    drop(guard);

    parse_sidebar_action_result(&ret, req.has_clipboard_cap).map_err(|e| VmFailure::Runtime {
        message: e.to_string(),
        traceback: String::new(),
    })
}

fn check_guard(guard: &InterruptGuard<'_>, budget: Duration) -> Result<(), VmFailure> {
    match guard.abort_reason() {
        AbortReason::None => Ok(()),
        AbortReason::Cancelled => Err(VmFailure::Cancelled),
        AbortReason::TimedOut => Err(VmFailure::TimedOut {
            budget_ms: budget.as_millis() as u64,
        }),
    }
}

fn parse_find_status(val: Value) -> Result<Option<PluginFindStatus>, VmFailure> {
    match val {
        Value::Nil => Ok(None),
        Value::Table(t) => {
            let total: usize = match t.raw_get::<Value>("total") {
                Ok(Value::Integer(i)) if i >= 0 => i as usize,
                Ok(Value::Number(n)) if n.is_finite() && n >= 0.0 => n as usize,
                Ok(Value::Nil) => 0,
                Ok(other) => {
                    return Err(VmFailure::Runtime {
                        message: format!(
                            "find status 'total' must be non-negative number, got {}",
                            other.type_name()
                        ),
                        traceback: String::new(),
                    });
                }
                Err(e) => {
                    return Err(VmFailure::Runtime {
                        message: e.to_string(),
                        traceback: String::new(),
                    });
                }
            };
            let current: Option<usize> = match t.raw_get::<Value>("current") {
                Ok(Value::Nil) => None,
                Ok(Value::Integer(i)) if i >= 0 => Some(i as usize),
                Ok(Value::Number(n)) if n.is_finite() && n >= 0.0 => Some(n as usize),
                Ok(other) => {
                    return Err(VmFailure::Runtime {
                        message: format!(
                            "find status 'current' must be non-negative number or nil, got {}",
                            other.type_name()
                        ),
                        traceback: String::new(),
                    });
                }
                Err(e) => {
                    return Err(VmFailure::Runtime {
                        message: e.to_string(),
                        traceback: String::new(),
                    });
                }
            };
            Ok(Some(PluginFindStatus { current, total }))
        }
        other => Err(VmFailure::Runtime {
            message: format!(
                "on_find must return {{ current?, total }} table or nil, got {}",
                other.type_name()
            ),
            traceback: String::new(),
        }),
    }
}
