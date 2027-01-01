// SPDX-License-Identifier: MIT

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicBool},
    time::Duration,
};

use strata_plugin_ir::{
    DirectoryAnnotateCtx, DirectoryAnnotation, PanelCtx, PanelPreview, PluginDescriptor,
    PluginFindStatus, PluginKeyEvent, PluginKind, PluginPreviewOutput, PluginSource, PreviewCtx,
    PreviewFileInfo, SearchResponse, SidebarActionCtx, SidebarActionResult, SidebarRefreshCtx,
    SidebarSnapshot,
};

pub use crate::types::{
    ANNOTATE_INTERRUPT_BUDGET, ANNOTATE_WALL_CLOCK_BUDGET, MEMORY_LIMIT_BYTES,
    OPEN_INTERRUPT_BUDGET, PluginCandidate, PluginLoadOptions, RENDER_INTERRUPT_BUDGET,
    SEARCH_INTERRUPT_BUDGET, SEARCH_WALL_CLOCK_BUDGET, SIDEBAR_INTERRUPT_BUDGET,
    SIDEBAR_WALL_CLOCK_BUDGET,
};
use crate::{error::LuauError, host_bridge::PluginHostBridge};

pub struct PluginManager;

impl PluginManager {
    #[must_use]
    pub fn new(_host: Arc<dyn PluginHostBridge>) -> Self {
        Self
    }

    #[must_use]
    pub fn with_memory_limit(self, _bytes: usize) -> Self {
        self
    }

    #[must_use]
    pub fn with_open_budget(self, _budget: Duration) -> Self {
        self
    }

    #[must_use]
    pub fn with_annotate_budget(self, _budget: Duration) -> Self {
        self
    }

    #[must_use]
    pub fn with_annotate_wall_clock_budget(self, _budget: Duration) -> Self {
        self
    }

    #[must_use]
    pub fn with_sidebar_budget(self, _budget: Duration) -> Self {
        self
    }

    #[must_use]
    pub fn with_sidebar_wall_clock_budget(self, _budget: Duration) -> Self {
        self
    }

    #[must_use]
    pub fn with_search_budget(self, _budget: Duration) -> Self {
        self
    }

    #[must_use]
    pub fn with_search_wall_clock_budget(self, _budget: Duration) -> Self {
        self
    }

    #[must_use]
    pub fn with_manifests_only(self, _manifests_only: bool) -> Self {
        self
    }

    pub fn load_plugin_dir(
        &mut self,
        dir: &Path,
        _source: PluginSource,
        _enabled: bool,
        _config_overrides: serde_json::Map<String, serde_json::Value>,
    ) -> Result<String, LuauError> {
        Err(LuauError::PluginDisabled(dir.display().to_string()))
    }

    pub fn discover_dirs(
        &mut self,
        _roots: &[(PathBuf, PluginSource)],
        _options_by_id: &BTreeMap<String, PluginLoadOptions>,
    ) -> Vec<LuauError> {
        Vec::new()
    }

    pub fn discover_dirs_for_kind(
        &mut self,
        _kind_filter: Option<PluginKind>,
        _roots: &[(PathBuf, PluginSource)],
        _options_by_id: &BTreeMap<String, PluginLoadOptions>,
    ) -> Vec<LuauError> {
        Vec::new()
    }

    pub fn reload_plugin(&mut self, id: &str) -> Result<(), LuauError> {
        Err(LuauError::PluginNotFound(id.to_owned()))
    }

    pub fn set_enabled(&mut self, id: &str, _enabled: bool) -> Result<(), LuauError> {
        Err(LuauError::PluginNotFound(id.to_owned()))
    }

    pub fn set_enabled_with_consent(
        &mut self,
        id: &str,
        _enabled: bool,
        _granted: BTreeSet<String>,
    ) -> Result<(), LuauError> {
        Err(LuauError::PluginNotFound(id.to_owned()))
    }

    pub fn set_override_builtin(
        &mut self,
        id: &str,
        _override_builtin: Option<bool>,
    ) -> Result<(), LuauError> {
        Err(LuauError::PluginNotFound(id.to_owned()))
    }

    pub fn update_config(
        &mut self,
        id: &str,
        _overrides: serde_json::Map<String, serde_json::Value>,
    ) -> Result<(), LuauError> {
        Err(LuauError::PluginNotFound(id.to_owned()))
    }

    #[must_use]
    pub fn matching_plugins(&self, _file: &PreviewFileInfo) -> Vec<String> {
        Vec::new()
    }

    #[must_use]
    pub fn matching_candidates(&self, _file: &PreviewFileInfo) -> Vec<PluginCandidate> {
        Vec::new()
    }

    pub fn can_preview(&mut self, _id: &str, _file: &PreviewFileInfo) -> Result<bool, LuauError> {
        Ok(false)
    }

    pub fn open_preview(
        &mut self,
        id: &str,
        _ctx: &PreviewCtx,
        _cancel: Arc<AtomicBool>,
    ) -> Result<PluginPreviewOutput, LuauError> {
        Err(LuauError::PluginDisabled(id.to_owned()))
    }

    pub fn render_panel(&mut self, id: &str, _ctx: &PanelCtx) -> Result<PanelPreview, LuauError> {
        Err(LuauError::PluginDisabled(id.to_owned()))
    }

    pub fn on_action(
        &mut self,
        id: &str,
        _action_id: &str,
        _payload: serde_json::Value,
        _ctx: &PanelCtx,
    ) -> Result<Option<PanelPreview>, LuauError> {
        Err(LuauError::PluginDisabled(id.to_owned()))
    }

    pub fn on_key(
        &mut self,
        id: &str,
        _event: &PluginKeyEvent,
        _ctx: &PanelCtx,
    ) -> Result<(bool, Option<PanelPreview>), LuauError> {
        Err(LuauError::PluginDisabled(id.to_owned()))
    }

    pub fn on_find(
        &mut self,
        id: &str,
        _query: &str,
        _ctx: &PanelCtx,
    ) -> Result<(Option<PluginFindStatus>, Option<PanelPreview>), LuauError> {
        Err(LuauError::PluginDisabled(id.to_owned()))
    }

    pub fn on_find_step(
        &mut self,
        id: &str,
        _forward: bool,
        _ctx: &PanelCtx,
    ) -> Result<(Option<PluginFindStatus>, Option<PanelPreview>), LuauError> {
        Err(LuauError::PluginDisabled(id.to_owned()))
    }

    pub fn on_find_end(
        &mut self,
        id: &str,
        _ctx: &PanelCtx,
    ) -> Result<Option<PanelPreview>, LuauError> {
        Err(LuauError::PluginDisabled(id.to_owned()))
    }

    pub fn annotate_directory(
        &mut self,
        _id: &str,
        _ctx: &DirectoryAnnotateCtx,
        _cancel: Arc<AtomicBool>,
    ) -> Result<Option<DirectoryAnnotation>, LuauError> {
        Ok(None)
    }

    pub fn sidebar_items(
        &mut self,
        _id: &str,
        _ctx: &SidebarRefreshCtx,
        _cancel: Arc<AtomicBool>,
    ) -> Result<Option<SidebarSnapshot>, LuauError> {
        Ok(None)
    }

    pub fn search(
        &mut self,
        _id: &str,
        _query: &str,
        _cancel: Arc<AtomicBool>,
    ) -> Result<Option<SearchResponse>, LuauError> {
        Ok(None)
    }

    pub fn on_sidebar_action(
        &mut self,
        id: &str,
        _ctx: &SidebarActionCtx,
        _cancel: Arc<AtomicBool>,
    ) -> Result<Option<SidebarActionResult>, LuauError> {
        Err(LuauError::PluginDisabled(id.to_owned()))
    }

    pub fn close_preview(&mut self, _id: &str) {}

    #[must_use]
    pub fn descriptors(&self) -> Vec<PluginDescriptor> {
        Vec::new()
    }

    #[must_use]
    pub fn descriptor(&self, _id: &str) -> Option<PluginDescriptor> {
        None
    }

    #[must_use]
    pub fn plugin_id_for_path(&self, _path: &Path) -> Option<String> {
        None
    }
}

pub fn check_plugin_dir(_dir: &Path) -> Vec<String> {
    vec!["Luau plugin support is disabled in this build.".to_owned()]
}

pub fn check_plugin_load(_dir: &Path) -> Vec<String> {
    vec!["Luau plugin support is disabled in this build.".to_owned()]
}
