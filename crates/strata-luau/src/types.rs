// SPDX-License-Identifier: MIT

//! Shared constants and data types for the Luau runtime and its feature-disabled stubs.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::Duration;

pub const MEMORY_LIMIT_BYTES: usize = 32 * 1024 * 1024;
pub const RENDER_INTERRUPT_BUDGET: Duration = Duration::from_millis(50);
pub const OPEN_INTERRUPT_BUDGET: Duration = Duration::from_millis(2_000);
pub const ANNOTATE_INTERRUPT_BUDGET: Duration = Duration::from_millis(500);
pub const ANNOTATE_WALL_CLOCK_BUDGET: Duration = Duration::from_millis(10_000);
pub const SIDEBAR_INTERRUPT_BUDGET: Duration = Duration::from_millis(500);
pub const SIDEBAR_WALL_CLOCK_BUDGET: Duration = Duration::from_millis(8_000);
pub const SEARCH_INTERRUPT_BUDGET: Duration = Duration::from_millis(500);
pub const SEARCH_WALL_CLOCK_BUDGET: Duration = Duration::from_millis(8_000);

pub const DEFAULT_SCOPE_DEBOUNCE: Duration = Duration::from_millis(150);
/// Hard upper bound on simultaneously watched scope roots (LRU-evicted beyond this).
pub const MAX_WATCHED_SCOPE_ROOTS: usize = 16;
pub const DEFAULT_MAX_RECURSIVE_DIRS: usize = 256;

#[derive(Debug, Clone, Default)]
pub struct PluginLoadOptions {
    /// The stored choice. Without one a bundled plugin follows `manifest.default_enabled` and a
    /// user plugin stays off.
    pub enabled: Option<bool>,
    /// What the user allowed when they turned a user plugin on: it stays off while its manifest
    /// asks for a permission missing here. `None` takes the manifest as it is, for a caller
    /// that turns a plugin on itself.
    pub granted: Option<BTreeSet<String>>,
    /// Explicit `override_builtin` toggle (when `None`, falls back to manifest setting).
    pub override_builtin: Option<bool>,
    pub config_overrides: serde_json::Map<String, serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginCandidate {
    pub id: String,
    pub override_builtin: bool,
    pub priority: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReloadEvent {
    pub path: PathBuf,
    pub plugin_dir: Option<PathBuf>,
    pub plugin_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScopeWatchSpec {
    /// Canonical scope root identifier echoed back on invalidation.
    pub scope_root: PathBuf,
    /// Directories watched non-recursively (catches atomic file renames inside each dir).
    pub non_recursive_dirs: Vec<PathBuf>,
    /// Directory trees walked breadth-first up to `max_recursive_dirs` (catches nested subdirs).
    pub recursive_dirs: Vec<PathBuf>,
    /// File or directory prefixes whose changes invalidate `scope_root`.
    pub match_paths: Vec<PathBuf>,
    /// Hard cap on watched directories inside `recursive_dirs` for this scope (`0` = default 256).
    pub max_recursive_dirs: usize,
}
