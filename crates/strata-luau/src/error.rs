// SPDX-License-Identifier: MIT

use std::path::PathBuf;

use strata_plugin_ir::ManifestError;
use thiserror::Error;

/// Errors returned by the `strata-luau` plugin runtime.
#[derive(Debug, Error)]
pub enum LuauError {
    /// Failed to read a plugin file from disk.
    #[error("I/O error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    /// Failed to load or validate a plugin's `manifest.toml`.
    #[error(transparent)]
    Manifest(#[from] ManifestError),

    /// Plugin attempted to call a capability-gated host API without declaring it.
    #[error("plugin '{plugin_id}' is missing required capability '{capability}' for {api}")]
    CapabilityDenied {
        plugin_id: String,
        capability: String,
        api: String,
    },

    /// Failed to lower a Luau table/value into a declarative `ViewNode` or preview IR.
    #[error("invalid UI value at {path}: {message}")]
    ViewNodeLowering { path: String, message: String },

    /// Luau VM execution exceeded its wall-clock CPU interrupt budget.
    #[error("plugin '{plugin_id}' exceeded interrupt budget ({budget_ms}ms)")]
    InterruptTimeout { plugin_id: String, budget_ms: u64 },

    /// Luau preview execution was cancelled because the user navigated away.
    #[error("plugin '{plugin_id}' preview execution cancelled")]
    Cancelled { plugin_id: String },

    /// Luau VM exceeded its memory limit.
    #[error("plugin '{plugin_id}' exceeded memory limit: {message}")]
    MemoryLimit { plugin_id: String, message: String },

    /// Runtime error raised inside a Luau script or callback.
    #[error("Luau runtime error in plugin '{plugin_id}': {message}")]
    Runtime {
        plugin_id: String,
        message: String,
        traceback: String,
    },

    /// Requested plugin ID is not registered in [`crate::PluginManager`].
    #[error("plugin '{0}' not found")]
    PluginNotFound(String),

    /// Requested plugin is currently disabled.
    #[error("plugin '{0}' is disabled")]
    PluginDisabled(String),

    /// Operation required an open preview session on the plugin.
    #[error("plugin '{0}' has no active preview session")]
    NoActiveSession(String),

    /// Host bridge returned an error.
    #[error("host error: {0}")]
    Host(#[from] HostError),

    /// Filesystem watcher failed to initialize or watch a plugin root.
    #[error("plugin watcher error: {0}")]
    Watcher(String),
}

/// Errors returned by [`crate::PluginHostBridge`] implementations.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum HostError {
    /// Operation is not implemented by the active host bridge.
    #[error("unsupported host operation: {0}")]
    Unsupported(String),

    /// Operation was denied by host security policy (e.g. path scope or missing `bwrap`).
    #[error("denied: {0}")]
    Denied(String),

    /// Invalid argument passed from Luau into the host bridge.
    #[error("invalid argument: {0}")]
    InvalidArgument(String),

    /// Requested file or resource was not found.
    #[error("not found: {0}")]
    NotFound(String),

    /// Operation was cancelled by the host (must not be swallowed by Luau `pcall`).
    #[error("cancelled")]
    Cancelled,

    /// Operation failed in the underlying host service.
    #[error("{0}")]
    OperationFailed(String),
}

/// Convenience result alias for [`crate::PluginHostBridge`] methods.
pub type HostResult<T> = Result<T, HostError>;
