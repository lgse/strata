// SPDX-License-Identifier: MIT

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::manifest::{PluginManifest, PluginSource};

/// Runtime health status of a discovered plugin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "kebab-case")]
pub enum PluginHealth {
    /// Plugin is enabled, loaded, and ready to handle previews.
    Active,
    /// Plugin is explicitly disabled by user settings or bundled default.
    Disabled,
    /// Manifest, script load, or runtime invocation failed; isolated from other plugins.
    Error { message: String, traceback: String },
}

/// Lifecycle and performance counters for a plugin instance.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginMetrics {
    pub opens: u64,
    pub renders: u64,
    pub actions: u64,
    pub reloads: u64,
    pub errors: u64,
    pub last_open_us: u64,
    pub last_render_us: u64,
}

/// Snapshot describing a discovered plugin for Settings → Plugins and diagnostics.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PluginDescriptor {
    pub manifest: PluginManifest,
    pub source: PluginSource,
    pub dir: PathBuf,
    pub health: PluginHealth,
    pub metrics: PluginMetrics,
    /// Active merged settings (`manifest.defaults` overlaid with saved user overrides).
    #[serde(default)]
    pub settings: serde_json::Map<String, serde_json::Value>,
    /// Effective enabled state.
    pub enabled: bool,
    /// Effective `override_builtin` state (user override or manifest default).
    pub override_builtin: bool,
}

#[cfg(test)]
mod tests;
