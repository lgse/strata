// SPDX-License-Identifier: MIT

//! Dedicated off-UI-thread search-provider plugin worker (`strata-luau-search`).
//!
//! Owns a `PluginKind::Search`-filtered [`PluginManager`], a dedicated [`StrataHostBridge`]
//! with per-plugin `[unix_http]` policies, and cooperative cancellation via [`SearchCancel`].
//! Plugins run only when the user asks for a query; nothing here runs in the background.

use std::collections::{BTreeSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};

use strata_desktop::settings::plugins::PluginsConfig;
use strata_luau::{LuauError, PluginManager, SEARCH_INTERRUPT_BUDGET, SEARCH_WALL_CLOCK_BUDGET};
use strata_plugin_ir::{Capability, PluginHealth, PluginKind, PluginManifest, PluginSource};
use strata_preview::sandbox::Cancellation;

use crate::plugins::bridge::{StrataHostBridge, UnixHttpPolicyContext};
use crate::plugins::worker::load_options_from_config;
use crate::plugins::{DescriptorStore, PluginChange};

const UNAVAILABLE: &str = "the search provider is not available";

/// Shared cancellation handle allowing the UI thread to abort an in-flight search hook
/// immediately on a newer query, disable, reload, or shutdown.
pub(crate) struct SearchCancel {
    state: Mutex<SearchCancelState>,
}

struct SearchCancelState {
    globally_enabled: bool,
    running: Option<(u64, Arc<AtomicBool>)>,
}

impl SearchCancel {
    pub(crate) fn new(globally_enabled: bool) -> Self {
        Self {
            state: Mutex::new(SearchCancelState {
                globally_enabled,
                running: None,
            }),
        }
    }

    pub(crate) fn set_globally_enabled(&self, enabled: bool) {
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        guard.globally_enabled = enabled;
        if !enabled && let Some((_, ref flag)) = guard.running {
            flag.store(true, Ordering::Release);
        }
    }

    pub(crate) fn cancel_running(&self) {
        let guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, ref flag)) = guard.running {
            flag.store(true, Ordering::Release);
        }
    }

    pub(crate) fn cancel_all(&self) {
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        guard.globally_enabled = false;
        if let Some((_, ref flag)) = guard.running {
            flag.store(true, Ordering::Release);
        }
    }

    fn begin_job(self: &Arc<Self>, request_id: u64) -> Option<SearchJobGuard> {
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if !guard.globally_enabled {
            return None;
        }
        let flag = Arc::new(AtomicBool::new(false));
        guard.running = Some((request_id, Arc::clone(&flag)));
        Some(SearchJobGuard {
            cancel: Arc::clone(self),
            flag,
        })
    }
}

struct SearchJobGuard {
    cancel: Arc<SearchCancel>,
    flag: Arc<AtomicBool>,
}

impl SearchJobGuard {
    fn flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.flag)
    }

    fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::Acquire)
    }
}

impl Drop for SearchJobGuard {
    fn drop(&mut self) {
        let mut guard = self
            .cancel
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        guard.running = None;
    }
}

pub(crate) enum SearchCmd {
    Query {
        plugin_id: String,
        query: String,
        request_id: u64,
    },
    SetGloballyEnabled {
        enabled: bool,
    },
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
    SetSetting {
        plugin_id: String,
        overrides: serde_json::Map<String, serde_json::Value>,
    },
    ResetSettings {
        plugin_id: String,
    },
    /// Answered once every command sent before it has been handled.
    #[cfg(test)]
    Barrier(Sender<()>),
    Shutdown,
}

pub(crate) enum SearchEvent {
    Results {
        request_id: u64,
        response: strata_plugin_ir::SearchResponse,
    },
    Failed {
        request_id: u64,
        message: String,
    },
    Cancelled {
        request_id: u64,
    },
    Change(PluginChange),
    Wake,
}

pub(crate) struct SearchInit {
    pub(crate) service_id: u64,
    pub(crate) bridge: Arc<StrataHostBridge>,
    pub(crate) descriptors: Arc<DescriptorStore>,
    pub(crate) cancel: Arc<SearchCancel>,
    pub(crate) roots: Vec<(PathBuf, PluginSource)>,
    pub(crate) config: PluginsConfig,
    pub(crate) globally_enabled: bool,
    pub(crate) deliver: Arc<dyn Fn(u64, SearchEvent) + Send + Sync>,
}

pub(crate) fn spawn_search_worker(init: SearchInit) -> (Sender<SearchCmd>, Option<JoinHandle<()>>) {
    let (tx, rx) = mpsc::channel();
    let handle = thread::Builder::new()
        .name("strata-luau-search".to_owned())
        .spawn(move || {
            let mut worker = SearchWorker::new(init);
            worker.discover_initial();
            worker.run(rx);
        })
        .inspect_err(|err| tracing::warn!(%err, "failed to spawn Luau search worker thread"))
        .ok();
    (tx, handle)
}

fn search_manager(bridge: &Arc<StrataHostBridge>, globally_enabled: bool) -> PluginManager {
    PluginManager::new(Arc::clone(bridge) as Arc<dyn strata_luau::PluginHostBridge>)
        .with_search_budget(SEARCH_INTERRUPT_BUDGET)
        .with_search_wall_clock_budget(SEARCH_WALL_CLOCK_BUDGET)
        .with_manifests_only(!globally_enabled)
}

struct QueuedQuery {
    plugin_id: String,
    query: String,
    request_id: u64,
}

struct SearchWorker {
    service_id: u64,
    manager: PluginManager,
    bridge: Arc<StrataHostBridge>,
    descriptors: Arc<DescriptorStore>,
    cancel: Arc<SearchCancel>,
    roots: Vec<(PathBuf, PluginSource)>,
    config: PluginsConfig,
    globally_enabled: bool,
    queue: VecDeque<QueuedQuery>,
    deliver: Arc<dyn Fn(u64, SearchEvent) + Send + Sync>,
}

impl SearchWorker {
    fn new(init: SearchInit) -> Self {
        let bridge = init.bridge;
        bridge.set_clipboard_allowed(false);
        Self {
            service_id: init.service_id,
            manager: search_manager(&bridge, init.globally_enabled),
            bridge,
            descriptors: init.descriptors,
            cancel: init.cancel,
            roots: init.roots,
            config: init.config,
            globally_enabled: init.globally_enabled,
            queue: VecDeque::new(),
            deliver: init.deliver,
        }
    }

    fn discover_initial(&mut self) {
        self.load_all();
        self.publish_descriptors();
        self.announce_health();
    }

    fn run(&mut self, rx: Receiver<SearchCmd>) {
        loop {
            if let Some(job) = self.queue.pop_front() {
                self.run_query(job);
                continue;
            }
            match rx.recv() {
                Ok(SearchCmd::Shutdown) | Err(_) => break,
                Ok(cmd) => {
                    self.handle_cmd(cmd);
                    while let Ok(next) = rx.try_recv() {
                        if matches!(next, SearchCmd::Shutdown) {
                            return;
                        }
                        self.handle_cmd(next);
                    }
                }
            }
        }
    }

    fn emit(&self, event: SearchEvent) {
        (self.deliver)(self.service_id, event);
    }

    fn publish_descriptors(&self) {
        self.descriptors.update_search(self.manager.descriptors());
    }

    fn handle_cmd(&mut self, cmd: SearchCmd) {
        match cmd {
            SearchCmd::Query {
                plugin_id,
                query,
                request_id,
            } => {
                // Only the newest query for a plugin is worth running.
                self.queue.retain(|queued| queued.plugin_id != plugin_id);
                self.queue.push_back(QueuedQuery {
                    plugin_id,
                    query,
                    request_id,
                });
            }
            SearchCmd::SetGloballyEnabled { enabled } => {
                self.handle_set_globally_enabled(enabled);
            }
            SearchCmd::ReloadAll {
                roots,
                config,
                reply,
            } => {
                self.handle_reload_all(roots, config);
                if let Some(tx) = reply {
                    let _ = tx.send(());
                }
            }
            SearchCmd::ReloadPlugin { plugin_id } => {
                self.handle_reload_plugin(&plugin_id);
            }
            SearchCmd::SetEnabled {
                plugin_id,
                enabled,
                granted,
            } => {
                self.handle_set_enabled(&plugin_id, enabled, granted);
            }
            SearchCmd::SetSetting {
                plugin_id,
                overrides,
            } => {
                self.handle_update_config(&plugin_id, overrides);
            }
            SearchCmd::ResetSettings { plugin_id } => {
                self.handle_reset_settings(&plugin_id);
            }
            #[cfg(test)]
            SearchCmd::Barrier(reply) => {
                let _ = reply.send(());
            }
            SearchCmd::Shutdown => {}
        }
    }

    fn handle_set_globally_enabled(&mut self, enabled: bool) {
        if self.globally_enabled == enabled {
            return;
        }
        self.globally_enabled = enabled;
        self.load_all();
        self.publish_descriptors();
        if !enabled {
            self.emit(SearchEvent::Wake);
            return;
        }
        self.announce_health();
    }

    fn load_all(&mut self) {
        let mut fresh = search_manager(&self.bridge, self.globally_enabled);
        let opts = load_options_from_config(&self.config);
        for err in fresh.discover_dirs_for_kind(Some(PluginKind::Search), &self.roots, &opts) {
            tracing::warn!(%err, "search plugin discovery issue");
        }
        self.manager = fresh;
    }

    fn announce_health(&self) {
        for desc in self.manager.descriptors() {
            self.emit(SearchEvent::Change(PluginChange::HealthChanged {
                plugin_id: desc.manifest.id,
            }));
        }
    }

    fn handle_reload_all(&mut self, roots: Vec<(PathBuf, PluginSource)>, config: PluginsConfig) {
        self.roots = roots;
        self.config = config;
        self.load_all();
        self.publish_descriptors();
        self.emit(SearchEvent::Wake);
    }

    fn handle_reload_plugin(&mut self, plugin_id: &str) {
        let prev_search_only = self.is_search_only_plugin(plugin_id);
        match self.manager.reload_plugin(plugin_id) {
            Ok(()) => {
                self.publish_descriptors();
                self.emit_control_change(
                    plugin_id,
                    prev_search_only,
                    PluginChange::PluginReloaded {
                        plugin_id: plugin_id.to_owned(),
                    },
                );
            }
            Err(LuauError::PluginNotFound(_)) => {
                if manifest_exists_for_search(&self.roots, plugin_id) {
                    self.load_all();
                    self.publish_descriptors();
                    let search_only = self.is_search_only_plugin(plugin_id);
                    self.emit_control_change(
                        plugin_id,
                        search_only,
                        PluginChange::PluginReloaded {
                            plugin_id: plugin_id.to_owned(),
                        },
                    );
                }
            }
            Err(err) => {
                tracing::warn!(plugin_id = %plugin_id, %err, "search plugin reload failed");
                self.publish_descriptors();
                self.emit_control_change(
                    plugin_id,
                    prev_search_only,
                    PluginChange::PluginReloaded {
                        plugin_id: plugin_id.to_owned(),
                    },
                );
            }
        }
    }

    fn handle_set_enabled(&mut self, plugin_id: &str, enabled: bool, granted: BTreeSet<String>) {
        self.config.set_enabled(plugin_id, enabled, granted.clone());
        let search_only = self.is_search_only_plugin(plugin_id);
        match self
            .manager
            .set_enabled_with_consent(plugin_id, enabled, granted)
        {
            Ok(()) => {
                self.publish_descriptors();
                if !enabled {
                    self.queue.retain(|queued| queued.plugin_id != plugin_id);
                }
                self.emit_control_change(
                    plugin_id,
                    search_only,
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
                    "search plugin enable toggle failed"
                );
                self.publish_descriptors();
                self.emit_control_change(
                    plugin_id,
                    search_only,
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
        let search_only = self.is_search_only_plugin(plugin_id);
        match self.manager.update_config(plugin_id, overrides) {
            Ok(()) => {
                self.publish_descriptors();
                self.emit_control_change(
                    plugin_id,
                    search_only,
                    PluginChange::ConfigChanged {
                        plugin_id: plugin_id.to_owned(),
                    },
                );
            }
            Err(LuauError::PluginNotFound(_)) => {}
            Err(err) => {
                tracing::warn!(plugin_id = %plugin_id, %err, "search plugin config update failed");
                self.publish_descriptors();
                self.emit_control_change(
                    plugin_id,
                    search_only,
                    PluginChange::ConfigChanged {
                        plugin_id: plugin_id.to_owned(),
                    },
                );
            }
        }
    }

    fn handle_reset_settings(&mut self, plugin_id: &str) {
        self.config.reset_plugin_settings(plugin_id);
        let search_only = self.is_search_only_plugin(plugin_id);
        match self
            .manager
            .update_config(plugin_id, serde_json::Map::new())
        {
            Ok(()) => {
                self.publish_descriptors();
                self.emit_control_change(
                    plugin_id,
                    search_only,
                    PluginChange::ConfigChanged {
                        plugin_id: plugin_id.to_owned(),
                    },
                );
            }
            Err(LuauError::PluginNotFound(_)) => {}
            Err(err) => {
                tracing::warn!(plugin_id = %plugin_id, %err, "search plugin config reset failed");
                self.publish_descriptors();
                self.emit_control_change(
                    plugin_id,
                    search_only,
                    PluginChange::ConfigChanged {
                        plugin_id: plugin_id.to_owned(),
                    },
                );
            }
        }
    }

    fn run_query(&mut self, job: QueuedQuery) {
        if !self.globally_enabled || !self.is_plugin_active(&job.plugin_id) {
            self.emit(SearchEvent::Failed {
                request_id: job.request_id,
                message: UNAVAILABLE.to_owned(),
            });
            return;
        }
        let Some(job_guard) = self.cancel.begin_job(job.request_id) else {
            self.emit(SearchEvent::Failed {
                request_id: job.request_id,
                message: UNAVAILABLE.to_owned(),
            });
            return;
        };
        let _http_policy_guard = self
            .unix_http_policy_for(&job.plugin_id)
            .map(|policy| self.bridge.push_unix_http_policy(&job.plugin_id, policy));
        let _cancel_guard = self
            .bridge
            .push_cancel(Cancellation::from(job_guard.flag()));
        let outcome = self
            .manager
            .search(&job.plugin_id, &job.query, job_guard.flag());
        drop(_cancel_guard);
        drop(_http_policy_guard);

        match outcome {
            Ok(response) => {
                if job_guard.is_cancelled() {
                    self.emit(SearchEvent::Cancelled {
                        request_id: job.request_id,
                    });
                    return;
                }
                self.publish_descriptors();
                self.emit(SearchEvent::Results {
                    request_id: job.request_id,
                    response: response.unwrap_or_default(),
                });
            }
            Err(LuauError::Cancelled { .. }) => {
                self.emit(SearchEvent::Cancelled {
                    request_id: job.request_id,
                });
            }
            Err(LuauError::PluginNotFound(_)) | Err(LuauError::PluginDisabled(_)) => {
                self.emit(SearchEvent::Failed {
                    request_id: job.request_id,
                    message: UNAVAILABLE.to_owned(),
                });
            }
            Err(err) => {
                tracing::warn!(plugin_id = %job.plugin_id, %err, "search hook failed");
                self.publish_descriptors();
                self.emit(SearchEvent::Change(PluginChange::HealthChanged {
                    plugin_id: job.plugin_id.clone(),
                }));
                self.emit(SearchEvent::Failed {
                    request_id: job.request_id,
                    message: err.to_string(),
                });
            }
        }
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

    fn is_plugin_active(&self, plugin_id: &str) -> bool {
        self.manager.descriptor(plugin_id).is_some_and(|d| {
            d.enabled
                && matches!(d.health, PluginHealth::Active)
                && d.manifest.has_kind(PluginKind::Search)
        })
    }

    /// Single-owner `PluginChange` rule: the search worker emits `PluginChange` only when the
    /// plugin declares none of the other kinds.
    fn is_search_only_plugin(&self, plugin_id: &str) -> bool {
        self.manager.descriptor(plugin_id).is_some_and(|d| {
            !d.manifest.has_kind(PluginKind::Preview)
                && !d.manifest.has_kind(PluginKind::Annotations)
                && !d.manifest.has_kind(PluginKind::Sidebar)
        })
    }

    fn emit_control_change(
        &self,
        plugin_id: &str,
        fallback_search_only: bool,
        change: PluginChange,
    ) {
        let search_only = self
            .manager
            .descriptor(plugin_id)
            .map_or(fallback_search_only, |d| {
                !d.manifest.has_kind(PluginKind::Preview)
                    && !d.manifest.has_kind(PluginKind::Annotations)
                    && !d.manifest.has_kind(PluginKind::Sidebar)
            });
        if search_only {
            self.emit(SearchEvent::Change(change));
        } else {
            self.emit(SearchEvent::Wake);
        }
    }
}

fn manifest_exists_for_search(roots: &[(PathBuf, PluginSource)], plugin_id: &str) -> bool {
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
                && manifest.has_kind(PluginKind::Search)
            {
                return true;
            }
        }
    }
    false
}
