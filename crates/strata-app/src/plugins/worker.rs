// SPDX-License-Identifier: MIT

//! Dedicated off-UI-thread Luau worker owning [`PluginManager`] and [`PluginWatcher`].
//!
//! All Luau VM execution, file sniffing, sandboxed `bwrap` subprocess calls, and
//! `ImageSource::Path` image decoding run on this background thread. Results are
//! posted back to the UI thread exclusively via `glib::MainContext::default().invoke(...)`
//! so Rune wakes via `AppHandle::update_if`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, PoisonError, RwLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use strata_desktop::settings::plugins::PluginsConfig;
use strata_luau::{LuauError, PluginLoadOptions, PluginManager, PluginWatcher, ReloadEvent};
use strata_plugin_ir::{
    PanelCtx, PanelPreview, PluginDescriptor, PluginFindStatus, PluginKeyEvent,
    PluginPreviewOutput, PluginSource, PreviewCtx,
};
use strata_preview::sandbox::Cancellation;

use super::bridge::{StrataHostBridge, TimerRegistry};
use super::images::{decode_panel_path_images, decode_simple_image};
use super::{PluginChange, PluginOpenOutcome, PluginSessionEvent};

/// Maximum wait before polling the filesystem watcher when no timers are sooner.
const WATCHER_POLL_INTERVAL: Duration = Duration::from_millis(120);
/// Short debounce window coalescing bursty `notify` events during atomic saves.
const WATCHER_DEBOUNCE: Duration = Duration::from_millis(40);

/// Commands sent from the UI-thread [`super::PluginService`] to the Luau worker thread.
pub(crate) enum WorkerCmd {
    ReloadAll {
        roots: Vec<(PathBuf, PluginSource)>,
        config: PluginsConfig,
        reply: Option<Sender<()>>,
    },
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "dispatched by Task 6 Settings -> Plugins screen")
    )]
    ReloadPlugin {
        plugin_id: String,
    },
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "dispatched by Task 6 Settings -> Plugins screen")
    )]
    SetEnabled {
        plugin_id: String,
        enabled: bool,
    },
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "dispatched by Task 6 Settings -> Plugins screen")
    )]
    SetOverrideBuiltin {
        plugin_id: String,
        override_builtin: Option<bool>,
    },
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "dispatched by Task 6 Settings -> Plugins screen")
    )]
    SetSetting {
        plugin_id: String,
        overrides: serde_json::Map<String, serde_json::Value>,
    },
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "dispatched by Task 6 Settings -> Plugins screen")
    )]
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
    #[cfg(test)]
    PollWatcher,
    WakeTimers,
    Shutdown,
}

/// Events sent from the Luau worker thread back to the UI-thread [`super::PluginService`].
pub(crate) enum WorkerEvent {
    Change(PluginChange),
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

/// Shared read-only state mirrored from the worker to the UI thread.
pub(crate) struct WorkerShared {
    pub(crate) descriptors: Arc<RwLock<Arc<Vec<PluginDescriptor>>>>,
    pub(crate) revision: Arc<AtomicU64>,
}

/// Converts persisted `PluginsConfig` entries into `strata_luau::PluginLoadOptions`.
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
                override_builtin: stored.override_builtin,
                config_overrides: overrides,
            },
        );
    }
    map
}

pub(crate) struct WorkerInit {
    pub(crate) service_id: u64,
    pub(crate) manager: PluginManager,
    pub(crate) bridge: Arc<StrataHostBridge>,
    pub(crate) timers: Arc<TimerRegistry>,
    pub(crate) shared: WorkerShared,
    pub(crate) roots: Vec<(PathBuf, PluginSource)>,
    pub(crate) user_dir: PathBuf,
    pub(crate) config: PluginsConfig,
    pub(crate) enable_watcher: bool,
    pub(crate) deliver: Arc<dyn Fn(u64, WorkerEvent) + Send + Sync>,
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
            worker.run(rx);
        })
        .inspect_err(|err| tracing::warn!(%err, "failed to spawn Luau plugin worker thread"))
        .ok();
    (tx, handle)
}

struct ActiveSession {
    session_id: u64,
    last_panel_ctx: PanelCtx,
}

struct WorkerState {
    service_id: u64,
    manager: PluginManager,
    bridge: Arc<StrataHostBridge>,
    timers: Arc<TimerRegistry>,
    shared: WorkerShared,
    roots: Vec<(PathBuf, PluginSource)>,
    user_dir: PathBuf,
    config: PluginsConfig,
    enable_watcher: bool,
    watcher: Option<PluginWatcher>,
    pending_reload_events: Vec<ReloadEvent>,
    pending_reload_since: Option<Instant>,
    active_sessions: HashMap<String, ActiveSession>,
    deliver: Arc<dyn Fn(u64, WorkerEvent) + Send + Sync>,
}

impl WorkerState {
    fn new(init: WorkerInit) -> Self {
        let watcher = if init.enable_watcher {
            try_start_watcher(&init.user_dir)
        } else {
            None
        };
        Self {
            service_id: init.service_id,
            manager: init.manager,
            bridge: init.bridge,
            timers: init.timers,
            shared: init.shared,
            roots: init.roots,
            user_dir: init.user_dir,
            config: init.config,
            enable_watcher: init.enable_watcher,
            watcher,
            pending_reload_events: Vec::new(),
            pending_reload_since: None,
            active_sessions: HashMap::new(),
            deliver: init.deliver,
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
                    // Drain any immediately queued commands before sleeping.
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

    fn shutdown_all_sessions(&mut self) {
        self.timers.clear_all();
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
        let next = Arc::new(self.manager.descriptors());
        {
            let mut slot = self
                .shared
                .descriptors
                .write()
                .unwrap_or_else(PoisonError::into_inner);
            *slot = next;
        }
        self.shared.revision.fetch_add(1, Ordering::Release);
    }

    fn ensure_watcher(&mut self) {
        if self.enable_watcher && self.watcher.is_none() && self.user_dir.is_dir() {
            self.watcher = try_start_watcher(&self.user_dir);
        }
    }

    fn handle_cmd(&mut self, cmd: WorkerCmd) {
        match cmd {
            WorkerCmd::ReloadAll {
                roots,
                config,
                reply,
            } => {
                self.roots = roots;
                self.config = config;
                self.rediscover_all();
                self.emit(WorkerEvent::Change(PluginChange::ReloadedAll));
                if let Some(tx) = reply {
                    let _ = tx.send(());
                }
            }
            WorkerCmd::ReloadPlugin { plugin_id } => self.handle_reload_plugin(&plugin_id),
            WorkerCmd::SetEnabled { plugin_id, enabled } => {
                self.handle_set_enabled(&plugin_id, enabled);
            }
            WorkerCmd::SetOverrideBuiltin {
                plugin_id,
                override_builtin,
            } => self.handle_set_override_builtin(&plugin_id, override_builtin),
            WorkerCmd::SetSetting {
                plugin_id,
                overrides,
            } => self.handle_update_config(&plugin_id, overrides),
            WorkerCmd::ResetSettings { plugin_id } => {
                self.handle_update_config(&plugin_id, serde_json::Map::new());
            }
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
            } => self.handle_action(session_id, &plugin_id, &action_id, payload, &panel_ctx),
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
            #[cfg(test)]
            WorkerCmd::PollWatcher => self.poll_watcher_events(true),
            WorkerCmd::WakeTimers | WorkerCmd::Shutdown => {}
        }
    }

    fn rediscover_all(&mut self) {
        self.shutdown_all_sessions();
        let mut fresh =
            PluginManager::new(Arc::clone(&self.bridge) as Arc<dyn strata_luau::PluginHostBridge>);
        let opts = load_options_from_config(&self.config);
        let errs = fresh.discover_dirs(&self.roots, &opts);
        for err in errs {
            tracing::warn!(%err, "plugin discovery issue");
        }
        self.manager = fresh;
        self.ensure_watcher();
        self.publish_descriptors();
    }

    fn handle_reload_plugin(&mut self, plugin_id: &str) {
        self.timers.clear_for_plugin(plugin_id);
        self.active_sessions.remove(plugin_id);
        if let Err(err) = self.manager.reload_plugin(plugin_id) {
            tracing::warn!(plugin_id = %plugin_id, %err, "plugin reload failed");
        }
        self.publish_descriptors();
        self.emit(WorkerEvent::Change(PluginChange::PluginReloaded {
            plugin_id: plugin_id.to_owned(),
        }));
    }

    fn handle_set_enabled(&mut self, plugin_id: &str, enabled: bool) {
        self.config.set_enabled(plugin_id, enabled);
        if !enabled {
            self.timers.clear_for_plugin(plugin_id);
            self.active_sessions.remove(plugin_id);
        }
        if let Err(err) = self.manager.set_enabled(plugin_id, enabled) {
            tracing::warn!(plugin_id = %plugin_id, enabled, %err, "plugin enable toggle failed");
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
        if let Err(err) = self
            .manager
            .set_override_builtin(plugin_id, override_builtin)
        {
            tracing::warn!(plugin_id = %plugin_id, %err, "plugin override_builtin update failed");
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

        let err = self.manager.update_config(plugin_id, overrides).err();
        self.publish_descriptors();
        if let Some(err) = err {
            tracing::warn!(plugin_id = %plugin_id, %err, "plugin on_config_change failed");
            if let Some(session) = self.active_sessions.remove(plugin_id) {
                let (message, traceback) = error_details(&err);
                self.emit(WorkerEvent::Session {
                    session_id: session.session_id,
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
        self.timers.clear_for_plugin(plugin_id);
        let _cancel_guard = self
            .bridge
            .push_cancel(Cancellation::from(Arc::clone(&cancel)));
        let plugin_name = self
            .manager
            .descriptor(plugin_id)
            .map_or_else(|| plugin_id.to_owned(), |d| d.manifest.name);

        if !self.check_can_preview(session_id, plugin_id, &plugin_name, ctx, &cancel) {
            return;
        }
        let result = self
            .manager
            .open_preview(plugin_id, ctx, Arc::clone(&cancel));
        self.finish_open_preview(session_id, plugin_id, plugin_name, ctx, &cancel, result);
    }

    fn check_can_preview(
        &mut self,
        session_id: u64,
        plugin_id: &str,
        plugin_name: &str,
        ctx: &PreviewCtx,
        cancel: &Arc<AtomicBool>,
    ) -> bool {
        match self.manager.can_preview(plugin_id, &ctx.file) {
            Ok(false) => {
                self.emit_open(session_id, plugin_id, PluginOpenOutcome::Fallback, false);
                false
            }
            Err(LuauError::Cancelled { .. }) => {
                self.emit_open(session_id, plugin_id, PluginOpenOutcome::Cancelled, false);
                false
            }
            Err(err) => {
                let (message, traceback) = error_details(&err);
                self.publish_descriptors();
                self.emit_open(
                    session_id,
                    plugin_id,
                    PluginOpenOutcome::Error {
                        plugin_name: plugin_name.to_owned(),
                        message,
                        traceback,
                    },
                    true,
                );
                false
            }
            Ok(true) if cancel.load(Ordering::Acquire) => {
                self.emit_open(session_id, plugin_id, PluginOpenOutcome::Cancelled, false);
                false
            }
            Ok(true) => true,
        }
    }

    fn finish_open_preview(
        &mut self,
        session_id: u64,
        plugin_id: &str,
        plugin_name: String,
        ctx: &PreviewCtx,
        cancel: &Arc<AtomicBool>,
        result: Result<PluginPreviewOutput, LuauError>,
    ) {
        match result {
            Ok(PluginPreviewOutput::Fallback) => {
                self.active_sessions.remove(plugin_id);
                self.emit_open(session_id, plugin_id, PluginOpenOutcome::Fallback, false);
            }
            Ok(PluginPreviewOutput::Simple(simple)) => {
                if self.abort_if_cancelled(session_id, plugin_id, cancel) {
                    return;
                }
                let decoded_image = decode_simple_image(&simple);
                self.record_open_session(session_id, plugin_id, ctx);
                self.emit_open(
                    session_id,
                    plugin_id,
                    PluginOpenOutcome::Simple {
                        plugin_name,
                        preview: Box::new(simple),
                        decoded_image,
                    },
                    false,
                );
            }
            Ok(PluginPreviewOutput::Panel(panel)) => {
                if self.abort_if_cancelled(session_id, plugin_id, cancel) {
                    return;
                }
                let decoded_paths = decode_panel_path_images(&panel.node);
                self.record_open_session(session_id, plugin_id, ctx);
                self.emit_open(
                    session_id,
                    plugin_id,
                    PluginOpenOutcome::Panel {
                        plugin_name,
                        panel,
                        decoded_paths,
                    },
                    false,
                );
            }
            Err(LuauError::Cancelled { .. }) => {
                self.active_sessions.remove(plugin_id);
                self.emit_open(session_id, plugin_id, PluginOpenOutcome::Cancelled, false);
            }
            Err(err) => {
                self.active_sessions.remove(plugin_id);
                let (message, traceback) = error_details(&err);
                self.publish_descriptors();
                self.emit_open(
                    session_id,
                    plugin_id,
                    PluginOpenOutcome::Error {
                        plugin_name,
                        message,
                        traceback,
                    },
                    true,
                );
            }
        }
    }

    fn abort_if_cancelled(
        &mut self,
        session_id: u64,
        plugin_id: &str,
        cancel: &Arc<AtomicBool>,
    ) -> bool {
        if !cancel.load(Ordering::Acquire) {
            return false;
        }
        self.manager.close_preview(plugin_id);
        self.active_sessions.remove(plugin_id);
        self.emit_open(session_id, plugin_id, PluginOpenOutcome::Cancelled, false);
        true
    }

    fn record_open_session(&mut self, session_id: u64, plugin_id: &str, ctx: &PreviewCtx) {
        self.active_sessions.insert(
            plugin_id.to_owned(),
            ActiveSession {
                session_id,
                last_panel_ctx: PanelCtx {
                    viewport: ctx.viewport.clone(),
                    config: ctx.config.clone(),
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
        action_id: &str,
        payload: serde_json::Value,
        panel_ctx: &PanelCtx,
    ) {
        if !self.update_session_ctx(plugin_id, session_id, panel_ctx) {
            return;
        }
        let result = self
            .manager
            .on_action(plugin_id, action_id, payload, panel_ctx);
        self.finish_panel_hook(session_id, plugin_id, result, None, false);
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
        match self.manager.on_key(plugin_id, event, panel_ctx) {
            Ok((_consumed, panel)) => {
                self.finish_panel_hook(session_id, plugin_id, Ok(panel), None, false);
            }
            Err(err) => self.finish_panel_hook(session_id, plugin_id, Err(err), None, false),
        }
    }

    fn handle_find(&mut self, session_id: u64, plugin_id: &str, query: &str, panel_ctx: &PanelCtx) {
        if !self.update_session_ctx(plugin_id, session_id, panel_ctx) {
            return;
        }
        match self.manager.on_find(plugin_id, query, panel_ctx) {
            Ok((status, panel)) => {
                self.finish_panel_hook(session_id, plugin_id, Ok(panel), status, true);
            }
            Err(err) => self.finish_panel_hook(session_id, plugin_id, Err(err), None, false),
        }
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
        match self.manager.on_find_step(plugin_id, forward, panel_ctx) {
            Ok((status, panel)) => {
                self.finish_panel_hook(session_id, plugin_id, Ok(panel), status, true);
            }
            Err(err) => self.finish_panel_hook(session_id, plugin_id, Err(err), None, false),
        }
    }

    fn handle_find_end(&mut self, session_id: u64, plugin_id: &str, panel_ctx: &PanelCtx) {
        if !self.update_session_ctx(plugin_id, session_id, panel_ctx) {
            return;
        }
        let result = self.manager.on_find_end(plugin_id, panel_ctx);
        self.finish_panel_hook(session_id, plugin_id, result, None, true);
    }

    fn handle_render(&mut self, session_id: u64, plugin_id: &str, panel_ctx: &PanelCtx) {
        if !self.update_session_ctx(plugin_id, session_id, panel_ctx) {
            return;
        }
        let result = self.manager.render_panel(plugin_id, panel_ctx).map(Some);
        self.finish_panel_hook(session_id, plugin_id, result, None, false);
    }

    fn finish_panel_hook(
        &mut self,
        session_id: u64,
        plugin_id: &str,
        result: Result<Option<PanelPreview>, LuauError>,
        find_status: Option<PluginFindStatus>,
        update_find_status: bool,
    ) {
        match result {
            Ok(Some(panel)) => {
                let decoded_paths = decode_panel_path_images(&panel.node);
                self.emit(WorkerEvent::Session {
                    session_id,
                    plugin_id: plugin_id.to_owned(),
                    event: PluginSessionEvent::PanelUpdated {
                        panel: Box::new(panel),
                        decoded_paths,
                        find_status,
                        update_find_status,
                    },
                    health_changed: false,
                });
            }
            Ok(None) => {
                if update_find_status {
                    self.emit(WorkerEvent::Session {
                        session_id,
                        plugin_id: plugin_id.to_owned(),
                        event: PluginSessionEvent::FindStatusUpdated(find_status),
                        health_changed: false,
                    });
                }
            }
            Err(LuauError::Cancelled { .. }) => {}
            Err(err) => {
                self.active_sessions.remove(plugin_id);
                self.timers.clear_for_plugin(plugin_id);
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
        self.active_sessions.remove(plugin_id);
        self.timers.clear_for_plugin(plugin_id);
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
                &timer.action_id,
                payload,
                &ctx,
            );
        }
    }

    fn poll_watcher_events(&mut self, force: bool) {
        self.ensure_watcher();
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
        let mut reloaded_ids = HashSet::new();
        let mut needs_rediscover = false;

        for ev in events {
            let existing_id = ev
                .plugin_id
                .as_deref()
                .filter(|id| self.manager.descriptor(id).is_some())
                .map(str::to_owned)
                .or_else(|| self.manager.plugin_id_for_path(&ev.path));

            match existing_id {
                Some(id) => {
                    let manifest_gone = self
                        .manager
                        .descriptor(&id)
                        .is_some_and(|d| !d.dir.join("manifest.toml").is_file());
                    if manifest_gone {
                        needs_rediscover = true;
                        break;
                    }
                    if reloaded_ids.insert(id.clone()) {
                        self.timers.clear_for_plugin(&id);
                        self.active_sessions.remove(&id);
                        if let Err(err) = self.manager.reload_plugin(&id) {
                            tracing::warn!(plugin_id = %id, %err, "auto-reload failed");
                        }
                    }
                }
                None => {
                    needs_rediscover = true;
                    break;
                }
            }
        }

        if needs_rediscover {
            self.rediscover_all();
            self.emit(WorkerEvent::Change(PluginChange::ReloadedAll));
            return;
        }

        if !reloaded_ids.is_empty() {
            self.publish_descriptors();
            for plugin_id in reloaded_ids {
                self.emit(WorkerEvent::Change(PluginChange::PluginReloaded {
                    plugin_id,
                }));
            }
        }
    }
}

fn try_start_watcher(user_dir: &std::path::Path) -> Option<PluginWatcher> {
    if !user_dir.is_dir() {
        return None;
    }
    PluginWatcher::new([user_dir.to_path_buf()])
        .inspect_err(|err| {
            tracing::warn!(
                path = %user_dir.display(),
                %err,
                "unable to watch user plugins directory for auto-reload"
            );
        })
        .ok()
}

fn error_details(err: &LuauError) -> (String, String) {
    match err {
        LuauError::Runtime {
            message, traceback, ..
        } => (message.clone(), traceback.clone()),
        other => (other.to_string(), String::new()),
    }
}
