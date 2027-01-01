// SPDX-License-Identifier: MIT

//! Dedicated off-UI-thread search-provider plugin worker (`strata-luau-search`).
//!
//! Owns a `PluginKind::Search`-filtered [`PluginManager`], a dedicated [`StrataHostBridge`]
//! with per-plugin `[unix_http]` policies, and cooperative cancellation via [`SearchCancel`].
//! Plugins run only when the user asks for a query; nothing here runs in the background.
//! Every query is answered exactly once, with [`SearchOutcome::Cancelled`] when it is dropped.

use std::collections::{BTreeSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};

use strata_desktop::settings::plugins::PluginsConfig;
use strata_luau::{LuauError, PluginManager, SEARCH_INTERRUPT_BUDGET, SEARCH_WALL_CLOCK_BUDGET};
use strata_plugin_ir::{Capability, PluginHealth, PluginKind, PluginSource, SearchResponse};
use strata_preview::sandbox::Cancellation;

use super::SearchOutcome;
use crate::plugins::bridge::{StrataHostBridge, UnixHttpPolicyContext};
use crate::plugins::cancel::{JobCancel, JobKey};
use crate::plugins::worker::load_options_from_config;
use crate::plugins::workers::{manifest_exists_for_kind, reports_changes_as};
use crate::plugins::{DescriptorStore, PluginChange};

/// Shared cancellation handle allowing the UI thread to abort an in-flight search hook
/// immediately on a newer query from the same requester, disable, reload, or shutdown.
pub(crate) type SearchCancel = JobCancel<SearchJob>;

pub(crate) struct SearchJob {
    requester: u64,
    plugin_id: String,
}

impl JobKey for SearchJob {
    fn plugin_id(&self) -> &str {
        &self.plugin_id
    }
}

impl SearchCancel {
    /// A requester shows one provider's answer at a time, so any older query of its own is stale.
    pub(crate) fn cancel_requester(&self, requester: u64) {
        self.cancel_where(|job| job.requester == requester);
    }
}

pub(crate) enum SearchCmd {
    Query {
        requester: u64,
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
    Answered {
        request_id: u64,
        outcome: SearchOutcome,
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
            worker.run(&rx);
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

/// Keeps only results whose path exists, and says whether each is a directory from what is on
/// disk rather than from what the plugin claimed.
fn existing_results(mut response: SearchResponse) -> SearchResponse {
    response
        .results
        .retain_mut(|result| match std::fs::metadata(&result.path) {
            Ok(meta) => {
                result.is_directory = meta.is_dir();
                true
            }
            Err(_) => false,
        });
    response
}

struct QueuedQuery {
    requester: u64,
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

    /// Takes in every command waiting before each query, so a newer query or a disable drops
    /// the queries it supersedes before they run.
    fn run(&mut self, rx: &Receiver<SearchCmd>) {
        loop {
            while let Ok(cmd) = rx.try_recv() {
                if !self.handle_cmd(cmd) {
                    return;
                }
            }
            if let Some(job) = self.queue.pop_front() {
                self.run_query(job);
                continue;
            }
            let Ok(cmd) = rx.recv() else { return };
            if !self.handle_cmd(cmd) {
                return;
            }
        }
    }

    fn emit(&self, event: SearchEvent) {
        (self.deliver)(self.service_id, event);
    }

    fn answer(&self, request_id: u64, outcome: SearchOutcome) {
        self.emit(SearchEvent::Answered {
            request_id,
            outcome,
        });
    }

    fn publish_descriptors(&self) {
        self.descriptors.update_search(self.manager.descriptors());
    }

    /// Returns `false` once the worker should stop.
    fn handle_cmd(&mut self, cmd: SearchCmd) -> bool {
        match cmd {
            SearchCmd::Query {
                requester,
                plugin_id,
                query,
                request_id,
            } => {
                self.drop_queued(|queued| queued.requester == requester);
                self.queue.push_back(QueuedQuery {
                    requester,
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
            SearchCmd::ReloadPlugin { plugin_id } => self.handle_reload_plugin(&plugin_id),
            SearchCmd::SetEnabled {
                plugin_id,
                enabled,
                granted,
            } => self.handle_set_enabled(&plugin_id, enabled, granted),
            SearchCmd::SetSetting {
                plugin_id,
                overrides,
            } => {
                let entry = self.config.plugins.entry(plugin_id.clone()).or_default();
                entry.settings = overrides.clone().into_iter().collect();
                self.apply_manager_config(&plugin_id, overrides);
            }
            SearchCmd::ResetSettings { plugin_id } => {
                self.config.reset_plugin_settings(&plugin_id);
                self.apply_manager_config(&plugin_id, serde_json::Map::new());
            }
            #[cfg(test)]
            SearchCmd::Barrier(reply) => {
                let _ = reply.send(());
            }
            SearchCmd::Shutdown => return false,
        }
        true
    }

    fn drop_queued(&mut self, matches: impl Fn(&QueuedQuery) -> bool) {
        let (dropped, kept): (VecDeque<_>, VecDeque<_>) = std::mem::take(&mut self.queue)
            .into_iter()
            .partition(matches);
        self.queue = kept;
        for job in dropped {
            self.answer(job.request_id, SearchOutcome::Cancelled);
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
        let search_only = self.is_search_only_plugin(plugin_id);
        match self.manager.reload_plugin(plugin_id) {
            Ok(()) => {}
            Err(LuauError::PluginNotFound(_)) => {
                if !manifest_exists_for_kind(&self.roots, plugin_id, PluginKind::Search) {
                    return;
                }
                self.load_all();
            }
            Err(err) => {
                tracing::warn!(plugin_id = %plugin_id, %err, "search plugin reload failed");
            }
        }
        self.publish_descriptors();
        self.emit_control_change(
            plugin_id,
            search_only,
            PluginChange::PluginReloaded {
                plugin_id: plugin_id.to_owned(),
            },
        );
    }

    fn handle_set_enabled(&mut self, plugin_id: &str, enabled: bool, granted: BTreeSet<String>) {
        self.config.set_enabled(plugin_id, enabled, granted.clone());
        let search_only = self.is_search_only_plugin(plugin_id);
        match self
            .manager
            .set_enabled_with_consent(plugin_id, enabled, granted)
        {
            Ok(()) if !enabled => self.drop_queued(|queued| queued.plugin_id == plugin_id),
            Ok(()) => {}
            Err(LuauError::PluginNotFound(_)) => return,
            Err(err) => tracing::warn!(
                plugin_id = %plugin_id,
                enabled,
                %err,
                "search plugin enable toggle failed"
            ),
        }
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

    fn apply_manager_config(
        &mut self,
        plugin_id: &str,
        overrides: serde_json::Map<String, serde_json::Value>,
    ) {
        let search_only = self.is_search_only_plugin(plugin_id);
        match self.manager.update_config(plugin_id, overrides) {
            Ok(()) => {}
            Err(LuauError::PluginNotFound(_)) => return,
            Err(err) => {
                tracing::warn!(plugin_id = %plugin_id, %err, "search plugin config update failed");
            }
        }
        self.publish_descriptors();
        self.emit_control_change(
            plugin_id,
            search_only,
            PluginChange::ConfigChanged {
                plugin_id: plugin_id.to_owned(),
            },
        );
    }

    fn run_query(&mut self, job: QueuedQuery) {
        let outcome = self.search(&job);
        self.answer(job.request_id, outcome);
    }

    fn search(&mut self, job: &QueuedQuery) -> SearchOutcome {
        if !self.globally_enabled || !self.is_plugin_active(&job.plugin_id) {
            return SearchOutcome::Unavailable;
        }
        let key = SearchJob {
            requester: job.requester,
            plugin_id: job.plugin_id.clone(),
        };
        let Some(job_guard) = self.cancel.begin_job(key, |(), _| true) else {
            return SearchOutcome::Unavailable;
        };
        let outcome = {
            let _http_policy_guard = self
                .unix_http_policy_for(&job.plugin_id)
                .map(|policy| self.bridge.push_unix_http_policy(&job.plugin_id, policy));
            let _cancel_guard = self
                .bridge
                .push_cancel(Cancellation::from(job_guard.flag()));
            self.manager
                .search(&job.plugin_id, &job.query, job_guard.flag())
        };
        match outcome {
            _ if job_guard.is_cancelled() => SearchOutcome::Cancelled,
            Ok(response) => {
                self.publish_descriptors();
                SearchOutcome::Results(existing_results(response.unwrap_or_default()))
            }
            Err(LuauError::Cancelled { .. }) => SearchOutcome::Cancelled,
            Err(LuauError::PluginNotFound(_) | LuauError::PluginDisabled(_)) => {
                SearchOutcome::Unavailable
            }
            Err(err) => {
                tracing::warn!(plugin_id = %job.plugin_id, %err, "search hook failed");
                self.publish_descriptors();
                self.emit(SearchEvent::Change(PluginChange::HealthChanged {
                    plugin_id: job.plugin_id.clone(),
                }));
                // The traceback below the first line is in Settings, with the plugin's health.
                let message = err.to_string();
                SearchOutcome::Failed(message.lines().next().unwrap_or_default().to_owned())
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

    fn is_search_only_plugin(&self, plugin_id: &str) -> bool {
        self.manager
            .descriptor(plugin_id)
            .is_some_and(|d| reports_changes_as(&d.manifest, PluginKind::Search))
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
                reports_changes_as(&d.manifest, PluginKind::Search)
            });
        if search_only {
            self.emit(SearchEvent::Change(change));
        } else {
            self.emit(SearchEvent::Wake);
        }
    }
}
