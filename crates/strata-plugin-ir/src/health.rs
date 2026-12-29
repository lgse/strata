// SPDX-License-Identifier: MIT

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::{
    manifest::{PluginManifest, PluginSource},
    messages::ExtraMessages,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "kebab-case")]
pub enum PluginHealth {
    Active,
    /// Plugin is disabled by user settings or bundled default, or plugins are switched off
    /// globally.
    Disabled,
    /// Manifest, script load, or runtime invocation failed; isolated from other plugins.
    Error {
        message: String,
        traceback: String,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginMetrics {
    pub opens: u64,
    pub renders: u64,
    pub actions: u64,
    #[serde(default)]
    pub annotations: u64,
    #[serde(default)]
    pub sidebar_refreshes: u64,
    #[serde(default)]
    pub search_queries: u64,
    pub reloads: u64,
    pub errors: u64,
    pub last_open_us: u64,
    pub last_render_us: u64,
    #[serde(default)]
    pub last_annotate_us: u64,
    #[serde(default)]
    pub last_sidebar_us: u64,
    #[serde(default)]
    pub last_search_us: u64,
}

impl PluginMetrics {
    /// Accumulates counters from a sibling worker VM (e.g., dual-kind preview + annotations plugins).
    pub fn merge_from(&mut self, other: &Self) {
        self.opens = self.opens.saturating_add(other.opens);
        self.renders = self.renders.saturating_add(other.renders);
        self.actions = self.actions.saturating_add(other.actions);
        self.annotations = self.annotations.saturating_add(other.annotations);
        self.sidebar_refreshes = self
            .sidebar_refreshes
            .saturating_add(other.sidebar_refreshes);
        self.search_queries = self.search_queries.saturating_add(other.search_queries);
        self.reloads = self.reloads.saturating_add(other.reloads);
        self.errors = self.errors.saturating_add(other.errors);
        self.last_open_us = self.last_open_us.max(other.last_open_us);
        self.last_render_us = self.last_render_us.max(other.last_render_us);
        self.last_annotate_us = self.last_annotate_us.max(other.last_annotate_us);
        self.last_sidebar_us = self.last_sidebar_us.max(other.last_sidebar_us);
        self.last_search_us = self.last_search_us.max(other.last_search_us);
    }
}

/// Snapshot describing a discovered plugin for Settings → Plugins and diagnostics.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PluginDescriptor {
    pub manifest: PluginManifest,
    pub source: PluginSource,
    pub dir: PathBuf,
    #[serde(skip)]
    pub messages: ExtraMessages,
    pub health: PluginHealth,
    pub metrics: PluginMetrics,
    /// Active merged settings (`manifest.defaults` overlaid with saved user overrides).
    #[serde(default)]
    pub settings: serde_json::Map<String, serde_json::Value>,
    pub enabled: bool,
    /// Effective `override_builtin` state (user override or manifest default).
    pub override_builtin: bool,
}

#[cfg(test)]
mod tests;
