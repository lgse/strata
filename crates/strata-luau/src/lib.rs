// SPDX-License-Identifier: MIT

//! Sandboxed Luau plugin runtime for Strata.
//!
//! Owns per-plugin isolated `mlua` Luau VMs (`StdLib::ALL_SAFE`, `sandbox(true)`,
//! 32 MiB memory cap, wall-clock interrupt & cancellation budgets), capability-gated
//! `strata.*` host APIs, `ui.*` / `ui.draw.*` declarative parsers, plugin discovery,
//! and debounced live hot-reload watching.

pub mod annotate_parse;
pub mod api;
pub mod error;
pub mod host_bridge;
pub mod runtime;
pub mod scope_watcher;
pub mod view_parse;
pub mod watcher;

pub use annotate_parse::parse_directory_annotation;
pub use api::{MAX_PROCESS_RUNS_PER_ANNOTATE, merge_config, to_lua_value};
pub use error::{HostError, HostResult, LuauError};
pub use host_bridge::{
    FsEntry, FsStat, NoopHostBridge, PluginHostBridge, ProcessRunOutput, ProcessRunRequest,
    ThemeInfo,
};
pub use runtime::{
    ANNOTATE_INTERRUPT_BUDGET, ANNOTATE_WALL_CLOCK_BUDGET, MEMORY_LIMIT_BYTES,
    OPEN_INTERRUPT_BUDGET, PluginCandidate, PluginLoadOptions, PluginManager,
    RENDER_INTERRUPT_BUDGET,
};
pub use scope_watcher::{
    DEFAULT_MAX_RECURSIVE_DIRS, DEFAULT_SCOPE_DEBOUNCE, MAX_WATCHED_SCOPE_ROOTS, ScopeWatchSpec,
    ScopeWatcher,
};
pub use view_parse::{
    parse_panel_output, parse_simple_preview, parse_view_node, register_ui_module,
};
pub use watcher::{PluginWatcher, ReloadEvent};
