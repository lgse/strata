// SPDX-License-Identifier: MIT

//! Preview worker thread: owns the preview [`PluginManager`] and the [`PluginWatcher`].
//!
//! Results reach the UI thread only through `glib::MainContext::default().invoke(...)`; the
//! handler there wakes Rune with `AppHandle::update_if`.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use strata_desktop::settings::plugins::PluginsConfig;
use strata_luau::{LuauError, PluginLoadOptions, PluginManager, PluginWatcher, ReloadEvent};
use strata_plugin_ir::{
    Capability, PanelCtx, PanelPreview, PluginFindStatus, PluginKeyEvent, PluginKind,
    PluginManifest, PluginPreviewOutput, PluginSource, PreviewCtx, ProcessScope,
};
use strata_preview::sandbox::Cancellation;

use super::bridge::{ProcessPolicyContext, StrataHostBridge, TimerRegistry};
use super::images::{ImageDecodeScope, decode_panel_path_images, decode_simple_image};
use super::{DescriptorStore, PluginChange, PluginOpenOutcome, PluginSessionEvent};

const WATCHER_POLL_INTERVAL: Duration = Duration::from_millis(120);
/// Short debounce window coalescing bursty `notify` events during atomic saves.
const WATCHER_DEBOUNCE: Duration = Duration::from_millis(40);

pub(crate) enum WorkerCmd {
    ReloadAll {
        roots: Vec<(PathBuf, PluginSource)>,
        config: PluginsConfig,
        reply: Option<Sender<()>>,
    },
    ReloadPlugin {
        plugin_id: String,
    },
    SetEnabled {
        plugin_id: String,
        enabled: bool,
        granted: BTreeSet<String>,
    },
    SetOverrideBuiltin {
        plugin_id: String,
        override_builtin: Option<bool>,
    },
    SetSetting {
        plugin_id: String,
        overrides: serde_json::Map<String, serde_json::Value>,
    },
    ResetSettings {
        plugin_id: String,
    },
    OpenPreview {
        session_id: u64,
        plugin_id: String,
        ctx: Box<PreviewCtx>,
        cancel: Arc<AtomicBool>,
    },
    Action {
        session_id: u64,
        plugin_id: String,
        action_id: String,
        payload: serde_json::Value,
        panel_ctx: Box<PanelCtx>,
    },
    Key {
        session_id: u64,
        plugin_id: String,
        event: PluginKeyEvent,
        panel_ctx: Box<PanelCtx>,
    },
    Find {
        session_id: u64,
        plugin_id: String,
        query: String,
        panel_ctx: Box<PanelCtx>,
    },
    FindStep {
        session_id: u64,
        plugin_id: String,
        forward: bool,
        panel_ctx: Box<PanelCtx>,
    },
    FindEnd {
        session_id: u64,
        plugin_id: String,
        panel_ctx: Box<PanelCtx>,
    },
    Render {
        session_id: u64,
        plugin_id: String,
        panel_ctx: Box<PanelCtx>,
    },
    CloseSession {
        session_id: u64,
        plugin_id: String,
    },
    SetGloballyEnabled(bool),
    #[cfg(test)]
    PollWatcher,
    /// Answered once every command sent before it has been handled.
    #[cfg(test)]
    Barrier(Sender<()>),
    WakeTimers,
    Shutdown,
}

pub(crate) enum WorkerEvent {
    Change(PluginChange),
    /// Descriptors were published again and no listener has anything to act on.
    Wake,
    /// Change originated from `PluginWatcher` on disk; `PluginService` forwards reload to
    /// annotator and sidebar workers.
    WatcherChange(PluginChange),
    /// File edit under a non-preview plugin directory (annotations and/or sidebar); forwarded
    /// without touching preview sessions or triggering `needs_rediscover`.
    NonPreviewReloaded {
        plugin_id: String,
    },
    OpenFinished {
        session_id: u64,
        plugin_id: String,
        outcome: PluginOpenOutcome,
        health_changed: bool,
    },
    Session {
        session_id: u64,
        plugin_id: String,
        event: PluginSessionEvent,
        health_changed: bool,
    },
}

pub(crate) fn load_options_from_config(
    config: &PluginsConfig,
) -> BTreeMap<String, PluginLoadOptions> {
    let mut map = BTreeMap::new();
    for (id, stored) in &config.plugins {
        let mut overrides = serde_json::Map::new();
        for (k, v) in &stored.settings {
            overrides.insert(k.clone(), v.clone());
        }
        map.insert(
            id.clone(),
            PluginLoadOptions {
                enabled: stored.enabled,
                granted: Some(stored.granted.clone()),
                override_builtin: stored.override_builtin,
                config_overrides: overrides,
            },
        );
    }
    map
}

pub(crate) struct WorkerInit {
    pub(crate) service_id: u64,
    pub(crate) bridge: Arc<StrataHostBridge>,
    pub(crate) timers: Arc<TimerRegistry>,
    pub(crate) descriptors: Arc<DescriptorStore>,
    pub(crate) roots: Vec<(PathBuf, PluginSource)>,
    pub(crate) user_dir: PathBuf,
    pub(crate) config: PluginsConfig,
    pub(crate) enable_watcher: bool,
    pub(crate) globally_enabled: bool,
    pub(crate) deliver: Arc<dyn Fn(u64, WorkerEvent) + Send + Sync>,
}

/// A manager for preview plugins. With plugins switched off globally it only lists manifests, so
/// no entry script, hook, or timer of any plugin runs.
fn preview_manager(bridge: &Arc<StrataHostBridge>, globally_enabled: bool) -> PluginManager {
    PluginManager::new(Arc::clone(bridge) as Arc<dyn strata_luau::PluginHostBridge>)
        .with_manifests_only(!globally_enabled)
}

pub(crate) fn spawn_worker(init: WorkerInit) -> (Sender<WorkerCmd>, Option<JoinHandle<()>>) {
    let (tx, rx) = mpsc::channel();
    let wake_tx = tx.clone();
    init.timers.set_waker(Arc::new(move || {
        let _ = wake_tx.send(WorkerCmd::WakeTimers);
    }));
    let handle = thread::Builder::new()
        .name("strata-luau-worker".to_owned())
        .spawn(move || {
            let mut worker = WorkerState::new(init);
            worker.discover_initial();
            worker.run(rx);
        })
        .inspect_err(|err| tracing::warn!(%err, "failed to spawn Luau plugin worker thread"))
        .ok();
    (tx, handle)
}

struct ActiveSession {
    session_id: u64,
    active_file: PathBuf,
    last_panel_ctx: PanelCtx,
}

struct OpenRequest<'a> {
    session_id: u64,
    plugin_id: &'a str,
    plugin_name: String,
    ctx: &'a PreviewCtx,
    cancel: Arc<AtomicBool>,
}

struct PanelHookOutcome {
    result: Result<Option<PanelPreview>, LuauError>,
    find_status: Option<PluginFindStatus>,
    update_find_status: bool,
}

struct WorkerState {
    service_id: u64,
    manager: PluginManager,
    bridge: Arc<StrataHostBridge>,
    timers: Arc<TimerRegistry>,
    descriptors: Arc<DescriptorStore>,
    roots: Vec<(PathBuf, PluginSource)>,
    user_dir: PathBuf,
    config: PluginsConfig,
    enable_watcher: bool,
    globally_enabled: bool,
    watcher: Option<PluginWatcher>,
    watcher_dir_id: Option<(u64, u64)>,
    pending_reload_events: Vec<ReloadEvent>,
    pending_reload_since: Option<Instant>,
    active_sessions: HashMap<String, ActiveSession>,
    deliver: Arc<dyn Fn(u64, WorkerEvent) + Send + Sync>,
}

impl WorkerState {
    fn new(init: WorkerInit) -> Self {
        let (watcher, watcher_dir_id) = if init.enable_watcher {
            start_watcher_with_id(&init.user_dir)
        } else {
            (None, None)
        };
        Self {
            service_id: init.service_id,
            manager: preview_manager(&init.bridge, init.globally_enabled),
            bridge: init.bridge,
            timers: init.timers,
            descriptors: init.descriptors,
            roots: init.roots,
            user_dir: init.user_dir,
            config: init.config,
            enable_watcher: init.enable_watcher,
            globally_enabled: init.globally_enabled,
            watcher,
            watcher_dir_id,
            pending_reload_events: Vec::new(),
            pending_reload_since: None,
            active_sessions: HashMap::new(),
            deliver: init.deliver,
        }
    }

    /// The worker's first job, on its own thread. The service lists no preview plugin until this
    /// has published, so starting the service waits for no plugin directory and no entry script.
    fn discover_initial(&mut self) {
        self.load_all();
        // Published even with no plugin, and then without a word: the store counts the workers
        // that have looked.
        self.publish_descriptors();
        if !self.manager.descriptors().is_empty() {
            self.emit(WorkerEvent::Change(PluginChange::ReloadedAll));
        }
    }

    fn run(&mut self, rx: Receiver<WorkerCmd>) {
        loop {
            let timeout = self.compute_wait_timeout();
            match rx.recv_timeout(timeout) {
                Ok(WorkerCmd::Shutdown) => {
                    self.shutdown_all_sessions();
                    break;
                }
                Ok(cmd) => {
                    self.handle_cmd(cmd);
                    while let Ok(next) = rx.try_recv() {
                        if matches!(next, WorkerCmd::Shutdown) {
                            self.shutdown_all_sessions();
                            return;
                        }
                        self.handle_cmd(next);
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    self.shutdown_all_sessions();
                    break;
                }
            }
            self.process_due_timers();
            self.poll_watcher_events(false);
        }
    }

    fn compute_wait_timeout(&self) -> Duration {
        let now = Instant::now();
        let mut wait = WATCHER_POLL_INTERVAL;
        if let Some(since) = self.pending_reload_since {
            let rem = WATCHER_DEBOUNCE.saturating_sub(now.saturating_duration_since(since));
            wait = wait.min(rem);
        }
        if let Some(timer_wait) = self.timers.next_wait(now) {
            wait = wait.min(timer_wait);
        }
        wait
    }

    fn clear_plugin_session_state(&mut self, plugin_id: &str) {
        self.active_sessions.remove(plugin_id);
        self.timers.clear_for_plugin(plugin_id);
        self.bridge.set_active_file(plugin_id, None);
    }

    fn shutdown_all_sessions(&mut self) {
        self.timers.clear_all();
        self.bridge.clear_all_active_files();
        let ids: Vec<String> = self.active_sessions.keys().cloned().collect();
        self.active_sessions.clear();
        for id in ids {
            self.manager.close_preview(&id);
        }
    }

    fn emit(&self, event: WorkerEvent) {
        (self.deliver)(self.service_id, event);
    }

    fn publish_descriptors(&self) {
        self.descriptors.update_preview(self.manager.descriptors());
    }

    fn image_scope_for(&self, plugin_id: &str, active_file: Option<&Path>) -> ImageDecodeScope {
        let desc = self.manager.descriptor(plugin_id);
        let has_fs_cap = desc
            .as_ref()
            .is_some_and(|d| d.manifest.capabilities.contains(&Capability::Fs));
        let plugin_dir = desc.map(|d| d.dir);
        ImageDecodeScope {
            has_fs_cap,
            active_file: active_file.map(Path::to_path_buf),
            plugin_dir,
        }
    }

    fn handle_cmd(&mut self, cmd: WorkerCmd) {
        match cmd {
            WorkerCmd::ReloadAll { .. }
            | WorkerCmd::ReloadPlugin { .. }
            | WorkerCmd::SetEnabled { .. }
            | WorkerCmd::SetOverrideBuiltin { .. }
            | WorkerCmd::SetSetting { .. }
            | WorkerCmd::ResetSettings { .. }
            | WorkerCmd::SetGloballyEnabled(_) => self.handle_control_cmd(cmd),
            WorkerCmd::OpenPreview { .. }
            | WorkerCmd::Action { .. }
            | WorkerCmd::Key { .. }
            | WorkerCmd::Find { .. }
            | WorkerCmd::FindStep { .. }
            | WorkerCmd::FindEnd { .. }
            | WorkerCmd::Render { .. }
            | WorkerCmd::CloseSession { .. } => self.handle_session_cmd(cmd),
            #[cfg(test)]
            WorkerCmd::PollWatcher => self.poll_watcher_events(true),
            #[cfg(test)]
            WorkerCmd::Barrier(reply) => {
                let _ = reply.send(());
            }
            WorkerCmd::WakeTimers | WorkerCmd::Shutdown => {}
        }
    }

    fn handle_control_cmd(&mut self, cmd: WorkerCmd) {
        match cmd {
            WorkerCmd::ReloadAll {
                roots,
                config,
                reply,
            } => {
                self.roots = roots;
                self.config = config;
                self.rediscover_all();
                self.sync_watcher_handle();
                self.emit(WorkerEvent::Change(PluginChange::ReloadedAll));
                if let Some(tx) = reply {
                    let _ = tx.send(());
                }
            }
            WorkerCmd::ReloadPlugin { plugin_id } => self.handle_reload_plugin(&plugin_id),
            WorkerCmd::SetEnabled {
                plugin_id,
                enabled,
                granted,
            } => self.handle_set_enabled(&plugin_id, enabled, granted),
            WorkerCmd::SetOverrideBuiltin {
                plugin_id,
                override_builtin,
            } => self.handle_set_override_builtin(&plugin_id, override_builtin),
            WorkerCmd::SetSetting {
                plugin_id,
                overrides,
            } => self.handle_update_config(&plugin_id, overrides),
            WorkerCmd::ResetSettings { plugin_id } => {
                self.handle_reset_settings(&plugin_id);
            }
            WorkerCmd::SetGloballyEnabled(enabled) => self.handle_set_globally_enabled(enabled),
            _ => {}
        }
    }

    /// Switching plugins off drops every VM and keeps the manifests listed; switching them back
    /// on runs the entry scripts again. Off is reported by a wake alone: a `PluginChange` heard
    /// while plugins are off makes a window that shows a plugin preview replace it a second time.
    fn handle_set_globally_enabled(&mut self, enabled: bool) {
        if self.globally_enabled == enabled {
            return;
        }
        self.globally_enabled = enabled;
        self.rediscover_all();
        self.emit(if enabled {
            WorkerEvent::Change(PluginChange::ReloadedAll)
        } else {
            WorkerEvent::Wake
        });
    }

    fn handle_session_cmd(&mut self, cmd: WorkerCmd) {
        match cmd {
            WorkerCmd::OpenPreview {
                session_id,
                plugin_id,
                ctx,
                cancel,
            } => self.handle_open_preview(session_id, &plugin_id, &ctx, cancel),
            WorkerCmd::Action {
                session_id,
                plugin_id,
                action_id,
                payload,
                panel_ctx,
            } => self.handle_action(session_id, &plugin_id, (&action_id, payload), &panel_ctx),
            WorkerCmd::Key {
                session_id,
                plugin_id,
                event,
                panel_ctx,
            } => self.handle_key(session_id, &plugin_id, &event, &panel_ctx),
            WorkerCmd::Find {
                session_id,
                plugin_id,
                query,
                panel_ctx,
            } => self.handle_find(session_id, &plugin_id, &query, &panel_ctx),
            WorkerCmd::FindStep {
                session_id,
                plugin_id,
                forward,
                panel_ctx,
            } => self.handle_find_step(session_id, &plugin_id, forward, &panel_ctx),
            WorkerCmd::FindEnd {
                session_id,
                plugin_id,
                panel_ctx,
            } => self.handle_find_end(session_id, &plugin_id, &panel_ctx),
            WorkerCmd::Render {
                session_id,
                plugin_id,
                panel_ctx,
            } => self.handle_render(session_id, &plugin_id, &panel_ctx),
            WorkerCmd::CloseSession {
                session_id,
                plugin_id,
            } => self.handle_close_session(session_id, &plugin_id),
            _ => {}
        }
    }

    fn rediscover_all(&mut self) {
        self.load_all();
        self.publish_descriptors();
    }

    fn load_all(&mut self) {
        self.shutdown_all_sessions();
        self.bridge.clear_all_process_policies();
        let mut fresh = preview_manager(&self.bridge, self.globally_enabled);
        let opts = load_options_from_config(&self.config);
        let errs = fresh.discover_dirs_for_kind(Some(PluginKind::Preview), &self.roots, &opts);
        for err in errs {
            tracing::warn!(%err, "plugin discovery issue");
        }
        self.manager = fresh;
        sync_bridge_process_policies(&self.bridge, &self.manager);
    }

    fn sync_watcher_handle(&mut self) {
        if !self.enable_watcher {
            return;
        }
        let current_id = dir_identity(&self.user_dir);
        if current_id != self.watcher_dir_id {
            self.watcher = None;
            self.watcher_dir_id = None;
            self.pending_reload_events.clear();
            self.pending_reload_since = None;
            if current_id.is_some() {
                let (watcher, id) = start_watcher_with_id(&self.user_dir);
                self.watcher = watcher;
                self.watcher_dir_id = id;
            }
        }
    }

    fn reconcile_watcher_dir(&mut self) -> bool {
        if !self.enable_watcher {
            return false;
        }
        let current_id = dir_identity(&self.user_dir);
        if current_id == self.watcher_dir_id {
            return false;
        }
        self.watcher = None;
        self.watcher_dir_id = None;
        self.pending_reload_events.clear();
        self.pending_reload_since = None;
        if current_id.is_some() {
            let (watcher, id) = start_watcher_with_id(&self.user_dir);
            self.watcher = watcher;
            self.watcher_dir_id = id;
        }
        self.rediscover_all();
        self.emit(WorkerEvent::WatcherChange(PluginChange::ReloadedAll));
        true
    }

    fn handle_reload_plugin(&mut self, plugin_id: &str) {
        self.clear_plugin_session_state(plugin_id);
        self.bridge.set_process_policy(plugin_id, None);
        match self.manager.reload_plugin(plugin_id) {
            Ok(()) => {}
            Err(LuauError::PluginNotFound(_)) => return,
            Err(err) => {
                tracing::warn!(plugin_id = %plugin_id, %err, "plugin reload failed");
            }
        }
        sync_plugin_process_policy(&self.bridge, &self.manager, plugin_id);
        self.publish_descriptors();
        self.emit(WorkerEvent::Change(PluginChange::PluginReloaded {
            plugin_id: plugin_id.to_owned(),
        }));
    }

    fn handle_set_enabled(&mut self, plugin_id: &str, enabled: bool, granted: BTreeSet<String>) {
        self.config.set_enabled(plugin_id, enabled, granted.clone());
        if !enabled {
            self.clear_plugin_session_state(plugin_id);
        }
        self.bridge.set_process_policy(plugin_id, None);
        match self
            .manager
            .set_enabled_with_consent(plugin_id, enabled, granted)
        {
            Ok(()) => {}
            Err(LuauError::PluginNotFound(_)) => return,
            Err(err) => {
                tracing::warn!(plugin_id = %plugin_id, enabled, %err, "plugin enable toggle failed");
            }
        }
        if enabled {
            sync_plugin_process_policy(&self.bridge, &self.manager, plugin_id);
        }
        self.publish_descriptors();
        self.emit(WorkerEvent::Change(PluginChange::EnabledChanged {
            plugin_id: plugin_id.to_owned(),
            enabled,
        }));
    }

    fn handle_set_override_builtin(&mut self, plugin_id: &str, override_builtin: Option<bool>) {
        if let Some(flag) = override_builtin {
            self.config.set_override_builtin(plugin_id, flag);
        }
        match self
            .manager
            .set_override_builtin(plugin_id, override_builtin)
        {
            Ok(()) => {}
            Err(LuauError::PluginNotFound(_)) => return,
            Err(err) => {
                tracing::warn!(plugin_id = %plugin_id, %err, "plugin override_builtin update failed");
            }
        }
        let effective = self
            .manager
            .descriptor(plugin_id)
            .is_some_and(|d| d.override_builtin);
        self.publish_descriptors();
        self.emit(WorkerEvent::Change(PluginChange::OverrideBuiltinChanged {
            plugin_id: plugin_id.to_owned(),
            override_builtin: effective,
        }));
    }

    fn handle_update_config(
        &mut self,
        plugin_id: &str,
        overrides: serde_json::Map<String, serde_json::Value>,
    ) {
        let entry = self.config.plugins.entry(plugin_id.to_owned()).or_default();
        entry.settings = overrides
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        self.apply_config_update(plugin_id, overrides);
    }

    fn handle_reset_settings(&mut self, plugin_id: &str) {
        self.config.reset_plugin_settings(plugin_id);
        self.apply_config_update(plugin_id, serde_json::Map::new());
    }

    fn apply_config_update(
        &mut self,
        plugin_id: &str,
        overrides: serde_json::Map<String, serde_json::Value>,
    ) {
        let err = match self.manager.update_config(plugin_id, overrides) {
            Ok(()) => None,
            Err(LuauError::PluginNotFound(_)) => return,
            Err(err) => Some(err),
        };
        self.publish_descriptors();
        if let Some(err) = err {
            tracing::warn!(plugin_id = %plugin_id, %err, "plugin on_config_change failed");
            let prev = self.active_sessions.get(plugin_id).map(|s| s.session_id);
            self.clear_plugin_session_state(plugin_id);
            if let Some(session_id) = prev {
                let (message, traceback) = error_details(&err);
                self.emit(WorkerEvent::Session {
                    session_id,
                    plugin_id: plugin_id.to_owned(),
                    event: PluginSessionEvent::Error { message, traceback },
                    health_changed: true,
                });
            }
        }
        self.emit(WorkerEvent::Change(PluginChange::ConfigChanged {
            plugin_id: plugin_id.to_owned(),
        }));
    }

    fn handle_open_preview(
        &mut self,
        session_id: u64,
        plugin_id: &str,
        ctx: &PreviewCtx,
        cancel: Arc<AtomicBool>,
    ) {
        if cancel.load(Ordering::Acquire) {
            self.emit_open(session_id, plugin_id, PluginOpenOutcome::Cancelled, false);
            return;
        }
        self.clear_plugin_session_state(plugin_id);
        self.bridge
            .set_active_file(plugin_id, Some(Path::new(&ctx.file.path)));
        let _cancel_guard = self
            .bridge
            .push_cancel(Cancellation::from(Arc::clone(&cancel)));
        let plugin_name = self
            .manager
            .descriptor(plugin_id)
            .map_or_else(|| plugin_id.to_owned(), |d| d.manifest.name);
        let req = OpenRequest {
            session_id,
            plugin_id,
            plugin_name,
            ctx,
            cancel,
        };
        if !self.check_can_preview(&req) {
            return;
        }
        let result = self
            .manager
            .open_preview(req.plugin_id, req.ctx, Arc::clone(&req.cancel));
        self.finish_open_preview(req, result);
    }

    fn check_can_preview(&mut self, req: &OpenRequest<'_>) -> bool {
        match self.manager.can_preview(req.plugin_id, &req.ctx.file) {
            Ok(false) => {
                self.clear_plugin_session_state(req.plugin_id);
                self.emit_open(
                    req.session_id,
                    req.plugin_id,
                    PluginOpenOutcome::Fallback,
                    false,
                );
                false
            }
            Err(LuauError::Cancelled { .. }) => {
                self.clear_plugin_session_state(req.plugin_id);
                self.emit_open(
                    req.session_id,
                    req.plugin_id,
                    PluginOpenOutcome::Cancelled,
                    false,
                );
                false
            }
            Err(err) => {
                self.clear_plugin_session_state(req.plugin_id);
                let (message, traceback) = error_details(&err);
                self.publish_descriptors();
                self.emit_open(
                    req.session_id,
                    req.plugin_id,
                    PluginOpenOutcome::Error {
                        plugin_name: req.plugin_name.clone(),
                        message,
                        traceback,
                    },
                    true,
                );
                false
            }
            Ok(true) if req.cancel.load(Ordering::Acquire) => {
                self.clear_plugin_session_state(req.plugin_id);
                self.emit_open(
                    req.session_id,
                    req.plugin_id,
                    PluginOpenOutcome::Cancelled,
                    false,
                );
                false
            }
            Ok(true) => true,
        }
    }

    fn finish_open_preview(
        &mut self,
        req: OpenRequest<'_>,
        result: Result<PluginPreviewOutput, LuauError>,
    ) {
        match result {
            Ok(PluginPreviewOutput::Fallback) => {
                self.clear_plugin_session_state(req.plugin_id);
                self.emit_open(
                    req.session_id,
                    req.plugin_id,
                    PluginOpenOutcome::Fallback,
                    false,
                );
            }
            Ok(PluginPreviewOutput::Simple(simple)) => {
                if self.abort_if_cancelled(&req) {
                    return;
                }
                let scope =
                    self.image_scope_for(req.plugin_id, Some(Path::new(&req.ctx.file.path)));
                let decoded_image = decode_simple_image(&simple, &scope);
                self.record_open_session(&req);
                let outcome = PluginOpenOutcome::Simple {
                    plugin_name: req.plugin_name,
                    preview: Box::new(simple),
                    decoded_image,
                };
                self.emit_open(req.session_id, req.plugin_id, outcome, false);
            }
            Ok(PluginPreviewOutput::Panel(panel)) => {
                if self.abort_if_cancelled(&req) {
                    return;
                }
                let scope =
                    self.image_scope_for(req.plugin_id, Some(Path::new(&req.ctx.file.path)));
                let decoded_paths = decode_panel_path_images(&panel.node, &scope);
                self.record_open_session(&req);
                let outcome = PluginOpenOutcome::Panel {
                    plugin_name: req.plugin_name,
                    panel,
                    decoded_paths,
                };
                self.emit_open(req.session_id, req.plugin_id, outcome, false);
            }
            Err(err) => self.finish_open_error(req, &err),
        }
    }

    fn finish_open_error(&mut self, req: OpenRequest<'_>, err: &LuauError) {
        self.clear_plugin_session_state(req.plugin_id);
        if matches!(err, LuauError::Cancelled { .. }) {
            self.emit_open(
                req.session_id,
                req.plugin_id,
                PluginOpenOutcome::Cancelled,
                false,
            );
            return;
        }
        let (message, traceback) = error_details(err);
        self.publish_descriptors();
        let outcome = PluginOpenOutcome::Error {
            plugin_name: req.plugin_name,
            message,
            traceback,
        };
        self.emit_open(req.session_id, req.plugin_id, outcome, true);
    }

    fn abort_if_cancelled(&mut self, req: &OpenRequest<'_>) -> bool {
        if !req.cancel.load(Ordering::Acquire) {
            return false;
        }
        self.manager.close_preview(req.plugin_id);
        self.clear_plugin_session_state(req.plugin_id);
        self.emit_open(
            req.session_id,
            req.plugin_id,
            PluginOpenOutcome::Cancelled,
            false,
        );
        true
    }

    fn record_open_session(&mut self, req: &OpenRequest<'_>) {
        self.active_sessions.insert(
            req.plugin_id.to_owned(),
            ActiveSession {
                session_id: req.session_id,
                active_file: PathBuf::from(&req.ctx.file.path),
                last_panel_ctx: PanelCtx {
                    viewport: req.ctx.viewport.clone(),
                    config: req.ctx.config.clone(),
                    find_query: None,
                    wrap: false,
                },
            },
        );
        self.publish_descriptors();
    }

    fn emit_open(
        &self,
        session_id: u64,
        plugin_id: &str,
        outcome: PluginOpenOutcome,
        health_changed: bool,
    ) {
        self.emit(WorkerEvent::OpenFinished {
            session_id,
            plugin_id: plugin_id.to_owned(),
            outcome,
            health_changed,
        });
    }

    fn is_current_session(&self, plugin_id: &str, session_id: u64) -> bool {
        self.active_sessions
            .get(plugin_id)
            .is_some_and(|s| s.session_id == session_id)
    }

    fn update_session_ctx(&mut self, plugin_id: &str, session_id: u64, ctx: &PanelCtx) -> bool {
        let Some(sess) = self.active_sessions.get_mut(plugin_id) else {
            return false;
        };
        if sess.session_id != session_id {
            return false;
        }
        sess.last_panel_ctx = ctx.clone();
        true
    }

    fn handle_action(
        &mut self,
        session_id: u64,
        plugin_id: &str,
        (action_id, payload): (&str, serde_json::Value),
        panel_ctx: &PanelCtx,
    ) {
        if !self.update_session_ctx(plugin_id, session_id, panel_ctx) {
            return;
        }
        let result = self
            .manager
            .on_action(plugin_id, action_id, payload, panel_ctx);
        self.finish_panel_hook(
            session_id,
            plugin_id,
            PanelHookOutcome {
                result,
                find_status: None,
                update_find_status: false,
            },
        );
    }

    fn handle_key(
        &mut self,
        session_id: u64,
        plugin_id: &str,
        event: &PluginKeyEvent,
        panel_ctx: &PanelCtx,
    ) {
        if !self.update_session_ctx(plugin_id, session_id, panel_ctx) {
            return;
        }
        let result = self
            .manager
            .on_key(plugin_id, event, panel_ctx)
            .map(|(_consumed, panel)| panel);
        self.finish_panel_hook(
            session_id,
            plugin_id,
            PanelHookOutcome {
                result,
                find_status: None,
                update_find_status: false,
            },
        );
    }

    fn handle_find(&mut self, session_id: u64, plugin_id: &str, query: &str, panel_ctx: &PanelCtx) {
        if !self.update_session_ctx(plugin_id, session_id, panel_ctx) {
            return;
        }
        let outcome = match self.manager.on_find(plugin_id, query, panel_ctx) {
            Ok((status, panel)) => PanelHookOutcome {
                result: Ok(panel),
                find_status: status,
                update_find_status: true,
            },
            Err(err) => PanelHookOutcome {
                result: Err(err),
                find_status: None,
                update_find_status: false,
            },
        };
        self.finish_panel_hook(session_id, plugin_id, outcome);
    }

    fn handle_find_step(
        &mut self,
        session_id: u64,
        plugin_id: &str,
        forward: bool,
        panel_ctx: &PanelCtx,
    ) {
        if !self.update_session_ctx(plugin_id, session_id, panel_ctx) {
            return;
        }
        let outcome = match self.manager.on_find_step(plugin_id, forward, panel_ctx) {
            Ok((status, panel)) => PanelHookOutcome {
                result: Ok(panel),
                find_status: status,
                update_find_status: true,
            },
            Err(err) => PanelHookOutcome {
                result: Err(err),
                find_status: None,
                update_find_status: false,
            },
        };
        self.finish_panel_hook(session_id, plugin_id, outcome);
    }

    fn handle_find_end(&mut self, session_id: u64, plugin_id: &str, panel_ctx: &PanelCtx) {
        if !self.update_session_ctx(plugin_id, session_id, panel_ctx) {
            return;
        }
        let result = self.manager.on_find_end(plugin_id, panel_ctx);
        self.finish_panel_hook(
            session_id,
            plugin_id,
            PanelHookOutcome {
                result,
                find_status: None,
                update_find_status: true,
            },
        );
    }

    fn handle_render(&mut self, session_id: u64, plugin_id: &str, panel_ctx: &PanelCtx) {
        if !self.update_session_ctx(plugin_id, session_id, panel_ctx) {
            return;
        }
        let result = self.manager.render_panel(plugin_id, panel_ctx).map(Some);
        self.finish_panel_hook(
            session_id,
            plugin_id,
            PanelHookOutcome {
                result,
                find_status: None,
                update_find_status: false,
            },
        );
    }

    fn finish_panel_hook(&mut self, session_id: u64, plugin_id: &str, outcome: PanelHookOutcome) {
        match outcome.result {
            Ok(Some(panel)) => {
                let active_file = self
                    .active_sessions
                    .get(plugin_id)
                    .map(|s| s.active_file.clone());
                let scope = self.image_scope_for(plugin_id, active_file.as_deref());
                let decoded_paths = decode_panel_path_images(&panel.node, &scope);
                self.emit(WorkerEvent::Session {
                    session_id,
                    plugin_id: plugin_id.to_owned(),
                    event: PluginSessionEvent::PanelUpdated {
                        panel: Box::new(panel),
                        decoded_paths,
                        find_status: outcome.find_status,
                        update_find_status: outcome.update_find_status,
                    },
                    health_changed: false,
                });
            }
            Ok(None) => {
                if outcome.update_find_status {
                    self.emit(WorkerEvent::Session {
                        session_id,
                        plugin_id: plugin_id.to_owned(),
                        event: PluginSessionEvent::FindStatusUpdated(outcome.find_status),
                        health_changed: false,
                    });
                }
            }
            Err(LuauError::Cancelled { .. }) => {}
            Err(err) => {
                self.clear_plugin_session_state(plugin_id);
                let (message, traceback) = error_details(&err);
                self.publish_descriptors();
                self.emit(WorkerEvent::Session {
                    session_id,
                    plugin_id: plugin_id.to_owned(),
                    event: PluginSessionEvent::Error { message, traceback },
                    health_changed: true,
                });
            }
        }
    }

    fn handle_close_session(&mut self, session_id: u64, plugin_id: &str) {
        if !self.is_current_session(plugin_id, session_id) {
            return;
        }
        self.clear_plugin_session_state(plugin_id);
        self.manager.close_preview(plugin_id);
    }

    fn process_due_timers(&mut self) {
        let due = self.timers.take_due(Instant::now());
        for timer in due {
            let Some(sess) = self.active_sessions.get(&timer.plugin_id) else {
                continue;
            };
            let session_id = sess.session_id;
            let ctx = sess.last_panel_ctx.clone();
            let payload = serde_json::json!({ "timer_id": timer.id });
            self.handle_action(
                session_id,
                &timer.plugin_id,
                (&timer.action_id, payload),
                &ctx,
            );
        }
    }

    fn poll_watcher_events(&mut self, force: bool) {
        if self.reconcile_watcher_dir() {
            return;
        }
        let Some(watcher) = self.watcher.as_ref() else {
            return;
        };
        let fresh = watcher.drain_events();
        if !fresh.is_empty() {
            if self.pending_reload_since.is_none() {
                self.pending_reload_since = Some(Instant::now());
            }
            self.pending_reload_events.extend(fresh);
        }
        let Some(since) = self.pending_reload_since else {
            return;
        };
        if !force && since.elapsed() < WATCHER_DEBOUNCE {
            return;
        }
        self.pending_reload_since = None;
        let events = std::mem::take(&mut self.pending_reload_events);
        self.apply_watcher_events(events);
    }

    fn apply_watcher_events(&mut self, events: Vec<ReloadEvent>) {
        if events.is_empty() {
            return;
        }
        let mut reloaded_preview_ids = HashSet::new();
        let mut reloaded_annotations_only_ids = HashSet::new();

        for ev in events {
            match self.classify_watcher_event(&ev) {
                WatcherEventAction::ReloadPreview(id) => {
                    if reloaded_preview_ids.insert(id.clone()) {
                        self.reload_preview_from_watcher(&id);
                    }
                }
                WatcherEventAction::ReloadNonPreview(id) => {
                    reloaded_annotations_only_ids.insert(id);
                }
                WatcherEventAction::Ignore => {}
                WatcherEventAction::Rediscover => {
                    self.rediscover_all();
                    self.emit(WorkerEvent::WatcherChange(PluginChange::ReloadedAll));
                    return;
                }
            }
        }

        self.emit_watcher_reloads(reloaded_preview_ids, reloaded_annotations_only_ids);
    }

    fn classify_watcher_event(&self, ev: &ReloadEvent) -> WatcherEventAction {
        let existing_id = ev
            .plugin_id
            .as_deref()
            .filter(|id| self.manager.descriptor(id).is_some())
            .map(str::to_owned)
            .or_else(|| self.manager.plugin_id_for_path(&ev.path));

        if let Some(id) = existing_id {
            let manifest_gone = self
                .manager
                .descriptor(&id)
                .is_some_and(|d| !d.dir.join("manifest.toml").is_file());
            return if manifest_gone {
                WatcherEventAction::Rediscover
            } else {
                WatcherEventAction::ReloadPreview(id)
            };
        }

        if let Some(id) = inspect_non_preview_plugin_dir(&self.user_dir, &ev.path) {
            return WatcherEventAction::ReloadNonPreview(id);
        }
        // A new folder with no manifest holds no plugin yet; its manifest raises its own event.
        if ev.path.is_dir() && !ev.path.join("manifest.toml").is_file() {
            return WatcherEventAction::Ignore;
        }
        WatcherEventAction::Rediscover
    }

    fn reload_preview_from_watcher(&mut self, plugin_id: &str) {
        self.clear_plugin_session_state(plugin_id);
        self.bridge.set_process_policy(plugin_id, None);
        if let Err(err) = self.manager.reload_plugin(plugin_id) {
            tracing::warn!(plugin_id = %plugin_id, %err, "auto-reload failed");
        }
        sync_plugin_process_policy(&self.bridge, &self.manager, plugin_id);
    }

    fn emit_watcher_reloads(
        &self,
        reloaded_preview_ids: HashSet<String>,
        reloaded_non_preview_ids: HashSet<String>,
    ) {
        if !reloaded_preview_ids.is_empty() {
            self.publish_descriptors();
            for plugin_id in reloaded_preview_ids {
                self.emit(WorkerEvent::WatcherChange(PluginChange::PluginReloaded {
                    plugin_id,
                }));
            }
        }
        for plugin_id in reloaded_non_preview_ids {
            self.emit(WorkerEvent::NonPreviewReloaded { plugin_id });
        }
    }
}

enum WatcherEventAction {
    ReloadPreview(String),
    ReloadNonPreview(String),
    Rediscover,
    Ignore,
}

fn sync_bridge_process_policies(bridge: &StrataHostBridge, manager: &PluginManager) {
    bridge.clear_all_process_policies();
    for desc in manager.descriptors() {
        apply_preview_process_policy(bridge, &desc.manifest);
    }
}

fn sync_plugin_process_policy(bridge: &StrataHostBridge, manager: &PluginManager, plugin_id: &str) {
    match manager.descriptor(plugin_id) {
        Some(desc) => apply_preview_process_policy(bridge, &desc.manifest),
        None => bridge.set_process_policy(plugin_id, None),
    }
}

fn apply_preview_process_policy(bridge: &StrataHostBridge, manifest: &PluginManifest) {
    let allowed_programs = manifest
        .process
        .as_ref()
        .map(|p| p.allowed_programs.clone())
        .unwrap_or_default();
    bridge.set_process_policy(
        &manifest.id,
        Some(ProcessPolicyContext {
            scope: ProcessScope::ActiveFile,
            allowed_programs,
            workspace: None,
        }),
    );
}

/// Checks whether a watcher event path inside `user_dir` belongs to a valid plugin directory
/// whose `manifest.toml` declares no `PluginKind::Preview` (annotations and/or sidebar only).
///
/// When true, the preview worker skips `rediscover_all()` / `shutdown_all_sessions()` so active
/// preview sessions stay undisturbed while annotator and sidebar workers reload the plugin.
fn inspect_non_preview_plugin_dir(user_dir: &Path, event_path: &Path) -> Option<String> {
    let plugin_dir = direct_plugin_subdir(user_dir, event_path)?;
    let manifest_path = plugin_dir.join("manifest.toml");
    if !manifest_path.is_file() {
        return None;
    }
    let content = std::fs::read_to_string(&manifest_path).ok()?;
    let manifest = PluginManifest::from_toml_str(&content).ok()?;
    if manifest.has_kind(PluginKind::Preview) {
        return None;
    }
    Some(manifest.id)
}

fn direct_plugin_subdir(user_dir: &Path, event_path: &Path) -> Option<PathBuf> {
    if let Ok(rel) = event_path.strip_prefix(user_dir) {
        return first_normal_subdir(user_dir, rel);
    }
    let user_canon = std::fs::canonicalize(user_dir).ok()?;
    let ev_canon = std::fs::canonicalize(event_path).ok()?;
    let canon_rel = ev_canon.strip_prefix(&user_canon).ok()?;
    first_normal_subdir(user_dir, canon_rel)
}

fn first_normal_subdir(base: &Path, rel: &Path) -> Option<PathBuf> {
    match rel.components().next()? {
        std::path::Component::Normal(folder) => Some(base.join(folder)),
        _ => None,
    }
}

fn dir_identity(path: &Path) -> Option<(u64, u64)> {
    let meta = std::fs::metadata(path).ok()?;
    meta.is_dir().then(|| (meta.dev(), meta.ino()))
}

fn start_watcher_with_id(user_dir: &Path) -> (Option<PluginWatcher>, Option<(u64, u64)>) {
    let Some(id) = dir_identity(user_dir) else {
        return (None, None);
    };
    let watcher = PluginWatcher::new([user_dir.to_path_buf()])
        .inspect_err(|err| {
            tracing::warn!(
                path = %user_dir.display(),
                %err,
                "unable to watch user plugins directory for auto-reload"
            );
        })
        .ok();
    match watcher {
        Some(w) => (Some(w), Some(id)),
        None => (None, None),
    }
}

fn error_details(err: &LuauError) -> (String, String) {
    match err {
        LuauError::Runtime {
            message, traceback, ..
        } => (message.clone(), traceback.clone()),
        other => (other.to_string(), String::new()),
    }
}
