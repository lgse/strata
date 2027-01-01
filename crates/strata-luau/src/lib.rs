// SPDX-License-Identifier: MIT

//! Sandboxed Luau plugin runtime for Strata.

#[cfg(feature = "luau")]
pub mod annotate_parse;
#[cfg(feature = "luau")]
pub mod api;
pub mod error;
#[cfg(feature = "luau")]
mod fs_scope;
pub mod host_bridge;
#[cfg(feature = "luau")]
pub mod json_decode;
#[cfg(feature = "luau")]
mod locales;
#[cfg(feature = "luau")]
pub mod runtime;
#[cfg(not(feature = "luau"))]
#[path = "runtime_stub.rs"]
pub mod runtime;
#[cfg(feature = "luau")]
pub mod scope_watcher;
#[cfg(not(feature = "luau"))]
#[path = "scope_watcher_stub.rs"]
pub mod scope_watcher;
#[cfg(feature = "luau")]
pub mod search_parse;
#[cfg(feature = "luau")]
pub mod sidebar_parse;
mod types;
#[cfg(feature = "luau")]
pub mod view_parse;
#[cfg(feature = "luau")]
pub mod watcher;
#[cfg(not(feature = "luau"))]
#[path = "watcher_stub.rs"]
pub mod watcher;

#[cfg(feature = "luau")]
pub use annotate_parse::parse_directory_annotation;
#[cfg(feature = "luau")]
pub use api::{
    MAX_PROCESS_RUNS_PER_ANNOTATE, MAX_UNIX_HTTP_CALLS_PER_HOOK, merge_config, to_lua_value,
};
pub use error::{HostError, HostResult, LuauError};
pub use host_bridge::{
    FsEntry, FsStat, NoopHostBridge, PluginHostBridge, ProcessRunOutput, ProcessRunRequest,
    ThemeInfo, UnixHttpGetRequest, UnixHttpResponse,
};
#[cfg(feature = "luau")]
pub use json_decode::{MAX_JSON_DEPTH, MAX_JSON_INPUT_BYTES, MAX_JSON_VALUES};
pub use runtime::{
    ANNOTATE_INTERRUPT_BUDGET, ANNOTATE_WALL_CLOCK_BUDGET, MEMORY_LIMIT_BYTES,
    OPEN_INTERRUPT_BUDGET, PluginCandidate, PluginLoadOptions, PluginManager,
    RENDER_INTERRUPT_BUDGET, SEARCH_INTERRUPT_BUDGET, SEARCH_WALL_CLOCK_BUDGET,
    SIDEBAR_INTERRUPT_BUDGET, SIDEBAR_WALL_CLOCK_BUDGET, check_plugin_dir, check_plugin_load,
};
pub use scope_watcher::{
    DEFAULT_MAX_RECURSIVE_DIRS, DEFAULT_SCOPE_DEBOUNCE, MAX_WATCHED_SCOPE_ROOTS, ScopeWatchSpec,
    ScopeWatcher,
};
#[cfg(feature = "luau")]
pub use search_parse::parse_search_response;
#[cfg(feature = "luau")]
pub use sidebar_parse::{parse_sidebar_action_result, parse_sidebar_snapshot};
#[cfg(feature = "luau")]
pub use view_parse::{
    parse_panel_output, parse_simple_preview, parse_view_node, register_ui_module,
};
pub use watcher::{PluginWatcher, ReloadEvent};
