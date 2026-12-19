// SPDX-License-Identifier: MIT

//! Dedicated off-UI-thread sidebar plugin worker (`strata-luau-sidebar`).
//!
//! Owns a `PluginKind::Sidebar`-filtered [`PluginManager`], a dedicated [`StrataHostBridge`]
//! with `clipboard_allowed = false` by default and per-plugin `[unix_http]` policies,
//! periodic refresh scheduling paused while no windows are open, focus cooldown throttling,
//! and cooperative cancellation via [`SidebarCancel`].

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use strata_desktop::settings::plugins::PluginsConfig;
use strata_luau::{LuauError, PluginManager, SIDEBAR_INTERRUPT_BUDGET, SIDEBAR_WALL_CLOCK_BUDGET};
use strata_plugin_ir::{
    Capability, MAX_SIDEBAR_REFRESH_INTERVAL_MS, MIN_SIDEBAR_REFRESH_INTERVAL_MS, PluginDescriptor,
    PluginHealth, PluginKind, PluginManifest, PluginSource, SidebarActionCtx, SidebarRefreshCtx,
    SidebarRefreshTrigger, SidebarSnapshot,
};
use strata_preview::sandbox::Cancellation;

use crate::plugins::bridge::{StrataHostBridge, UnixHttpPolicyContext};
use crate::plugins::worker::load_options_from_config;
use crate::plugins::{DescriptorStore, PluginChange};

const FOCUS_COOLDOWN: Duration = Duration::from_secs(10);
const IDLE_POLL_INTERVAL: Duration = Duration::from_millis(250);

/// Shared cancellation handle allowing the UI thread to abort in-flight sidebar plugin hooks
/// immediately on disable, reload, window close, or shutdown.
pub(crate) struct SidebarCancel {
    state: Mutex<SidebarCancelState>,
}

struct SidebarCancelState {
    globally_enabled: bool,
    active_windows: usize,
    running: Option<(String, bool, Arc<AtomicBool>)>,
}

impl SidebarCancel {
    pub(crate) fn new(globally_enabled: bool) -> Self {
        Self {
            state: Mutex::new(SidebarCancelState {
                globally_enabled,
                active_windows: 0,
                running: None,
            }),
        }
    }

    pub(crate) fn set_globally_enabled(&self, enabled: bool) {
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        guard.globally_enabled = enabled;
        if !enabled && let Some((_, _, ref flag)) = guard.running {
            flag.store(true, Ordering::Release);
        }
    }

    pub(crate) fn set_active_windows(&self, count: usize) {
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        guard.active_windows = count;
        if count == 0
            && let Some((_, requires_window, ref flag)) = guard.running
            && requires_window
        {
            flag.store(true, Ordering::Release);
        }
    }

    pub(crate) fn cancel_plugin(&self, plugin_id: &str) {
        let guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((ref active_id, _, ref flag)) = guard.running
            && active_id == plugin_id
        {
            flag.store(true, Ordering::Release);
        }
    }

    pub(crate) fn cancel_running(&self) {
        let guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, _, ref flag)) = guard.running {
            flag.store(true, Ordering::Release);
        }
    }

    pub(crate) fn cancel_all(&self) {
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        guard.globally_enabled = false;
        if let Some((_, _, ref flag)) = guard.running {
            flag.store(true, Ordering::Release);
        }
    }

    fn begin_job(
        self: &Arc<Self>,
        plugin_id: &str,
        requires_window: bool,
    ) -> Option<SidebarJobGuard> {
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if !guard.globally_enabled || (requires_window && guard.active_windows == 0) {
            return None;
        }
        let flag = Arc::new(AtomicBool::new(false));
        guard.running = Some((plugin_id.to_owned(), requires_window, Arc::clone(&flag)));
        Some(SidebarJobGuard {
            cancel: Arc::clone(self),
            flag,
        })
    }
}

struct SidebarJobGuard {
    cancel: Arc<SidebarCancel>,
    flag: Arc<AtomicBool>,
}

impl SidebarJobGuard {
    fn flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.flag)
    }

    fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::Acquire)
    }
}

impl Drop for SidebarJobGuard {
    fn drop(&mut self) {
        let mut guard = self
            .cancel
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        guard.running = None;
    }
}

pub(crate) enum SidebarCmd {
    SetGloballyEnabled {
        enabled: bool,
        epoch: u64,
    },
    SetActiveWindows {
        count: usize,
        epoch: u64,
    },
    WindowFocused {
        epoch: u64,
    },
    RefreshPlugin {
        plugin_id: String,
        trigger: SidebarRefreshTrigger,
        epoch: u64,
    },
    InvokeAction {
        plugin_id: String,
        section_id: String,
        item_id: String,
        action_id: String,
        window_id: u64,
        action_epoch: u64,
    },
    ReloadAll {
        roots: Vec<(PathBuf, PluginSource)>,
        config: PluginsConfig,
        epoch: u64,
        reply: Option<Sender<()>>,
    },
    ReloadPlugin {
        plugin_id: String,
        epoch: u64,
    },
    SetEnabled {
        plugin_id: String,
        enabled: bool,
        granted: BTreeSet<String>,
        epoch: u64,
    },
    SetSetting {
        plugin_id: String,
        overrides: serde_json::Map<String, serde_json::Value>,
        epoch: u64,
    },
    ResetSettings {
        plugin_id: String,
        epoch: u64,
    },
    /// Answered once every command sent before it has been handled.
    #[cfg(test)]
    Barrier(Sender<()>),
    Shutdown,
}

pub(crate) enum SidebarEvent {
    SnapshotUpdated {
        plugin_id: String,
        snapshot: SidebarSnapshot,
        epoch: u64,
    },
    PluginCleared {
        plugin_id: String,
        epoch: u64,
    },
    ActionCompleted {
        plugin_id: String,
        action_epoch: u64,
        window_id: u64,
        open_uri: Option<String>,
        copy_text: Option<String>,
    },
    Change(PluginChange),
    Wake,
}

pub(crate) struct SidebarInit {
    pub(crate) service_id: u64,
    pub(crate) bridge: Arc<StrataHostBridge>,
    pub(crate) descriptors: Arc<DescriptorStore>,
    pub(crate) cancel: Arc<SidebarCancel>,
    pub(crate) roots: Vec<(PathBuf, PluginSource)>,
    pub(crate) config: PluginsConfig,
    pub(crate) globally_enabled: bool,
    pub(crate) initial_epoch: u64,
    pub(crate) deliver: Arc<dyn Fn(u64, SidebarEvent) + Send + Sync>,
}

pub(crate) fn spawn_sidebar_worker(
    init: SidebarInit,
) -> (Sender<SidebarCmd>, Option<JoinHandle<()>>) {
    let (tx, rx) = mpsc::channel();
    let handle = thread::Builder::new()
        .name("strata-luau-sidebar".to_owned())
        .spawn(move || {
            let mut worker = SidebarWorker::new(init);
            worker.discover_initial();
            worker.run(rx);
        })
        .inspect_err(|err| tracing::warn!(%err, "failed to spawn Luau sidebar worker thread"))
        .ok();
    (tx, handle)
}

/// A manager for sidebar plugins. With plugins switched off globally it only lists manifests, so
/// no entry script and no hook of any plugin runs.
fn sidebar_manager(bridge: &Arc<StrataHostBridge>, globally_enabled: bool) -> PluginManager {
    PluginManager::new(Arc::clone(bridge) as Arc<dyn strata_luau::PluginHostBridge>)
        .with_sidebar_budget(SIDEBAR_INTERRUPT_BUDGET)
        .with_sidebar_wall_clock_budget(SIDEBAR_WALL_CLOCK_BUDGET)
        .with_manifests_only(!globally_enabled)
}

#[derive(Clone, Debug)]
struct PluginSchedule {
    interval: Option<Duration>,
    next_due: Option<Instant>,
    last_refreshed: Option<Instant>,
}

struct QueuedRefresh {
    plugin_id: String,
    trigger: SidebarRefreshTrigger,
    epoch: u64,
    requires_window: bool,
}

struct ActionRequest {
    plugin_id: String,
    section_id: String,
    item_id: String,
    action_id: String,
    window_id: u64,
    action_epoch: u64,
}

struct SidebarWorker {
    service_id: u64,
    manager: PluginManager,
    bridge: Arc<StrataHostBridge>,
    descriptors: Arc<DescriptorStore>,
    cancel: Arc<SidebarCancel>,
    roots: Vec<(PathBuf, PluginSource)>,
    config: PluginsConfig,
    globally_enabled: bool,
    active_windows: usize,
    current_epoch: u64,
    schedules: HashMap<String, PluginSchedule>,
    queue: VecDeque<QueuedRefresh>,
    last_focus_refresh: Option<Instant>,
    deliver: Arc<dyn Fn(u64, SidebarEvent) + Send + Sync>,
}

impl SidebarWorker {
    fn new(init: SidebarInit) -> Self {
        init.bridge.set_clipboard_allowed(false);
        Self {
            service_id: init.service_id,
            manager: sidebar_manager(&init.bridge, init.globally_enabled),
            bridge: init.bridge,
            descriptors: init.descriptors,
            cancel: init.cancel,
            roots: init.roots,
            config: init.config,
            globally_enabled: init.globally_enabled,
            active_windows: 0,
            current_epoch: init.initial_epoch.max(1),
            schedules: HashMap::new(),
            queue: VecDeque::new(),
            last_focus_refresh: None,
            deliver: init.deliver,
        }
    }

    /// The worker's first job, on its own thread. The service lists no sidebar plugin until this
    /// has published, so starting the service waits for no plugin directory and no entry script.
    fn discover_initial(&mut self) {
        self.load_all();
        // Published even with no plugin, and then without a word: the store counts the workers
        // that have looked.
        self.publish_descriptors();
        self.announce_health();
    }

    fn run(&mut self, rx: Receiver<SidebarCmd>) {
        loop {
            let timeout = self.compute_wait_timeout();
            match rx.recv_timeout(timeout) {
                Ok(SidebarCmd::Shutdown) | Err(RecvTimeoutError::Disconnected) => break,
                Ok(cmd) => {
                    self.handle_cmd(cmd);
                    while let Ok(next) = rx.try_recv() {
                        if matches!(next, SidebarCmd::Shutdown) {
                            return;
                        }
                        self.handle_cmd(next);
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
            }

            if let Some(job) = self.pop_next_job() {
                self.run_refresh_job(job);
            }
        }
    }

    fn compute_wait_timeout(&self) -> Duration {
        if !self.queue.is_empty() {
            return Duration::ZERO;
        }
        if !self.globally_enabled || self.active_windows == 0 {
            return IDLE_POLL_INTERVAL;
        }
        let now = Instant::now();
        let mut wait = IDLE_POLL_INTERVAL;
        for sched in self.schedules.values() {
            if let Some(due) = sched.next_due {
                wait = wait.min(due.saturating_duration_since(now));
            }
        }
        wait
    }

    fn emit(&self, event: SidebarEvent) {
        (self.deliver)(self.service_id, event);
    }

    fn publish_descriptors(&self) {
        self.descriptors.update_sidebar(self.manager.descriptors());
    }

    fn note_epoch(&mut self, epoch: u64) {
        self.current_epoch = self.current_epoch.max(epoch);
    }

    fn handle_cmd(&mut self, cmd: SidebarCmd) {
        match cmd {
            SidebarCmd::SetGloballyEnabled { enabled, epoch } => {
                self.note_epoch(epoch);
                self.handle_set_globally_enabled(enabled);
            }
            SidebarCmd::SetActiveWindows { count, epoch } => {
                self.note_epoch(epoch);
                self.handle_set_active_windows(count);
            }
            SidebarCmd::WindowFocused { epoch } => {
                self.note_epoch(epoch);
                self.handle_window_focused();
            }
            SidebarCmd::RefreshPlugin {
                plugin_id,
                trigger,
                epoch,
            } => {
                self.note_epoch(epoch);
                let requires_window = !matches!(
                    trigger,
                    SidebarRefreshTrigger::Manual | SidebarRefreshTrigger::Action
                );
                self.enqueue_refresh(plugin_id, trigger, epoch, requires_window);
            }
            SidebarCmd::InvokeAction {
                plugin_id,
                section_id,
                item_id,
                action_id,
                window_id,
                action_epoch,
            } => {
                self.handle_invoke_action(ActionRequest {
                    plugin_id,
                    section_id,
                    item_id,
                    action_id,
                    window_id,
                    action_epoch,
                });
            }
            SidebarCmd::ReloadAll {
                roots,
                config,
                epoch,
                reply,
            } => {
                self.note_epoch(epoch);
                self.handle_reload_all(roots, config, reply);
            }
            SidebarCmd::ReloadPlugin { plugin_id, epoch } => {
                self.note_epoch(epoch);
                self.handle_reload_plugin(&plugin_id);
            }
            SidebarCmd::SetEnabled {
                plugin_id,
                enabled,
                granted,
                epoch,
            } => {
                self.note_epoch(epoch);
                self.handle_set_enabled(&plugin_id, enabled, granted);
            }
            SidebarCmd::SetSetting {
                plugin_id,
                overrides,
                epoch,
            } => {
                self.note_epoch(epoch);
                self.handle_update_config(&plugin_id, overrides);
            }
            SidebarCmd::ResetSettings { plugin_id, epoch } => {
                self.note_epoch(epoch);
                self.handle_reset_settings(&plugin_id);
            }
            #[cfg(test)]
            SidebarCmd::Barrier(reply) => {
                let _ = reply.send(());
            }
            SidebarCmd::Shutdown => {}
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
        self.load_all();
        self.publish_descriptors();
        if !enabled {
            self.emit(SidebarEvent::Wake);
            return;
        }
        self.announce_health();
        if self.active_windows > 0 {
            self.enqueue_all_active(SidebarRefreshTrigger::Startup, true);
        }
    }

    fn handle_set_active_windows(&mut self, count: usize) {
        let prev = self.active_windows;
        self.active_windows = count;
        if count == 0 {
            self.queue.retain(|job| !job.requires_window);
            return;
        }
        if prev == 0 && self.globally_enabled {
            let now = Instant::now();
            let to_refresh: Vec<String> = self
                .active_sidebar_plugins()
                .into_iter()
                .filter(|desc| self.needs_startup_refresh(&desc.manifest.id, now))
                .map(|desc| desc.manifest.id)
                .collect();
            for plugin_id in to_refresh {
                self.enqueue_refresh(
                    plugin_id,
                    SidebarRefreshTrigger::Startup,
                    self.current_epoch,
                    true,
                );
            }
        }
    }

    fn needs_startup_refresh(&self, plugin_id: &str, now: Instant) -> bool {
        let Some(sched) = self.schedules.get(plugin_id) else {
            return true;
        };
        let Some(last) = sched.last_refreshed else {
            return true;
        };
        let freshness = sched
            .interval
            .unwrap_or(Duration::from_millis(MIN_SIDEBAR_REFRESH_INTERVAL_MS));
        now.saturating_duration_since(last) >= freshness
    }

    fn handle_window_focused(&mut self) {
        if !self.globally_enabled || self.active_windows == 0 {
            return;
        }
        let now = Instant::now();
        let cooled_down = self
            .last_focus_refresh
            .is_none_or(|last| now.saturating_duration_since(last) >= FOCUS_COOLDOWN);
        if !cooled_down {
            return;
        }
        self.last_focus_refresh = Some(now);
        self.enqueue_all_active(SidebarRefreshTrigger::Focus, true);
    }

    fn handle_reload_all(
        &mut self,
        roots: Vec<(PathBuf, PluginSource)>,
        config: PluginsConfig,
        reply: Option<Sender<()>>,
    ) {
        self.roots = roots;
        self.config = config;
        self.rediscover_all();
        self.emit(SidebarEvent::Wake);
        if let Some(tx) = reply {
            let _ = tx.send(());
        }
    }

    fn rediscover_all(&mut self) {
        self.load_all();
        self.publish_descriptors();
        if self.globally_enabled && self.active_windows > 0 {
            self.enqueue_all_active(SidebarRefreshTrigger::ConfigChange, true);
        }
    }

    fn load_all(&mut self) {
        let mut fresh = sidebar_manager(&self.bridge, self.globally_enabled);
        let opts = load_options_from_config(&self.config);
        for err in fresh.discover_dirs_for_kind(Some(PluginKind::Sidebar), &self.roots, &opts) {
            tracing::warn!(%err, "sidebar plugin discovery issue");
        }
        self.manager = fresh;
        self.queue.clear();
        self.rebuild_schedules(true);
    }

    /// Reports every plugin this worker holds once it has loaded them unasked: on its first
    /// discovery and when plugins are switched on. The preview worker reports `ReloadedAll`
    /// itself, and a second one from here would reload an open plugin preview again.
    fn announce_health(&self) {
        for desc in self.manager.descriptors() {
            self.emit(SidebarEvent::Change(PluginChange::HealthChanged {
                plugin_id: desc.manifest.id,
            }));
        }
    }

    fn handle_reload_plugin(&mut self, plugin_id: &str) {
        let prev_sidebar_only = self.is_sidebar_only_plugin(plugin_id);
        match self.manager.reload_plugin(plugin_id) {
            Ok(()) => {
                self.rebuild_schedules(false);
                if let Some(sched) = self.schedules.get_mut(plugin_id) {
                    sched.last_refreshed = None;
                }
                self.publish_descriptors();
                if self.globally_enabled && self.is_plugin_active(plugin_id) {
                    self.enqueue_refresh(
                        plugin_id.to_owned(),
                        SidebarRefreshTrigger::ConfigChange,
                        self.current_epoch,
                        self.active_windows > 0,
                    );
                }
                self.emit_control_change(
                    plugin_id,
                    prev_sidebar_only,
                    PluginChange::PluginReloaded {
                        plugin_id: plugin_id.to_owned(),
                    },
                );
            }
            Err(LuauError::PluginNotFound(_)) => {
                if manifest_exists_for_sidebar(&self.roots, plugin_id) {
                    self.rediscover_all();
                    let sidebar_only = self.is_sidebar_only_plugin(plugin_id);
                    self.emit_control_change(
                        plugin_id,
                        sidebar_only,
                        PluginChange::PluginReloaded {
                            plugin_id: plugin_id.to_owned(),
                        },
                    );
                }
            }
            Err(err) => {
                tracing::warn!(plugin_id = %plugin_id, %err, "sidebar plugin reload failed");
                self.schedules.remove(plugin_id);
                self.publish_descriptors();
                self.emit(SidebarEvent::PluginCleared {
                    plugin_id: plugin_id.to_owned(),
                    epoch: self.current_epoch,
                });
                self.emit_control_change(
                    plugin_id,
                    prev_sidebar_only,
                    PluginChange::PluginReloaded {
                        plugin_id: plugin_id.to_owned(),
                    },
                );
            }
        }
    }

    fn handle_set_enabled(&mut self, plugin_id: &str, enabled: bool, granted: BTreeSet<String>) {
        self.config.set_enabled(plugin_id, enabled, granted.clone());
        let sidebar_only = self.is_sidebar_only_plugin(plugin_id);
        match self
            .manager
            .set_enabled_with_consent(plugin_id, enabled, granted)
        {
            Ok(()) => {
                self.rebuild_schedules(false);
                self.publish_descriptors();
                if enabled {
                    if self.globally_enabled && self.is_plugin_active(plugin_id) {
                        self.enqueue_refresh(
                            plugin_id.to_owned(),
                            SidebarRefreshTrigger::Startup,
                            self.current_epoch,
                            false,
                        );
                    }
                } else {
                    self.queue.retain(|job| job.plugin_id != plugin_id);
                    self.emit(SidebarEvent::PluginCleared {
                        plugin_id: plugin_id.to_owned(),
                        epoch: self.current_epoch,
                    });
                }
                self.emit_control_change(
                    plugin_id,
                    sidebar_only,
                    PluginChange::EnabledChanged {
                        plugin_id: plugin_id.to_owned(),
                        enabled,
                    },
                );
            }
            Err(LuauError::PluginNotFound(_)) => {}
            Err(err) => {
                tracing::warn!(
                    plugin_id = %plugin_id,
                    enabled,
                    %err,
                    "sidebar plugin enable toggle failed"
                );
                self.publish_descriptors();
                self.emit_control_change(
                    plugin_id,
                    sidebar_only,
                    PluginChange::EnabledChanged {
                        plugin_id: plugin_id.to_owned(),
                        enabled,
                    },
                );
            }
        }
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
        self.apply_manager_config(plugin_id, overrides);
    }

    fn handle_reset_settings(&mut self, plugin_id: &str) {
        self.config.reset_plugin_settings(plugin_id);
        self.apply_manager_config(plugin_id, serde_json::Map::new());
    }

    fn apply_manager_config(
        &mut self,
        plugin_id: &str,
        overrides: serde_json::Map<String, serde_json::Value>,
    ) {
        let sidebar_only = self.is_sidebar_only_plugin(plugin_id);
        match self.manager.update_config(plugin_id, overrides) {
            Ok(()) => {
                self.publish_descriptors();
                if self.globally_enabled && self.is_plugin_active(plugin_id) {
                    self.enqueue_refresh(
                        plugin_id.to_owned(),
                        SidebarRefreshTrigger::ConfigChange,
                        self.current_epoch,
                        false,
                    );
                }
                self.emit_control_change(
                    plugin_id,
                    sidebar_only,
                    PluginChange::ConfigChanged {
                        plugin_id: plugin_id.to_owned(),
                    },
                );
            }
            Err(LuauError::PluginNotFound(_)) => {}
            Err(err) => {
                tracing::warn!(plugin_id = %plugin_id, %err, "sidebar plugin config update failed");
                self.publish_descriptors();
                self.emit_control_change(
                    plugin_id,
                    sidebar_only,
                    PluginChange::ConfigChanged {
                        plugin_id: plugin_id.to_owned(),
                    },
                );
            }
        }
    }

    fn handle_invoke_action(&mut self, req: ActionRequest) {
        if !self.globally_enabled || !self.is_plugin_active(&req.plugin_id) {
            return;
        }
        let Some(job_guard) = self.cancel.begin_job(&req.plugin_id, false) else {
            return;
        };
        let ctx = SidebarActionCtx {
            section_id: req.section_id,
            item_id: req.item_id,
            action_id: req.action_id,
        };
        let _http_policy_guard = self
            .unix_http_policy_for(&req.plugin_id)
            .map(|policy| self.bridge.push_unix_http_policy(&req.plugin_id, policy));
        let _cancel_guard = self
            .bridge
            .push_cancel(Cancellation::from(job_guard.flag()));
        let _clip_guard = self.bridge.allow_clipboard_scoped();
        let outcome = self
            .manager
            .on_sidebar_action(&req.plugin_id, &ctx, job_guard.flag());
        drop(_clip_guard);
        drop(_cancel_guard);
        drop(_http_policy_guard);

        match outcome {
            Ok(result) => {
                if job_guard.is_cancelled() {
                    return;
                }
                self.publish_descriptors();
                if let Some(res) = result {
                    let should_refresh = res.refresh;
                    if res.open_uri.is_some() || res.copy_text.is_some() {
                        self.emit(SidebarEvent::ActionCompleted {
                            plugin_id: req.plugin_id.clone(),
                            action_epoch: req.action_epoch,
                            window_id: req.window_id,
                            open_uri: res.open_uri,
                            copy_text: res.copy_text,
                        });
                    }
                    if should_refresh {
                        self.enqueue_refresh(
                            req.plugin_id,
                            SidebarRefreshTrigger::Action,
                            self.current_epoch,
                            false,
                        );
                    }
                }
            }
            Err(LuauError::Cancelled { .. }) => {}
            Err(err) => {
                tracing::warn!(plugin_id = %req.plugin_id, %err, "sidebar action hook failed");
                self.publish_descriptors();
                self.emit(SidebarEvent::Change(PluginChange::HealthChanged {
                    plugin_id: req.plugin_id,
                }));
            }
        }
    }

    fn run_refresh_job(&mut self, job: QueuedRefresh) {
        if !self.globally_enabled || !self.is_plugin_active(&job.plugin_id) {
            return;
        }
        let Some(job_guard) = self.cancel.begin_job(&job.plugin_id, job.requires_window) else {
            return;
        };
        let ctx = SidebarRefreshCtx {
            trigger: job.trigger,
        };
        let _http_policy_guard = self
            .unix_http_policy_for(&job.plugin_id)
            .map(|policy| self.bridge.push_unix_http_policy(&job.plugin_id, policy));
        let _cancel_guard = self
            .bridge
            .push_cancel(Cancellation::from(job_guard.flag()));
        let outcome = self
            .manager
            .sidebar_items(&job.plugin_id, &ctx, job_guard.flag());
        drop(_cancel_guard);
        drop(_http_policy_guard);

        let now = Instant::now();
        match outcome {
            Ok(snapshot) => {
                if job_guard.is_cancelled() {
                    return;
                }
                self.record_refresh_time(&job.plugin_id, now);
                self.publish_descriptors();
                self.emit(SidebarEvent::SnapshotUpdated {
                    plugin_id: job.plugin_id,
                    snapshot: snapshot.unwrap_or_default(),
                    epoch: job.epoch.max(self.current_epoch),
                });
            }
            Err(LuauError::Cancelled { .. }) => {}
            Err(err) => {
                tracing::warn!(plugin_id = %job.plugin_id, %err, "sidebar_items hook failed");
                self.record_refresh_time(&job.plugin_id, now);
                self.publish_descriptors();
                self.emit(SidebarEvent::Change(PluginChange::HealthChanged {
                    plugin_id: job.plugin_id,
                }));
            }
        }
    }

    fn record_refresh_time(&mut self, plugin_id: &str, now: Instant) {
        if let Some(sched) = self.schedules.get_mut(plugin_id) {
            sched.last_refreshed = Some(now);
            sched.next_due = sched.interval.map(|interval| now + interval);
        }
    }

    fn pop_next_job(&mut self) -> Option<QueuedRefresh> {
        if let Some(job) = self.queue.pop_front() {
            return Some(job);
        }
        if !self.globally_enabled || self.active_windows == 0 {
            return None;
        }
        let now = Instant::now();
        let next_due_id = self
            .schedules
            .iter()
            .filter_map(|(id, sched)| {
                sched
                    .next_due
                    .filter(|&due| due <= now)
                    .map(|due| (id, due))
            })
            .min_by_key(|(_, due)| *due)
            .map(|(id, _)| id.clone())?;
        if let Some(sched) = self.schedules.get_mut(&next_due_id) {
            sched.next_due = sched.interval.map(|interval| now + interval);
        }
        Some(QueuedRefresh {
            plugin_id: next_due_id,
            trigger: SidebarRefreshTrigger::Interval,
            epoch: self.current_epoch,
            requires_window: true,
        })
    }

    fn enqueue_refresh(
        &mut self,
        plugin_id: String,
        trigger: SidebarRefreshTrigger,
        epoch: u64,
        requires_window: bool,
    ) {
        if let Some(existing) = self.queue.iter_mut().find(|j| j.plugin_id == plugin_id) {
            existing.trigger = trigger;
            existing.epoch = existing.epoch.max(epoch);
            existing.requires_window &= requires_window;
            return;
        }
        self.queue.push_back(QueuedRefresh {
            plugin_id,
            trigger,
            epoch,
            requires_window,
        });
    }

    fn enqueue_all_active(&mut self, trigger: SidebarRefreshTrigger, requires_window: bool) {
        let ids: Vec<String> = self
            .active_sidebar_plugins()
            .into_iter()
            .map(|d| d.manifest.id)
            .collect();
        let epoch = self.current_epoch;
        for plugin_id in ids {
            self.enqueue_refresh(plugin_id, trigger, epoch, requires_window);
        }
    }

    fn rebuild_schedules(&mut self, reset_times: bool) {
        let prev = if reset_times {
            HashMap::new()
        } else {
            std::mem::take(&mut self.schedules)
        };
        let mut next = HashMap::new();
        for desc in self.active_sidebar_plugins() {
            let interval = desc
                .manifest
                .sidebar
                .as_ref()
                .and_then(|s| s.refresh_interval_ms)
                .map(|ms| {
                    Duration::from_millis(ms.clamp(
                        MIN_SIDEBAR_REFRESH_INTERVAL_MS,
                        MAX_SIDEBAR_REFRESH_INTERVAL_MS,
                    ))
                });
            let (last_refreshed, next_due) = match prev.get(&desc.manifest.id) {
                Some(old) => (
                    old.last_refreshed,
                    old.last_refreshed.and_then(|t| interval.map(|iv| t + iv)),
                ),
                None => (None, None),
            };
            next.insert(
                desc.manifest.id,
                PluginSchedule {
                    interval,
                    next_due,
                    last_refreshed,
                },
            );
        }
        self.schedules = next;
    }

    fn unix_http_policy_for(&self, plugin_id: &str) -> Option<UnixHttpPolicyContext> {
        let desc = self.manager.descriptor(plugin_id)?;
        if !desc.manifest.has_capability(Capability::UnixHttp) {
            return None;
        }
        let policy = desc.manifest.unix_http.as_ref()?;
        Some(UnixHttpPolicyContext {
            allowed_sockets: policy.allowed_sockets.clone(),
            allowed_paths: policy.allowed_paths.clone(),
        })
    }

    fn active_sidebar_plugins(&self) -> Vec<PluginDescriptor> {
        self.manager
            .descriptors()
            .into_iter()
            .filter(|d| {
                d.enabled
                    && matches!(d.health, PluginHealth::Active)
                    && d.manifest.has_kind(PluginKind::Sidebar)
            })
            .collect()
    }

    fn is_plugin_active(&self, plugin_id: &str) -> bool {
        self.manager.descriptor(plugin_id).is_some_and(|d| {
            d.enabled
                && matches!(d.health, PluginHealth::Active)
                && d.manifest.has_kind(PluginKind::Sidebar)
        })
    }

    /// Single-owner `PluginChange` rule: sidebar worker emits `PluginChange` ONLY when the
    /// plugin declares neither `Preview` nor `Annotations`.
    fn is_sidebar_only_plugin(&self, plugin_id: &str) -> bool {
        self.manager.descriptor(plugin_id).is_some_and(|d| {
            !d.manifest.has_kind(PluginKind::Preview)
                && !d.manifest.has_kind(PluginKind::Annotations)
        })
    }

    fn emit_control_change(
        &self,
        plugin_id: &str,
        fallback_sidebar_only: bool,
        change: PluginChange,
    ) {
        let sidebar_only = self
            .manager
            .descriptor(plugin_id)
            .map_or(fallback_sidebar_only, |d| {
                !d.manifest.has_kind(PluginKind::Preview)
                    && !d.manifest.has_kind(PluginKind::Annotations)
            });
        if sidebar_only {
            self.emit(SidebarEvent::Change(change));
        } else {
            self.emit(SidebarEvent::Wake);
        }
    }
}

fn manifest_exists_for_sidebar(roots: &[(PathBuf, PluginSource)], plugin_id: &str) -> bool {
    for (root, _) in roots {
        let Ok(entries) = std::fs::read_dir(root) else {
            continue;
        };
        for entry in entries.flatten() {
            let manifest_path = entry.path().join("manifest.toml");
            let Ok(content) = std::fs::read_to_string(&manifest_path) else {
                continue;
            };
            if let Ok(manifest) = PluginManifest::from_toml_str(&content)
                && manifest.id == plugin_id
                && manifest.has_kind(PluginKind::Sidebar)
            {
                return true;
            }
        }
    }
    false
}
