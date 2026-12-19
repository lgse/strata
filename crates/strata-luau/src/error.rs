// SPDX-License-Identifier: MIT

use std::path::PathBuf;

use strata_plugin_ir::ManifestError;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum LuauError {
    #[error("I/O error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error(transparent)]
    Manifest(#[from] ManifestError),

    #[error("plugin '{plugin_id}' is missing required capability '{capability}' for {api}")]
    CapabilityDenied {
        plugin_id: String,
        capability: String,
        api: String,
    },

    #[error("invalid UI value at {path}: {message}")]
    ViewNodeLowering { path: String, message: String },

    #[error("plugin '{plugin_id}' exceeded interrupt budget ({budget_ms}ms)")]
    InterruptTimeout { plugin_id: String, budget_ms: u64 },

    #[error("plugin '{plugin_id}' preview execution cancelled")]
    Cancelled { plugin_id: String },

    #[error("plugin '{plugin_id}' exceeded memory limit: {message}")]
    MemoryLimit { plugin_id: String, message: String },

    #[error("Luau runtime error in plugin '{plugin_id}': {message}")]
    Runtime {
        plugin_id: String,
        message: String,
        traceback: String,
    },

    #[error("plugin '{0}' not found")]
    PluginNotFound(String),

    #[error("plugin '{0}' is disabled")]
    PluginDisabled(String),

    #[error("plugin '{0}' has no active preview session")]
    NoActiveSession(String),

    #[error("host error: {0}")]
    Host(#[from] HostError),

    #[error("plugin watcher error: {0}")]
    Watcher(String),
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum HostError {
    #[error("unsupported host operation: {0}")]
    Unsupported(String),

    #[error("denied: {0}")]
    Denied(String),

    #[error("invalid argument: {0}")]
    InvalidArgument(String),

    #[error("not found: {0}")]
    NotFound(String),

    /// Operation was cancelled by the host (must not be swallowed by Luau `pcall`).
    #[error("cancelled")]
    Cancelled,

    #[error("{0}")]
    OperationFailed(String),
}

pub type HostResult<T> = Result<T, HostError>;
