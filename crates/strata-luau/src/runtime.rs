// SPDX-License-Identifier: MIT

pub(crate) mod budget;
mod check;
mod sandbox;
mod session;

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use mlua::Lua;
use strata_plugin_ir::manifest::MAX_MANIFEST_BYTES;
use strata_plugin_ir::{
    Capability, DirectoryAnnotateCtx, DirectoryAnnotation, ExtraMessages,
    MAX_ANNOTATE_INPUT_ENTRIES, PanelCtx, PanelPreview, PluginDescriptor, PluginFindStatus,
    PluginHealth, PluginKeyEvent, PluginKind, PluginManifest, PluginMetrics, PluginPreviewOutput,
    PluginSource, PreviewCtx, PreviewFileInfo, SearchResponse, SidebarActionCtx,
    SidebarActionResult, SidebarRefreshCtx, SidebarSnapshot,
};

use crate::api::{
    ApiContext, MAX_PROCESS_RUNS_PER_ANNOTATE, MAX_UNIX_HTTP_CALLS_PER_HOOK, ProcessRunLimiter,
    UnixHttpLimiter, merge_config,
};
use crate::error::LuauError;
use crate::fs_scope::FsScope;
use crate::host_bridge::PluginHostBridge;
use crate::locales;

pub use budget::{
    ANNOTATE_INTERRUPT_BUDGET, ANNOTATE_WALL_CLOCK_BUDGET, HostPauseGuard, InterruptBudget,
    SEARCH_INTERRUPT_BUDGET, SEARCH_WALL_CLOCK_BUDGET, SIDEBAR_INTERRUPT_BUDGET,
    SIDEBAR_WALL_CLOCK_BUDGET,
};
pub use check::{check_plugin_dir, check_plugin_load};
use sandbox::{VmFailure, spawn_plugin_vm};
use session::{
    AnnotateInvocation, SearchInvocation, SidebarActionInvocation, SidebarItemsInvocation,
    invoke_annotate_directory, invoke_can_preview, invoke_on_action, invoke_on_close,
    invoke_on_config_change, invoke_on_find, invoke_on_find_end, invoke_on_find_step,
    invoke_on_key, invoke_on_sidebar_action, invoke_open_preview, invoke_render_panel,
    invoke_search, invoke_sidebar_items, set_active_file,
};

pub const MEMORY_LIMIT_BYTES: usize = 32 * 1024 * 1024;
pub const RENDER_INTERRUPT_BUDGET: Duration = Duration::from_millis(50);
pub const OPEN_INTERRUPT_BUDGET: Duration = Duration::from_millis(2_000);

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

struct PluginInstance {
    manifest: PluginManifest,
    source: PluginSource,
    dir: PathBuf,
    messages: ExtraMessages,
    enabled: bool,
    granted: Option<BTreeSet<String>>,
    /// Stands in for a plugin whose manifest could not be read, so the stored choices of the
    /// plugin it turns out to be have not been applied yet.
    invalid_manifest: bool,
    override_builtin_override: Option<bool>,
    config_overrides: serde_json::Map<String, serde_json::Value>,
    shared_config: Arc<Mutex<serde_json::Map<String, serde_json::Value>>>,
    active_file: Arc<Mutex<Option<PreviewFileInfo>>>,
    fs_scope: Arc<FsScope>,
    process_run_limit: Arc<ProcessRunLimiter>,
    unix_http_limit: Arc<UnixHttpLimiter>,
    interrupt_budget: Arc<InterruptBudget>,
    lua: Option<Lua>,
    has_active_session: bool,
    health: PluginHealth,
    metrics: PluginMetrics,
}

impl PluginInstance {
    fn effective_override_builtin(&self) -> bool {
        self.override_builtin_override.unwrap_or_else(|| {
            self.manifest
                .preview
                .as_ref()
                .is_some_and(|p| p.override_builtin)
        })
    }

    fn effective_priority(&self) -> i32 {
        self.manifest.preview.as_ref().map_or(0, |p| p.priority)
    }

    fn merged_settings(&self) -> serde_json::Map<String, serde_json::Value> {
        merge_config(&self.manifest.defaults, &self.config_overrides)
    }

    fn descriptor(&self) -> PluginDescriptor {
        PluginDescriptor {
            manifest: self.manifest.clone(),
            source: self.source,
            dir: self.dir.clone(),
            messages: self.messages.clone(),
            health: self.health.clone(),
            metrics: self.metrics.clone(),
            settings: self.merged_settings(),
            enabled: self.enabled,
            override_builtin: self.effective_override_builtin(),
        }
    }

    fn record_failure(&mut self, failure: &VmFailure) {
        if matches!(failure, VmFailure::Cancelled) {
            return;
        }
        let (message, traceback) = failure.health_details();
        tracing::warn!(
            plugin_id = %self.manifest.id,
            error = %message,
            traceback = %traceback,
            "Luau plugin runtime error"
        );
        self.health = PluginHealth::Error { message, traceback };
        self.metrics.errors += 1;
        self.has_active_session = false;
        set_active_file(&self.active_file, None);
    }
}

pub struct PluginManager {
    host: Arc<dyn PluginHostBridge>,
    memory_limit: usize,
    render_budget: Duration,
    open_budget: Duration,
    annotate_budget: Duration,
    annotate_wall_clock_budget: Duration,
    sidebar_budget: Duration,
    sidebar_wall_clock_budget: Duration,
    search_budget: Duration,
    search_wall_clock_budget: Duration,
    manifests_only: bool,
    plugins: BTreeMap<String, PluginInstance>,
    discovery_options: BTreeMap<String, PluginLoadOptions>,
}

impl PluginManager {
    #[must_use]
    pub fn new(host: Arc<dyn PluginHostBridge>) -> Self {
        Self {
            host,
            memory_limit: MEMORY_LIMIT_BYTES,
            render_budget: RENDER_INTERRUPT_BUDGET,
            open_budget: OPEN_INTERRUPT_BUDGET,
            annotate_budget: ANNOTATE_INTERRUPT_BUDGET,
            annotate_wall_clock_budget: ANNOTATE_WALL_CLOCK_BUDGET,
            sidebar_budget: SIDEBAR_INTERRUPT_BUDGET,
            sidebar_wall_clock_budget: SIDEBAR_WALL_CLOCK_BUDGET,
            search_budget: SEARCH_INTERRUPT_BUDGET,
            search_wall_clock_budget: SEARCH_WALL_CLOCK_BUDGET,
            manifests_only: false,
            plugins: BTreeMap::new(),
            discovery_options: BTreeMap::new(),
        }
    }

    #[must_use]
    pub fn with_memory_limit(mut self, bytes: usize) -> Self {
        self.memory_limit = bytes;
        self
    }

    #[must_use]
    pub fn with_open_budget(mut self, budget: Duration) -> Self {
        self.open_budget = budget;
        self
    }

    #[must_use]
    pub fn with_annotate_budget(mut self, budget: Duration) -> Self {
        self.annotate_budget = budget;
        self
    }

    #[must_use]
    pub fn with_annotate_wall_clock_budget(mut self, budget: Duration) -> Self {
        self.annotate_wall_clock_budget = budget;
        self
    }

    #[must_use]
    pub fn with_sidebar_budget(mut self, budget: Duration) -> Self {
        self.sidebar_budget = budget;
        self
    }

    #[must_use]
    pub fn with_sidebar_wall_clock_budget(mut self, budget: Duration) -> Self {
        self.sidebar_wall_clock_budget = budget;
        self
    }

    #[must_use]
    pub fn with_search_budget(mut self, budget: Duration) -> Self {
        self.search_budget = budget;
        self
    }

    #[must_use]
    pub fn with_search_wall_clock_budget(mut self, budget: Duration) -> Self {
        self.search_wall_clock_budget = budget;
        self
    }

    /// Lists every plugin from its manifest without creating a VM, so no entry script and no
    /// hook ever runs, on discovery, reload, or re-enable alike. An enabled plugin then reports
    /// [`PluginHealth::Disabled`].
    #[must_use]
    pub fn with_manifests_only(mut self, manifests_only: bool) -> Self {
        self.manifests_only = manifests_only;
        self
    }

    /// An invalid manifest or entry script still records the plugin with
    /// [`PluginHealth::Error`] so Settings UI and diagnostics can inspect and reload it.
    pub fn load_plugin_dir(
        &mut self,
        dir: &Path,
        source: PluginSource,
        enabled: bool,
        config_overrides: serde_json::Map<String, serde_json::Value>,
    ) -> Result<String, LuauError> {
        self.load_plugin_dir_with_options(
            dir,
            source,
            PluginLoadOptions {
                enabled: Some(enabled),
                granted: None,
                override_builtin: None,
                config_overrides,
            },
        )
    }

    /// User plugins override bundled plugins when both share the same `manifest.id`.
    /// Invalid manifests and faulty scripts stay recorded in [`PluginHealth::Error`]
    /// and are collected in the returned error list without aborting discovery.
    pub fn discover_dirs(
        &mut self,
        roots: &[(PathBuf, PluginSource)],
        options_by_id: &BTreeMap<String, PluginLoadOptions>,
    ) -> Vec<LuauError> {
        self.discover_dirs_for_kind(None, roots, options_by_id)
    }

    /// Discovers plugins matching `kind_filter` across `roots`.
    ///
    /// Invalid manifests are recorded and returned only when `kind_filter` is `None` or
    /// `Some(PluginKind::Preview)` so sibling annotator/sidebar/search workers never duplicate
    /// broken-manifest diagnostics already owned by the primary worker. VMs are
    /// instantiated only for plugins declaring `kind_filter` when specified.
    pub fn discover_dirs_for_kind(
        &mut self,
        kind_filter: Option<PluginKind>,
        roots: &[(PathBuf, PluginSource)],
        options_by_id: &BTreeMap<String, PluginLoadOptions>,
    ) -> Vec<LuauError> {
        self.discovery_options.clone_from(options_by_id);
        let mut state =
            DiscoveryState::new(matches!(kind_filter, None | Some(PluginKind::Preview)));
        for (root, source) in roots {
            self.scan_discovery_root(root, *source, &mut state);
        }

        for (id, (dir, source, manifest)) in state.valid_candidates {
            if let Some(required_kind) = kind_filter
                && !manifest.has_kind(required_kind)
            {
                continue;
            }
            let opts = options_by_id.get(&id).cloned().unwrap_or_default();
            if let Err(err) = self.instantiate_manifest(manifest, &dir, source, opts) {
                state.errors.push(err);
            }
        }

        state.errors
    }

    fn scan_discovery_root(
        &mut self,
        root: &Path,
        source: PluginSource,
        state: &mut DiscoveryState,
    ) {
        if !root.is_dir() {
            return;
        }
        let subdirs = match collect_sorted_subdirs(root) {
            Ok(dirs) => dirs,
            Err(err) => {
                if state.record_invalid {
                    state.errors.push(err);
                }
                return;
            }
        };
        for plugin_dir in subdirs {
            let manifest_path = plugin_dir.join("manifest.toml");
            if !manifest_path.is_file() {
                continue;
            }
            match load_manifest_file(&manifest_path) {
                Ok(manifest) => state.insert_candidate(plugin_dir, source, manifest),
                Err(luau_err) if state.record_invalid => {
                    self.record_invalid_manifest(&plugin_dir, source, &luau_err.to_string());
                    state.errors.push(luau_err);
                }
                Err(_) => {}
            }
        }
    }

    pub fn reload_plugin(&mut self, id: &str) -> Result<(), LuauError> {
        self.close_preview(id);
        let Some(prev) = self.plugins.get(id) else {
            return Err(LuauError::PluginNotFound(id.to_owned()));
        };
        let dir = prev.dir.clone();
        let source = prev.source;
        let kept = (!prev.invalid_manifest).then(|| PluginLoadOptions {
            enabled: Some(prev.enabled),
            granted: prev.granted.clone(),
            override_builtin: prev.override_builtin_override,
            config_overrides: prev.config_overrides.clone(),
        });
        let prev_reloads = prev.metrics.reloads;
        let prev_errors = prev.metrics.errors;

        let manifest_path = dir.join("manifest.toml");
        let manifest = match load_manifest_file(&manifest_path) {
            Ok(m) => m,
            Err(err) => {
                if let Some(inst) = self.plugins.get_mut(id) {
                    inst.lua = None;
                    inst.has_active_session = false;
                    set_active_file(&inst.active_file, None);
                    inst.health = PluginHealth::Error {
                        message: err.to_string(),
                        traceback: String::new(),
                    };
                    inst.metrics.reloads = prev_reloads + 1;
                    inst.metrics.errors = prev_errors + 1;
                }
                tracing::warn!(
                    plugin_id = %id,
                    path = %manifest_path.display(),
                    error = %err,
                    "plugin manifest failed to reload"
                );
                return Err(err);
            }
        };

        let new_id = manifest.id.clone();
        if new_id != id {
            self.plugins.remove(id);
        }

        let opts = kept.unwrap_or_else(|| {
            let stored = self.discovery_options.get(&new_id);
            stored.cloned().unwrap_or_default()
        });
        let res = self.instantiate_manifest(manifest, &dir, source, opts);
        if let Some(inst) = self.plugins.get_mut(&new_id) {
            inst.metrics.reloads = prev_reloads + 1;
            inst.metrics.errors += prev_errors;
        }
        res.map(|_| ())
    }

    /// Turns a plugin on for whatever its loaded manifest declares, or off.
    pub fn set_enabled(&mut self, id: &str, enabled: bool) -> Result<(), LuauError> {
        let Some(inst) = self.plugins.get(id) else {
            return Err(LuauError::PluginNotFound(id.to_owned()));
        };
        let granted = inst.manifest.permissions();
        self.set_enabled_with_consent(id, enabled, granted)
    }

    /// Turns a plugin on or off. `granted` is what the user was shown when turning a user plugin
    /// on: if its manifest on disk asks for more by now, the plugin stays off.
    pub fn set_enabled_with_consent(
        &mut self,
        id: &str,
        enabled: bool,
        granted: BTreeSet<String>,
    ) -> Result<(), LuauError> {
        if !self.plugins.contains_key(id) {
            return Err(LuauError::PluginNotFound(id.to_owned()));
        }
        if !enabled {
            self.close_preview(id);
            if let Some(inst) = self.plugins.get_mut(id) {
                inst.enabled = false;
                inst.invalid_manifest = false;
                inst.lua = None;
                inst.health = PluginHealth::Disabled;
            }
            return Ok(());
        }

        if let Some(inst) = self.plugins.get_mut(id) {
            inst.enabled = true;
            inst.granted = Some(granted);
            inst.invalid_manifest = false;
        }
        self.reload_plugin(id)
    }

    pub fn set_override_builtin(
        &mut self,
        id: &str,
        override_builtin: Option<bool>,
    ) -> Result<(), LuauError> {
        let inst = self
            .plugins
            .get_mut(id)
            .ok_or_else(|| LuauError::PluginNotFound(id.to_owned()))?;
        inst.override_builtin_override = override_builtin;
        Ok(())
    }

    pub fn update_config(
        &mut self,
        id: &str,
        overrides: serde_json::Map<String, serde_json::Value>,
    ) -> Result<(), LuauError> {
        let budget = self.render_budget;
        let inst = self
            .plugins
            .get_mut(id)
            .ok_or_else(|| LuauError::PluginNotFound(id.to_owned()))?;
        inst.config_overrides = overrides;
        let merged = inst.merged_settings();
        {
            let mut cfg_guard = inst
                .shared_config
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *cfg_guard = merged.clone();
        }

        if inst.enabled
            && inst.has_active_session
            && matches!(inst.health, PluginHealth::Active)
            && let Some(lua) = inst.lua.as_ref()
            && let Err(failure) =
                invoke_on_config_change(lua, &inst.interrupt_budget, budget, &merged)
        {
            inst.record_failure(&failure);
            return Err(failure.into_luau_error(id));
        }
        Ok(())
    }

    /// Returns matching enabled, active preview plugin IDs sorted by
    /// `(effective_override_builtin desc, priority desc, id asc)`.
    #[must_use]
    pub fn matching_plugins(&self, file: &PreviewFileInfo) -> Vec<String> {
        self.matching_candidates(file)
            .into_iter()
            .map(|c| c.id)
            .collect()
    }

    /// Returns matching enabled, active preview plugin candidates sorted by
    /// `(effective_override_builtin desc, priority desc, id asc)`.
    #[must_use]
    pub fn matching_candidates(&self, file: &PreviewFileInfo) -> Vec<PluginCandidate> {
        let mut matches: Vec<PluginCandidate> = self
            .plugins
            .values()
            .filter(|inst| {
                inst.enabled
                    && matches!(inst.health, PluginHealth::Active)
                    && inst.manifest.has_kind(PluginKind::Preview)
                    && inst
                        .manifest
                        .preview
                        .as_ref()
                        .is_some_and(|m| m.matches(&file.name, &file.mime))
            })
            .map(|inst| PluginCandidate {
                id: inst.manifest.id.clone(),
                override_builtin: inst.effective_override_builtin(),
                priority: inst.effective_priority(),
            })
            .collect();

        matches.sort_by(|a, b| {
            (
                Reverse(a.override_builtin),
                Reverse(a.priority),
                a.id.as_str(),
            )
                .cmp(&(
                    Reverse(b.override_builtin),
                    Reverse(b.priority),
                    b.id.as_str(),
                ))
        });
        matches
    }

    /// Runs `M.can_preview(file)` with `strata.file` temporarily scoped to `file`.
    pub fn can_preview(&mut self, id: &str, file: &PreviewFileInfo) -> Result<bool, LuauError> {
        let budget = self.render_budget;
        let inst = self.active_instance_mut(id)?;
        let prev_file = inst
            .active_file
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        set_active_file(&inst.active_file, Some(file.clone()));

        let res = match inst.lua.as_ref() {
            Some(lua) => invoke_can_preview(lua, &inst.interrupt_budget, budget, file),
            None => Ok(false),
        };
        set_active_file(&inst.active_file, prev_file);

        match res {
            Ok(allowed) => Ok(allowed),
            Err(failure) => {
                inst.record_failure(&failure);
                Err(failure.into_luau_error(id))
            }
        }
    }

    /// Opens a file preview via Tier 2 (`M.open` + `M.render`) or Tier 1 (`M.preview`).
    pub fn open_preview(
        &mut self,
        id: &str,
        ctx: &PreviewCtx,
        cancel: Arc<AtomicBool>,
    ) -> Result<PluginPreviewOutput, LuauError> {
        self.close_preview(id);
        let open_budget = self.open_budget;
        let render_budget = self.render_budget;
        let inst = self.active_instance_mut(id)?;

        let mut merged_config = inst.merged_settings();
        for (k, v) in &ctx.config {
            merged_config.insert(k.clone(), v.clone());
        }
        {
            let mut cfg_guard = inst
                .shared_config
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *cfg_guard = merged_config.clone();
        }
        set_active_file(&inst.active_file, Some(ctx.file.clone()));

        let effective_ctx = PreviewCtx {
            file: ctx.file.clone(),
            config: merged_config,
            viewport: ctx.viewport.clone(),
        };

        let Some(lua) = inst.lua.as_ref() else {
            set_active_file(&inst.active_file, None);
            return Ok(PluginPreviewOutput::Fallback);
        };

        match invoke_open_preview(
            lua,
            &inst.interrupt_budget,
            open_budget,
            render_budget,
            &effective_ctx,
            cancel,
        ) {
            Ok((output, has_session, elapsed_us)) => {
                inst.has_active_session = has_session;
                if !has_session {
                    set_active_file(&inst.active_file, None);
                } else {
                    inst.metrics.opens += 1;
                    inst.metrics.last_open_us = elapsed_us;
                    if matches!(output, PluginPreviewOutput::Panel(_)) {
                        inst.metrics.renders += 1;
                    }
                }
                Ok(output)
            }
            Err(failure) => {
                if matches!(failure, VmFailure::Cancelled) {
                    inst.has_active_session = false;
                    set_active_file(&inst.active_file, None);
                } else {
                    inst.record_failure(&failure);
                }
                Err(failure.into_luau_error(id))
            }
        }
    }

    pub fn render_panel(&mut self, id: &str, ctx: &PanelCtx) -> Result<PanelPreview, LuauError> {
        let budget = self.render_budget;
        let inst = self.session_instance_mut(id)?;
        let effective_ctx = merge_panel_ctx(inst, ctx);
        let started = Instant::now();
        let Some(lua) = inst.lua.as_ref() else {
            return Err(LuauError::PluginDisabled(id.to_owned()));
        };
        match invoke_render_panel(lua, &inst.interrupt_budget, budget, &effective_ctx, None) {
            Ok(panel) => {
                inst.metrics.renders += 1;
                inst.metrics.last_render_us = started.elapsed().as_micros() as u64;
                Ok(panel)
            }
            Err(failure) => {
                inst.record_failure(&failure);
                Err(failure.into_luau_error(id))
            }
        }
    }

    pub fn on_action(
        &mut self,
        id: &str,
        action_id: &str,
        payload: serde_json::Value,
        ctx: &PanelCtx,
    ) -> Result<Option<PanelPreview>, LuauError> {
        let budget = self.render_budget;
        let inst = self.session_instance_mut(id)?;
        let effective_ctx = merge_panel_ctx(inst, ctx);
        let started = Instant::now();
        let Some(lua) = inst.lua.as_ref() else {
            return Err(LuauError::PluginDisabled(id.to_owned()));
        };
        match invoke_on_action(
            lua,
            &inst.interrupt_budget,
            budget,
            action_id,
            &payload,
            &effective_ctx,
        ) {
            Ok(panel) => {
                inst.metrics.actions += 1;
                if panel.is_some() {
                    inst.metrics.renders += 1;
                    inst.metrics.last_render_us = started.elapsed().as_micros() as u64;
                }
                Ok(panel)
            }
            Err(failure) => {
                inst.record_failure(&failure);
                Err(failure.into_luau_error(id))
            }
        }
    }

    pub fn on_key(
        &mut self,
        id: &str,
        event: &PluginKeyEvent,
        ctx: &PanelCtx,
    ) -> Result<(bool, Option<PanelPreview>), LuauError> {
        let budget = self.render_budget;
        let inst = self.session_instance_mut(id)?;
        let effective_ctx = merge_panel_ctx(inst, ctx);
        let Some(lua) = inst.lua.as_ref() else {
            return Err(LuauError::PluginDisabled(id.to_owned()));
        };
        match invoke_on_key(lua, &inst.interrupt_budget, budget, event, &effective_ctx) {
            Ok((consumed, panel)) => {
                if panel.is_some() {
                    inst.metrics.renders += 1;
                }
                Ok((consumed, panel))
            }
            Err(failure) => {
                inst.record_failure(&failure);
                Err(failure.into_luau_error(id))
            }
        }
    }

    pub fn on_find(
        &mut self,
        id: &str,
        query: &str,
        ctx: &PanelCtx,
    ) -> Result<(Option<PluginFindStatus>, Option<PanelPreview>), LuauError> {
        let budget = self.render_budget;
        let inst = self.session_instance_mut(id)?;
        let effective_ctx = merge_panel_ctx(inst, ctx);
        let Some(lua) = inst.lua.as_ref() else {
            return Err(LuauError::PluginDisabled(id.to_owned()));
        };
        match invoke_on_find(lua, &inst.interrupt_budget, budget, query, &effective_ctx) {
            Ok(res) => {
                if res.1.is_some() {
                    inst.metrics.renders += 1;
                }
                Ok(res)
            }
            Err(failure) => {
                inst.record_failure(&failure);
                Err(failure.into_luau_error(id))
            }
        }
    }

    pub fn on_find_step(
        &mut self,
        id: &str,
        forward: bool,
        ctx: &PanelCtx,
    ) -> Result<(Option<PluginFindStatus>, Option<PanelPreview>), LuauError> {
        let budget = self.render_budget;
        let inst = self.session_instance_mut(id)?;
        let effective_ctx = merge_panel_ctx(inst, ctx);
        let Some(lua) = inst.lua.as_ref() else {
            return Err(LuauError::PluginDisabled(id.to_owned()));
        };
        match invoke_on_find_step(lua, &inst.interrupt_budget, budget, forward, &effective_ctx) {
            Ok(res) => {
                if res.1.is_some() {
                    inst.metrics.renders += 1;
                }
                Ok(res)
            }
            Err(failure) => {
                inst.record_failure(&failure);
                Err(failure.into_luau_error(id))
            }
        }
    }

    pub fn on_find_end(
        &mut self,
        id: &str,
        ctx: &PanelCtx,
    ) -> Result<Option<PanelPreview>, LuauError> {
        let budget = self.render_budget;
        let inst = self.session_instance_mut(id)?;
        let effective_ctx = merge_panel_ctx(inst, ctx);
        let Some(lua) = inst.lua.as_ref() else {
            return Err(LuauError::PluginDisabled(id.to_owned()));
        };
        match invoke_on_find_end(lua, &inst.interrupt_budget, budget, &effective_ctx) {
            Ok(panel) => {
                if panel.is_some() {
                    inst.metrics.renders += 1;
                }
                Ok(panel)
            }
            Err(failure) => {
                inst.record_failure(&failure);
                Err(failure.into_luau_error(id))
            }
        }
    }

    pub fn annotate_directory(
        &mut self,
        id: &str,
        ctx: &DirectoryAnnotateCtx,
        cancel: Arc<AtomicBool>,
    ) -> Result<Option<DirectoryAnnotation>, LuauError> {
        let cpu_budget = self.annotate_budget;
        let wall_clock_budget = self.annotate_wall_clock_budget;
        let inst = self.active_instance_mut(id)?;
        if !inst.manifest.has_kind(PluginKind::Annotations) {
            return Ok(None);
        }

        let effective_ctx = build_annotate_ctx(inst, ctx);
        let Some(lua) = inst.lua.as_ref() else {
            return Ok(None);
        };
        let declared_columns: HashSet<&str> = inst
            .manifest
            .annotations
            .as_ref()
            .map(|a| a.columns.iter().map(|c| c.id.as_str()).collect())
            .unwrap_or_default();

        let _proc_guard = inst.process_run_limit.enter(MAX_PROCESS_RUNS_PER_ANNOTATE);
        let fs_scope = Arc::clone(&inst.fs_scope);
        let _reading = fs_scope.annotating(Path::new(&ctx.dir));
        let outcome = invoke_annotate_directory(
            lua,
            AnnotateInvocation {
                budget_tracker: &inst.interrupt_budget,
                cpu_budget,
                wall_clock_budget,
                ctx: &effective_ctx,
                declared_columns: &declared_columns,
                cancel,
            },
        );
        drop(_proc_guard);

        match outcome {
            Ok((annotation, elapsed_us)) => {
                inst.metrics.annotations += 1;
                inst.metrics.last_annotate_us = elapsed_us;
                Ok(annotation)
            }
            Err(failure) => {
                if !matches!(failure, VmFailure::Cancelled) {
                    inst.record_failure(&failure);
                }
                Err(failure.into_luau_error(id))
            }
        }
    }

    pub fn sidebar_items(
        &mut self,
        id: &str,
        ctx: &SidebarRefreshCtx,
        cancel: Arc<AtomicBool>,
    ) -> Result<Option<SidebarSnapshot>, LuauError> {
        let cpu_budget = self.sidebar_budget;
        let wall_clock_budget = self.sidebar_wall_clock_budget;
        let inst = self.active_instance_mut(id)?;
        if !inst.manifest.has_kind(PluginKind::Sidebar) {
            return Ok(None);
        }

        let Some(lua) = inst.lua.as_ref() else {
            return Ok(None);
        };
        let declared_sections: HashSet<&str> = inst
            .manifest
            .sidebar
            .as_ref()
            .map(|s| s.sections.iter().map(|sec| sec.id.as_str()).collect())
            .unwrap_or_default();
        let has_clipboard_cap = inst.manifest.has_capability(Capability::Clipboard);

        let _http_guard = inst.unix_http_limit.enter(MAX_UNIX_HTTP_CALLS_PER_HOOK);
        let outcome = invoke_sidebar_items(
            lua,
            SidebarItemsInvocation {
                budget_tracker: &inst.interrupt_budget,
                cpu_budget,
                wall_clock_budget,
                ctx,
                declared_sections: &declared_sections,
                has_clipboard_cap,
                cancel,
            },
        );
        drop(_http_guard);

        match outcome {
            Ok((snapshot, elapsed_us)) => {
                inst.metrics.sidebar_refreshes += 1;
                inst.metrics.last_sidebar_us = elapsed_us;
                Ok(snapshot)
            }
            Err(failure) => {
                if !matches!(failure, VmFailure::Cancelled) {
                    inst.record_failure(&failure);
                }
                Err(failure.into_luau_error(id))
            }
        }
    }

    pub fn search(
        &mut self,
        id: &str,
        query: &str,
        cancel: Arc<AtomicBool>,
    ) -> Result<Option<SearchResponse>, LuauError> {
        let cpu_budget = self.search_budget;
        let wall_clock_budget = self.search_wall_clock_budget;
        let inst = self.active_instance_mut(id)?;
        if !inst.manifest.has_kind(PluginKind::Search) {
            return Ok(None);
        }

        let merged_config = inst.merged_settings();
        {
            let mut cfg_guard = inst
                .shared_config
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *cfg_guard = merged_config;
        }

        let Some(lua) = inst.lua.as_ref() else {
            return Ok(None);
        };

        let _http_guard = inst.unix_http_limit.enter(MAX_UNIX_HTTP_CALLS_PER_HOOK);
        let outcome = invoke_search(
            lua,
            SearchInvocation {
                budget_tracker: &inst.interrupt_budget,
                cpu_budget,
                wall_clock_budget,
                query,
                cancel,
            },
        );
        drop(_http_guard);

        match outcome {
            Ok((response, elapsed_us)) => {
                inst.metrics.search_queries += 1;
                inst.metrics.last_search_us = elapsed_us;
                Ok(response)
            }
            Err(failure) => {
                if !matches!(failure, VmFailure::Cancelled) {
                    inst.record_failure(&failure);
                }
                Err(failure.into_luau_error(id))
            }
        }
    }

    pub fn on_sidebar_action(
        &mut self,
        id: &str,
        ctx: &SidebarActionCtx,
        cancel: Arc<AtomicBool>,
    ) -> Result<Option<SidebarActionResult>, LuauError> {
        let cpu_budget = self.sidebar_budget;
        let wall_clock_budget = self.sidebar_wall_clock_budget;
        let inst = self.active_instance_mut(id)?;
        if !inst.manifest.has_kind(PluginKind::Sidebar) {
            return Ok(None);
        }

        let Some(lua) = inst.lua.as_ref() else {
            return Ok(None);
        };
        let has_clipboard_cap = inst.manifest.has_capability(Capability::Clipboard);

        let _http_guard = inst.unix_http_limit.enter(MAX_UNIX_HTTP_CALLS_PER_HOOK);
        let outcome = invoke_on_sidebar_action(
            lua,
            SidebarActionInvocation {
                budget_tracker: &inst.interrupt_budget,
                cpu_budget,
                wall_clock_budget,
                ctx,
                has_clipboard_cap,
                cancel,
            },
        );
        drop(_http_guard);

        match outcome {
            Ok(result) => {
                inst.metrics.actions += 1;
                Ok(result)
            }
            Err(failure) => {
                if !matches!(failure, VmFailure::Cancelled) {
                    inst.record_failure(&failure);
                }
                Err(failure.into_luau_error(id))
            }
        }
    }

    pub fn close_preview(&mut self, id: &str) {
        let budget = self.render_budget;
        let Some(inst) = self.plugins.get_mut(id) else {
            return;
        };
        if inst.has_active_session
            && let Some(lua) = inst.lua.as_ref()
            && let Err(failure) = invoke_on_close(lua, &inst.interrupt_budget, budget)
        {
            inst.record_failure(&failure);
        }
        inst.has_active_session = false;
        set_active_file(&inst.active_file, None);
    }

    /// Returns descriptors for all discovered plugins (including disabled and errored ones).
    #[must_use]
    pub fn descriptors(&self) -> Vec<PluginDescriptor> {
        self.plugins
            .values()
            .map(PluginInstance::descriptor)
            .collect()
    }

    #[must_use]
    pub fn descriptor(&self, id: &str) -> Option<PluginDescriptor> {
        self.plugins.get(id).map(PluginInstance::descriptor)
    }

    #[must_use]
    pub fn plugin_id_for_path(&self, path: &Path) -> Option<String> {
        let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        for (id, inst) in &self.plugins {
            let root = std::fs::canonicalize(&inst.dir).unwrap_or_else(|_| inst.dir.clone());
            if canonical.starts_with(&root) {
                return Some(id.clone());
            }
        }
        None
    }

    fn load_plugin_dir_with_options(
        &mut self,
        dir: &Path,
        source: PluginSource,
        opts: PluginLoadOptions,
    ) -> Result<String, LuauError> {
        let manifest_path = dir.join("manifest.toml");
        let manifest = match load_manifest_file(&manifest_path) {
            Ok(m) => m,
            Err(luau_err) => {
                self.record_invalid_manifest(dir, source, &luau_err.to_string());
                return Err(luau_err);
            }
        };
        self.instantiate_manifest(manifest, dir, source, opts)
    }

    fn instantiate_manifest(
        &mut self,
        manifest: PluginManifest,
        dir: &Path,
        source: PluginSource,
        opts: PluginLoadOptions,
    ) -> Result<String, LuauError> {
        let id = manifest.id.clone();
        let enabled = match source {
            PluginSource::Bundled => opts.enabled.unwrap_or(manifest.default_enabled),
            PluginSource::User => {
                opts.enabled == Some(true)
                    && opts
                        .granted
                        .as_ref()
                        .is_none_or(|granted| manifest.permissions().is_subset(granted))
            }
        };
        let runs = enabled && !self.manifests_only;
        let messages = locales::read(dir);
        let merged = merge_config(&manifest.defaults, &opts.config_overrides);
        let shared_config = Arc::new(Mutex::new(merged));
        let active_file = Arc::new(Mutex::new(None));
        let fs_scope = Arc::new(FsScope::new(dir, Arc::clone(&active_file)));
        let process_run_limit = ProcessRunLimiter::new();
        let unix_http_limit = UnixHttpLimiter::new();
        let interrupt_budget = InterruptBudget::new();

        let mut instance = PluginInstance {
            manifest: manifest.clone(),
            source,
            dir: dir.to_path_buf(),
            messages: messages.clone(),
            enabled,
            granted: opts.granted,
            invalid_manifest: false,
            override_builtin_override: opts.override_builtin,
            config_overrides: opts.config_overrides,
            shared_config: Arc::clone(&shared_config),
            active_file: Arc::clone(&active_file),
            fs_scope: Arc::clone(&fs_scope),
            process_run_limit: Arc::clone(&process_run_limit),
            unix_http_limit: Arc::clone(&unix_http_limit),
            interrupt_budget: Arc::clone(&interrupt_budget),
            lua: None,
            has_active_session: false,
            health: if runs {
                PluginHealth::Active
            } else {
                PluginHealth::Disabled
            },
            metrics: PluginMetrics::default(),
        };

        if !runs {
            self.plugins.insert(id.clone(), instance);
            return Ok(id);
        }

        let api_ctx = ApiContext {
            plugin_id: Arc::from(id.as_str()),
            source,
            messages,
            capabilities: Arc::new(
                manifest
                    .capabilities
                    .iter()
                    .copied()
                    .collect::<HashSet<_>>(),
            ),
            config: shared_config,
            active_file,
            fs_scope,
            process_run_limit,
            unix_http_limit,
            host: Arc::clone(&self.host),
            interrupt_budget: Arc::clone(&interrupt_budget),
        };

        match spawn_plugin_vm(
            &manifest,
            dir,
            api_ctx,
            self.memory_limit,
            self.open_budget,
            &interrupt_budget,
        ) {
            Ok(lua) => {
                instance.lua = Some(lua);
                self.plugins.insert(id.clone(), instance);
                Ok(id)
            }
            Err(failure) => {
                instance.record_failure(&failure);
                self.plugins.insert(id.clone(), instance);
                Err(failure.into_luau_error(&id))
            }
        }
    }

    fn record_invalid_manifest(&mut self, dir: &Path, source: PluginSource, message: &str) {
        let fallback_id = dir
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("invalid-plugin")
            .to_owned();
        let manifest = PluginManifest {
            id: fallback_id.clone(),
            name: fallback_id.clone(),
            version: "0.0.0".to_owned(),
            api_version: 0,
            default_enabled: false,
            description: String::new(),
            category: None,
            topics: Vec::new(),
            entry: "init.luau".to_owned(),
            kinds: Vec::new(),
            capabilities: Vec::new(),
            preview: None,
            annotations: None,
            process: None,
            sidebar: None,
            unix_http: None,
            search: None,
            defaults: serde_json::Map::new(),
            settings_schema: Vec::new(),
        };
        tracing::warn!(
            plugin_dir = %dir.display(),
            error = %message,
            "invalid plugin manifest recorded in error state"
        );
        let active_file = Arc::new(Mutex::new(None));
        self.plugins.insert(
            fallback_id,
            PluginInstance {
                manifest,
                source,
                dir: dir.to_path_buf(),
                messages: ExtraMessages::default(),
                enabled: false,
                granted: None,
                invalid_manifest: true,
                override_builtin_override: None,
                config_overrides: serde_json::Map::new(),
                shared_config: Arc::new(Mutex::new(serde_json::Map::new())),
                fs_scope: Arc::new(FsScope::new(dir, Arc::clone(&active_file))),
                active_file,
                process_run_limit: ProcessRunLimiter::new(),
                unix_http_limit: UnixHttpLimiter::new(),
                interrupt_budget: InterruptBudget::new(),
                lua: None,
                has_active_session: false,
                health: PluginHealth::Error {
                    message: message.to_owned(),
                    traceback: String::new(),
                },
                metrics: PluginMetrics {
                    errors: 1,
                    ..PluginMetrics::default()
                },
            },
        );
    }

    fn active_instance_mut(&mut self, id: &str) -> Result<&mut PluginInstance, LuauError> {
        let inst = self
            .plugins
            .get_mut(id)
            .ok_or_else(|| LuauError::PluginNotFound(id.to_owned()))?;
        if !inst.enabled {
            return Err(LuauError::PluginDisabled(id.to_owned()));
        }
        if let PluginHealth::Error { message, traceback } = &inst.health {
            return Err(LuauError::Runtime {
                plugin_id: id.to_owned(),
                message: message.clone(),
                traceback: traceback.clone(),
            });
        }
        Ok(inst)
    }

    fn session_instance_mut(&mut self, id: &str) -> Result<&mut PluginInstance, LuauError> {
        let inst = self.active_instance_mut(id)?;
        if !inst.has_active_session {
            return Err(LuauError::NoActiveSession(id.to_owned()));
        }
        Ok(inst)
    }
}

struct DiscoveryState {
    record_invalid: bool,
    valid_candidates: BTreeMap<String, (PathBuf, PluginSource, PluginManifest)>,
    errors: Vec<LuauError>,
}

impl DiscoveryState {
    fn new(record_invalid: bool) -> Self {
        Self {
            record_invalid,
            valid_candidates: BTreeMap::new(),
            errors: Vec::new(),
        }
    }

    fn insert_candidate(&mut self, dir: PathBuf, source: PluginSource, manifest: PluginManifest) {
        let replace = self
            .valid_candidates
            .get(&manifest.id)
            .is_none_or(|(_, existing_src, _)| {
                source == PluginSource::User || *existing_src == PluginSource::Bundled
            });
        if replace {
            self.valid_candidates
                .insert(manifest.id.clone(), (dir, source, manifest));
        }
    }
}

fn merge_panel_ctx(inst: &PluginInstance, ctx: &PanelCtx) -> PanelCtx {
    let mut merged = inst.merged_settings();
    for (k, v) in &ctx.config {
        merged.insert(k.clone(), v.clone());
    }
    PanelCtx {
        viewport: ctx.viewport.clone(),
        config: merged,
        find_query: ctx.find_query.clone(),
        wrap: ctx.wrap,
    }
}

fn build_annotate_ctx(inst: &PluginInstance, ctx: &DirectoryAnnotateCtx) -> DirectoryAnnotateCtx {
    let mut merged_config = inst.merged_settings();
    for (k, v) in &ctx.config {
        merged_config.insert(k.clone(), v.clone());
    }
    {
        let mut cfg_guard = inst
            .shared_config
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *cfg_guard = merged_config.clone();
    }
    let (entries, entries_truncated) = if ctx.entries.len() > MAX_ANNOTATE_INPUT_ENTRIES {
        (ctx.entries[..MAX_ANNOTATE_INPUT_ENTRIES].to_vec(), true)
    } else {
        (ctx.entries.clone(), ctx.entries_truncated)
    };
    DirectoryAnnotateCtx {
        dir: ctx.dir.clone(),
        scope_root: ctx.scope_root.clone(),
        rel_dir: ctx.rel_dir.clone(),
        scope_epoch: ctx.scope_epoch,
        matched_children: ctx.matched_children.clone(),
        present_watch_paths: ctx.present_watch_paths.clone(),
        entries,
        entries_truncated,
        config: merged_config,
        trigger: ctx.trigger,
    }
}

pub(crate) fn load_manifest_file(path: &Path) -> Result<PluginManifest, LuauError> {
    let mut content = String::new();
    std::fs::File::open(path)
        .and_then(|file| {
            file.take(MAX_MANIFEST_BYTES as u64 + 1)
                .read_to_string(&mut content)
        })
        .map_err(|source| LuauError::Io {
            path: path.to_path_buf(),
            source,
        })?;
    PluginManifest::from_toml_str(&content).map_err(LuauError::Manifest)
}

fn collect_sorted_subdirs(root: &Path) -> Result<Vec<PathBuf>, LuauError> {
    let entries = std::fs::read_dir(root).map_err(|source| LuauError::Io {
        path: root.to_path_buf(),
        source,
    })?;
    let mut subdirs: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    subdirs.sort();
    Ok(subdirs)
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_annotations;
#[cfg(test)]
mod tests_search;
#[cfg(test)]
mod tests_sidebar;
