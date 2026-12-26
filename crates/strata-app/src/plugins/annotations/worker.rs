// SPDX-License-Identifier: MIT

//! Dedicated off-UI-thread annotation worker (`strata-luau-annotator`).
//!
//! Owns a `PluginKind::Annotations`-filtered [`PluginManager`], [`ScopeWatcher`],
//! [`AnnotationCache`], [`ScopeEpochTable`], and shared [`StrataHostBridge`].
//! All `canonicalize()`, marker probing, `exclude_paths` `~/` expansion, `.git`
//! gitfile validation, and Luau `annotate_directory` calls run exclusively on this thread.

use std::cmp::Reverse;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use strata_core::model::Location;
use strata_desktop::settings::plugins::PluginsConfig;
use strata_luau::{
    ANNOTATE_INTERRUPT_BUDGET, ANNOTATE_WALL_CLOCK_BUDGET, LuauError, PluginManager, ScopeWatcher,
};
use strata_plugin_ir::{
    AnnotateTrigger, DirectoryAnnotateCtx, DirectoryAnnotation, PluginDescriptor, PluginHealth,
    PluginKind, PluginManifest, PluginSource,
};
use strata_preview::sandbox::Cancellation;

use super::cache::{AnnotationCache, CacheLookup, CachedAnnotation, ScopeEpochTable};
use super::compose::{
    ComposedDirectoryAnnotation, PluginAnnotationInput, compose_directory_annotations,
};
use super::git_scope::{build_scope_watch_spec, merge_watch_root_paths, resolve_git_scope};
use super::probe::{
    DirSnapshot, MatchedPluginScope, build_process_policy_context, collect_present_watch_paths,
    manifest_exists_for_annotations, probe_plugin_match, read_directory_snapshot,
};
use crate::plugins::bridge::StrataHostBridge;
use crate::plugins::worker::load_options_from_config;
use crate::plugins::{DescriptorStore, PluginChange, PluginText};

const NAV_COALESCE: Duration = Duration::from_millis(30);
const DIR_CHANGE_DEBOUNCE: Duration = Duration::from_millis(150);
const FOCUS_COOLDOWN: Duration = Duration::from_secs(1);
const IDLE_POLL_INTERVAL: Duration = Duration::from_millis(250);

/// Shared lock-protected cancellation state allowing the UI thread to immediately abort an
/// in-flight annotation job whose directory leaves all live windows' visible sets or when
/// `plugins_enabled` is toggled off.
pub(crate) struct ActiveJobCancel {
    state: Mutex<ActiveJobState>,
}

struct ActiveJobState {
    globally_enabled: bool,
    visible: HashSet<Location>,
    running: Option<(Location, Arc<AtomicBool>)>,
}

impl ActiveJobCancel {
    pub(crate) fn new(globally_enabled: bool) -> Self {
        Self {
            state: Mutex::new(ActiveJobState {
                globally_enabled,
                visible: HashSet::new(),
                running: None,
            }),
        }
    }

    /// Updates the union of visible locations across all live windows, cancelling any in-flight
    /// job whose directory is no longer visible.
    pub(crate) fn set_visible(&self, targets: &[Location]) {
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        guard.visible = targets.iter().cloned().collect();
        if let Some((ref loc, ref flag)) = guard.running
            && !guard.visible.contains(loc)
        {
            flag.store(true, Ordering::Release);
        }
    }

    /// Updates the global enabled flag, immediately cancelling any running job when disabled.
    pub(crate) fn set_globally_enabled(&self, enabled: bool) {
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        guard.globally_enabled = enabled;
        if !enabled && let Some((_, ref flag)) = guard.running {
            flag.store(true, Ordering::Release);
        }
    }

    /// Immediately cancels any running job and blocks new jobs from starting (used on shutdown).
    pub(crate) fn cancel_all(&self) {
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        guard.globally_enabled = false;
        if let Some((_, ref flag)) = guard.running {
            flag.store(true, Ordering::Release);
        }
    }

    fn begin_job(self: &Arc<Self>, loc: &Location) -> Option<JobCancelGuard> {
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if !guard.globally_enabled || !guard.visible.contains(loc) {
            return None;
        }
        let flag = Arc::new(AtomicBool::new(false));
        guard.running = Some((loc.clone(), Arc::clone(&flag)));
        Some(JobCancelGuard {
            active: Arc::clone(self),
            flag,
        })
    }
}

struct JobCancelGuard {
    active: Arc<ActiveJobCancel>,
    flag: Arc<AtomicBool>,
}

impl JobCancelGuard {
    fn flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.flag)
    }

    fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::Acquire)
    }
}

impl Drop for JobCancelGuard {
    fn drop(&mut self) {
        let mut guard = self
            .active
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        guard.running = None;
    }
}

pub(crate) enum AnnotatorCmd {
    SyncVisibleDirs {
        targets: Vec<Location>,
    },
    DirChanged {
        location: Location,
    },
    RefreshDir {
        location: Location,
    },
    WindowFocused,
    SetGloballyEnabled(bool),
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
    WakeScopes,
    Shutdown,
}

pub(crate) enum AnnotatorEvent {
    AnnotationReady {
        location: Location,
        scope_root: Option<PathBuf>,
        composed: ComposedDirectoryAnnotation,
    },
    Change(PluginChange),
    Wake,
}

pub(crate) struct AnnotatorInit {
    pub(crate) service_id: u64,
    pub(crate) bridge: Arc<StrataHostBridge>,
    pub(crate) descriptors: Arc<DescriptorStore>,
    pub(crate) active_cancel: Arc<ActiveJobCancel>,
    pub(crate) roots: Vec<(PathBuf, PluginSource)>,
    pub(crate) config: PluginsConfig,
    pub(crate) globally_enabled: bool,
    pub(crate) deliver: Arc<dyn Fn(u64, AnnotatorEvent) + Send + Sync>,
}

pub(crate) fn spawn_annotator(
    init: AnnotatorInit,
) -> (Sender<AnnotatorCmd>, Option<JoinHandle<()>>) {
    let (tx, rx) = mpsc::channel();
    let wake_tx = tx.clone();
    let scope_watcher = ScopeWatcher::new(Some(Arc::new(move || {
        let _ = wake_tx.send(AnnotatorCmd::WakeScopes);
    })))
    .inspect_err(|err| {
        tracing::warn!(%err, "unable to initialize annotation ScopeWatcher; relying on focus/F5 invalidation");
    })
    .ok();

    let handle = thread::Builder::new()
        .name("strata-luau-annotator".to_owned())
        .spawn(move || {
            let mut worker = AnnotatorWorker::new(init, scope_watcher);
            worker.discover_initial();
            worker.run(rx);
        })
        .inspect_err(|err| tracing::warn!(%err, "failed to spawn Luau annotation worker thread"))
        .ok();
    (tx, handle)
}

#[derive(Clone, Copy)]
struct PendingJob {
    ready_at: Instant,
    trigger: AnnotateTrigger,
}

struct DirJobCtx<'a> {
    location: &'a Location,
    canonical_dir: &'a Path,
    snapshot: &'a DirSnapshot,
    trigger: AnnotateTrigger,
    job_guard: &'a JobCancelGuard,
}

struct AnnotatorWorker {
    service_id: u64,
    manager: PluginManager,
    bridge: Arc<StrataHostBridge>,
    descriptors: Arc<DescriptorStore>,
    active_cancel: Arc<ActiveJobCancel>,
    roots: Vec<(PathBuf, PluginSource)>,
    config: PluginsConfig,
    config_rev: u64,
    globally_enabled: bool,
    scope_watcher: Option<ScopeWatcher>,
    cache: AnnotationCache,
    epochs: ScopeEpochTable,
    visible_targets: Vec<Location>,
    dir_canonical_map: HashMap<Location, PathBuf>,
    dir_scope_roots: HashMap<PathBuf, Vec<PathBuf>>,
    pending_jobs: HashMap<Location, PendingJob>,
    pending_dir_changes: HashMap<Location, Instant>,
    focus_cooldowns: HashMap<PathBuf, Instant>,
    deliver: Arc<dyn Fn(u64, AnnotatorEvent) + Send + Sync>,
}

impl AnnotatorWorker {
    fn new(init: AnnotatorInit, scope_watcher: Option<ScopeWatcher>) -> Self {
        Self {
            service_id: init.service_id,
            manager: annotation_manager(&init.bridge, init.globally_enabled),
            bridge: init.bridge,
            descriptors: init.descriptors,
            active_cancel: init.active_cancel,
            roots: init.roots,
            config: init.config,
            config_rev: 1,
            globally_enabled: init.globally_enabled,
            scope_watcher,
            cache: AnnotationCache::default(),
            epochs: ScopeEpochTable::default(),
            visible_targets: Vec::new(),
            dir_canonical_map: HashMap::new(),
            dir_scope_roots: HashMap::new(),
            pending_jobs: HashMap::new(),
            pending_dir_changes: HashMap::new(),
            focus_cooldowns: HashMap::new(),
            deliver: init.deliver,
        }
    }

    /// The worker's first job, on its own thread. The service lists no annotation plugin until
    /// this has published, so starting the service waits for no plugin directory and no entry
    /// script.
    fn discover_initial(&mut self) {
        self.load_all();
        // Published even with no plugin, and then without a word: the store counts the workers
        // that have looked.
        self.publish_descriptors();
        self.announce_health();
    }

    fn run(&mut self, rx: Receiver<AnnotatorCmd>) {
        loop {
            let timeout = self.compute_wait_timeout();
            match rx.recv_timeout(timeout) {
                Ok(AnnotatorCmd::Shutdown) | Err(RecvTimeoutError::Disconnected) => {
                    self.clear_watches();
                    break;
                }
                Ok(cmd) => {
                    self.handle_cmd(cmd);
                    while let Ok(next) = rx.try_recv() {
                        if matches!(next, AnnotatorCmd::Shutdown) {
                            self.clear_watches();
                            return;
                        }
                        self.handle_cmd(next);
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
            }

            let now = Instant::now();
            self.flush_dir_changes(now);
            self.flush_scope_watcher();
            if let Some((loc, trigger)) = self.pop_next_due_job(now) {
                self.process_directory_job(&loc, trigger);
            }
        }
    }

    fn compute_wait_timeout(&mut self) -> Duration {
        let now = Instant::now();
        let mut wait = IDLE_POLL_INTERVAL;
        for job in self.pending_jobs.values() {
            wait = wait.min(job.ready_at.saturating_duration_since(now));
        }
        for &ready_at in self.pending_dir_changes.values() {
            wait = wait.min(ready_at.saturating_duration_since(now));
        }
        if let Some(watcher) = self.scope_watcher.as_mut()
            && let Some(scope_wait) = watcher.next_debounce_wait()
        {
            wait = wait.min(scope_wait);
        }
        wait
    }

    fn emit(&self, event: AnnotatorEvent) {
        (self.deliver)(self.service_id, event);
    }

    fn publish_descriptors(&self) {
        self.descriptors
            .update_annotations(self.manager.descriptors());
    }

    fn clear_watches(&mut self) {
        if let Some(watcher) = self.scope_watcher.as_mut() {
            watcher.clear();
        }
    }

    fn handle_cmd(&mut self, cmd: AnnotatorCmd) {
        match cmd {
            AnnotatorCmd::SyncVisibleDirs { targets } => self.handle_sync_visible_dirs(targets),
            AnnotatorCmd::DirChanged { location } => self.handle_dir_changed(location),
            AnnotatorCmd::RefreshDir { location } => self.handle_refresh_dir(location),
            AnnotatorCmd::WindowFocused => self.handle_window_focused(),
            AnnotatorCmd::SetGloballyEnabled(enabled) => self.handle_set_globally_enabled(enabled),
            AnnotatorCmd::ReloadAll {
                roots,
                config,
                reply,
            } => self.handle_reload_all(roots, config, reply),
            AnnotatorCmd::ReloadPlugin { plugin_id } => self.handle_reload_plugin(&plugin_id),
            AnnotatorCmd::SetEnabled {
                plugin_id,
                enabled,
                granted,
            } => self.handle_set_enabled(&plugin_id, enabled, granted),
            AnnotatorCmd::SetSetting {
                plugin_id,
                overrides,
            } => self.handle_update_config(&plugin_id, overrides),
            AnnotatorCmd::ResetSettings { plugin_id } => self.handle_reset_settings(&plugin_id),
            #[cfg(test)]
            AnnotatorCmd::Barrier(reply) => {
                let _ = reply.send(());
            }
            AnnotatorCmd::WakeScopes | AnnotatorCmd::Shutdown => {}
        }
    }

    fn handle_sync_visible_dirs(&mut self, targets: Vec<Location>) {
        let mut deduped = Vec::new();
        let mut seen = HashSet::new();
        for loc in targets {
            if loc.native_path().is_some() && seen.insert(loc.clone()) {
                deduped.push(loc);
            }
        }
        self.visible_targets = deduped;
        self.pending_jobs.retain(|loc, _| seen.contains(loc));
        self.pending_dir_changes.retain(|loc, _| seen.contains(loc));
        self.dir_canonical_map.retain(|loc, _| seen.contains(loc));

        if !self.globally_enabled {
            self.clear_watches();
            return;
        }

        let ready_at = Instant::now() + NAV_COALESCE;
        let to_schedule: Vec<Location> = self.visible_targets.clone();
        for loc in to_schedule {
            self.schedule_job(loc, ready_at, AnnotateTrigger::Load);
        }
        self.sync_scope_watcher();
    }

    fn handle_dir_changed(&mut self, location: Location) {
        if !self.globally_enabled || location.native_path().is_none() {
            return;
        }
        if !self.visible_targets.contains(&location) {
            return;
        }
        self.pending_dir_changes
            .insert(location, Instant::now() + DIR_CHANGE_DEBOUNCE);
    }

    fn handle_refresh_dir(&mut self, location: Location) {
        if !self.globally_enabled {
            return;
        }
        let Some(native) = location.native_path() else {
            return;
        };
        let Ok(canon) = fs::canonicalize(native) else {
            return;
        };
        self.cache.invalidate_dir(&canon);
        let roots = self
            .dir_scope_roots
            .get(&canon)
            .cloned()
            .unwrap_or_default();
        for root in &roots {
            self.epochs.bump(root);
        }
        let now = Instant::now();
        self.schedule_immediate(location, now, AnnotateTrigger::Manual);
        self.enqueue_visible_for_roots(&roots, now, AnnotateTrigger::Manual);
    }

    fn handle_window_focused(&mut self) {
        if !self.globally_enabled || self.visible_targets.is_empty() {
            return;
        }
        let now = Instant::now();
        let mut touched_keys = HashSet::new();
        let targets = self.visible_targets.clone();
        for loc in targets {
            self.focus_visible_dir(loc, now, &mut touched_keys);
        }
    }

    fn focus_visible_dir(
        &mut self,
        loc: Location,
        now: Instant,
        touched_keys: &mut HashSet<PathBuf>,
    ) {
        let Some(canon) = self.resolve_cached_canonical(&loc) else {
            return;
        };
        let roots = self
            .dir_scope_roots
            .get(&canon)
            .cloned()
            .unwrap_or_default();
        if roots.is_empty() {
            if self.allow_focus_key(&canon, now, touched_keys) {
                self.cache.invalidate_dir(&canon);
                self.schedule_immediate(loc, now, AnnotateTrigger::Focus);
            }
            return;
        }
        if self.bump_cooled_roots(&roots, now, touched_keys) {
            self.schedule_immediate(loc, now, AnnotateTrigger::Focus);
        }
    }

    fn bump_cooled_roots(
        &mut self,
        roots: &[PathBuf],
        now: Instant,
        touched_keys: &mut HashSet<PathBuf>,
    ) -> bool {
        let mut any_bumped = false;
        for root in roots {
            if self.allow_focus_key(root, now, touched_keys) {
                self.epochs.bump(root);
                any_bumped = true;
            }
        }
        any_bumped
    }

    fn allow_focus_key(
        &mut self,
        key: &Path,
        now: Instant,
        already_bumped_this_pass: &mut HashSet<PathBuf>,
    ) -> bool {
        if already_bumped_this_pass.contains(key) {
            return true;
        }
        let cooled_down = self
            .focus_cooldowns
            .get(key)
            .is_none_or(|&last| now.saturating_duration_since(last) >= FOCUS_COOLDOWN);
        if cooled_down {
            self.focus_cooldowns.insert(key.to_path_buf(), now);
            already_bumped_this_pass.insert(key.to_path_buf());
            true
        } else {
            false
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
        self.config_rev = self.config_rev.wrapping_add(1);
        self.cache.clear();
        self.publish_descriptors();
        if !enabled {
            self.pending_jobs.clear();
            self.pending_dir_changes.clear();
            self.epochs.clear();
            self.clear_watches();
            self.emit(AnnotatorEvent::Wake);
            return;
        }
        self.announce_health();
        let now = Instant::now();
        let targets = self.visible_targets.clone();
        for loc in targets {
            self.schedule_immediate(loc, now, AnnotateTrigger::Load);
        }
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
        self.emit(AnnotatorEvent::Wake);
        if let Some(tx) = reply {
            let _ = tx.send(());
        }
    }

    fn rediscover_all(&mut self) {
        self.load_all();
        self.config_rev = self.config_rev.wrapping_add(1);
        self.cache.clear();
        self.publish_descriptors();
        self.requeue_all_visible(AnnotateTrigger::ConfigChange);
        self.sync_scope_watcher();
    }

    fn load_all(&mut self) {
        self.bridge.clear_all_process_policies();
        let mut fresh = annotation_manager(&self.bridge, self.globally_enabled);
        let opts = load_options_from_config(&self.config);
        for err in fresh.discover_dirs_for_kind(Some(PluginKind::Annotations), &self.roots, &opts) {
            tracing::warn!(%err, "annotation plugin discovery issue");
        }
        self.manager = fresh;
    }

    /// Reports every plugin this worker holds once it has loaded them unasked: on its first
    /// discovery and when plugins are switched on. The preview worker reports `ReloadedAll`
    /// itself, and a second one from here would reload an open plugin preview again.
    fn announce_health(&self) {
        for desc in self.manager.descriptors() {
            self.emit(AnnotatorEvent::Change(PluginChange::HealthChanged {
                plugin_id: desc.manifest.id,
            }));
        }
    }

    fn handle_reload_plugin(&mut self, plugin_id: &str) {
        self.bridge.set_process_policy(plugin_id, None);
        match self.manager.reload_plugin(plugin_id) {
            Ok(()) => {
                self.config_rev = self.config_rev.wrapping_add(1);
                self.cache.invalidate_plugin(plugin_id);
                self.publish_descriptors();
                self.requeue_all_visible(AnnotateTrigger::ConfigChange);
                self.sync_scope_watcher();
                self.emit_control_change(
                    plugin_id,
                    PluginChange::PluginReloaded {
                        plugin_id: plugin_id.to_owned(),
                    },
                );
            }
            Err(LuauError::PluginNotFound(_)) => {
                // If a brand-new annotations-only plugin appeared on disk via watcher hot-reload,
                // rediscover only on the annotator without disrupting the preview worker.
                if manifest_exists_for_annotations(&self.roots, plugin_id) {
                    self.rediscover_all();
                    self.emit_control_change(
                        plugin_id,
                        PluginChange::PluginReloaded {
                            plugin_id: plugin_id.to_owned(),
                        },
                    );
                }
            }
            Err(err) => {
                tracing::warn!(plugin_id = %plugin_id, %err, "annotation plugin reload failed");
                self.config_rev = self.config_rev.wrapping_add(1);
                self.cache.invalidate_plugin(plugin_id);
                self.publish_descriptors();
                self.requeue_all_visible(AnnotateTrigger::ConfigChange);
                self.emit_control_change(
                    plugin_id,
                    PluginChange::PluginReloaded {
                        plugin_id: plugin_id.to_owned(),
                    },
                );
            }
        }
    }

    fn handle_set_enabled(&mut self, plugin_id: &str, enabled: bool, granted: BTreeSet<String>) {
        self.config.set_enabled(plugin_id, enabled, granted.clone());
        match self
            .manager
            .set_enabled_with_consent(plugin_id, enabled, granted)
        {
            Ok(()) => {
                self.config_rev = self.config_rev.wrapping_add(1);
                self.cache.invalidate_plugin(plugin_id);
                self.publish_descriptors();
                self.requeue_all_visible(AnnotateTrigger::ConfigChange);
                self.sync_scope_watcher();
                self.emit_control_change(
                    plugin_id,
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
                    "annotation plugin enable toggle failed"
                );
                self.publish_descriptors();
                self.emit_control_change(
                    plugin_id,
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
        match self.manager.update_config(plugin_id, overrides) {
            Ok(()) => {
                self.config_rev = self.config_rev.wrapping_add(1);
                self.cache.invalidate_plugin(plugin_id);
                self.publish_descriptors();
                self.requeue_all_visible(AnnotateTrigger::ConfigChange);
                self.emit_control_change(
                    plugin_id,
                    PluginChange::ConfigChanged {
                        plugin_id: plugin_id.to_owned(),
                    },
                );
            }
            Err(LuauError::PluginNotFound(_)) => {}
            Err(err) => {
                tracing::warn!(plugin_id = %plugin_id, %err, "annotation plugin config update failed");
                self.publish_descriptors();
                self.emit_control_change(
                    plugin_id,
                    PluginChange::ConfigChanged {
                        plugin_id: plugin_id.to_owned(),
                    },
                );
            }
        }
    }

    /// Emits `PluginChange` for annotations-only plugins, or `Wake` for dual-kind plugins whose
    /// `PluginChange` is already emitted by `strata-luau-worker`.
    fn emit_control_change(&self, plugin_id: &str, change: PluginChange) {
        let is_dual_kind = self
            .manager
            .descriptor(plugin_id)
            .is_some_and(|d| d.manifest.has_kind(PluginKind::Preview));
        if is_dual_kind {
            self.emit(AnnotatorEvent::Wake);
        } else {
            self.emit(AnnotatorEvent::Change(change));
        }
    }

    fn requeue_all_visible(&mut self, trigger: AnnotateTrigger) {
        if !self.globally_enabled {
            return;
        }
        let now = Instant::now();
        let targets = self.visible_targets.clone();
        for loc in targets {
            self.schedule_immediate(loc, now, trigger);
        }
    }

    fn schedule_job(&mut self, loc: Location, ready_at: Instant, trigger: AnnotateTrigger) {
        self.pending_jobs
            .entry(loc)
            .and_modify(|existing| {
                if existing.trigger == AnnotateTrigger::Load {
                    existing.ready_at = ready_at;
                }
            })
            .or_insert(PendingJob { ready_at, trigger });
    }

    fn schedule_immediate(&mut self, loc: Location, now: Instant, trigger: AnnotateTrigger) {
        self.pending_jobs.insert(
            loc,
            PendingJob {
                ready_at: now,
                trigger,
            },
        );
    }

    fn flush_dir_changes(&mut self, now: Instant) {
        let mut ready = Vec::new();
        self.pending_dir_changes.retain(|loc, ready_at| {
            if *ready_at <= now {
                ready.push(loc.clone());
                false
            } else {
                true
            }
        });
        for loc in ready {
            let Some(canon) = self.resolve_cached_canonical(&loc) else {
                continue;
            };
            self.cache.invalidate_dir(&canon);
            let roots = self
                .dir_scope_roots
                .get(&canon)
                .cloned()
                .unwrap_or_default();
            for root in &roots {
                self.epochs.bump(root);
            }
            self.schedule_immediate(loc, now, AnnotateTrigger::FsChange);
            self.enqueue_visible_for_roots(&roots, now, AnnotateTrigger::FsChange);
        }
    }

    fn flush_scope_watcher(&mut self) {
        let ready_roots = match self.scope_watcher.as_mut() {
            Some(watcher) => watcher.drain_ready(),
            None => return,
        };
        if ready_roots.is_empty() {
            return;
        }
        let now = Instant::now();
        for root in &ready_roots {
            self.epochs.bump(root);
        }
        self.enqueue_visible_for_roots(&ready_roots, now, AnnotateTrigger::FsChange);
    }

    fn enqueue_visible_for_roots(
        &mut self,
        roots: &[PathBuf],
        now: Instant,
        trigger: AnnotateTrigger,
    ) {
        if roots.is_empty() {
            return;
        }
        let root_set: HashSet<&Path> = roots.iter().map(PathBuf::as_path).collect();
        let targets = self.visible_targets.clone();
        for loc in targets {
            let Some(canon) = self.dir_canonical_map.get(&loc) else {
                continue;
            };
            let shares_root = self
                .dir_scope_roots
                .get(canon)
                .is_some_and(|r| r.iter().any(|p| root_set.contains(p.as_path())));
            if shares_root {
                self.schedule_immediate(loc, now, trigger);
            }
        }
    }

    fn pop_next_due_job(&mut self, now: Instant) -> Option<(Location, AnnotateTrigger)> {
        let next_loc = self
            .pending_jobs
            .iter()
            .filter(|(_, job)| job.ready_at <= now)
            .min_by_key(|(_, job)| job.ready_at)
            .map(|(loc, _)| loc.clone())?;
        let job = self.pending_jobs.remove(&next_loc)?;
        Some((next_loc, job.trigger))
    }

    fn resolve_cached_canonical(&mut self, loc: &Location) -> Option<PathBuf> {
        if let Some(canon) = self.dir_canonical_map.get(loc) {
            return Some(canon.clone());
        }
        let native = loc.native_path()?;
        let canon = fs::canonicalize(native).ok()?;
        self.dir_canonical_map.insert(loc.clone(), canon.clone());
        Some(canon)
    }

    fn process_directory_job(&mut self, location: &Location, trigger: AnnotateTrigger) {
        if !self.globally_enabled {
            return;
        }
        let Some(native) = location.native_path() else {
            return;
        };
        let Some(job_guard) = self.active_cancel.begin_job(location) else {
            return;
        };
        let Ok(canonical_dir) = fs::canonicalize(native) else {
            return;
        };
        self.dir_canonical_map
            .insert(location.clone(), canonical_dir.clone());

        let active_plugins = self.sorted_active_annotation_plugins();
        if active_plugins.is_empty() {
            self.dir_scope_roots.remove(&canonical_dir);
            self.sync_scope_watcher();
            if !job_guard.is_cancelled() && self.globally_enabled {
                self.emit(AnnotatorEvent::AnnotationReady {
                    location: location.clone(),
                    scope_root: None,
                    composed: ComposedDirectoryAnnotation::default(),
                });
            }
            return;
        }

        let Some(snapshot) = read_directory_snapshot(&canonical_dir) else {
            return;
        };
        let job = DirJobCtx {
            location,
            canonical_dir: &canonical_dir,
            snapshot: &snapshot,
            trigger,
            job_guard: &job_guard,
        };
        self.run_plugins_for_dir(&job, &active_plugins);
    }

    fn sorted_active_annotation_plugins(&self) -> Vec<PluginDescriptor> {
        let mut plugins: Vec<PluginDescriptor> = self
            .manager
            .descriptors()
            .into_iter()
            .filter(|d| {
                d.enabled
                    && matches!(d.health, PluginHealth::Active)
                    && d.manifest.has_kind(PluginKind::Annotations)
            })
            .collect();
        plugins.sort_by(|a, b| {
            let a_prio = a.manifest.annotations.as_ref().map_or(0, |m| m.priority);
            let b_prio = b.manifest.annotations.as_ref().map_or(0, |m| m.priority);
            (Reverse(a_prio), a.manifest.id.as_str())
                .cmp(&(Reverse(b_prio), b.manifest.id.as_str()))
        });
        plugins
    }

    fn run_plugins_for_dir(&mut self, job: &DirJobCtx<'_>, active_plugins: &[PluginDescriptor]) {
        let mut acc = DirRunAccumulator::default();
        for desc in active_plugins {
            if job.job_guard.is_cancelled() || !self.globally_enabled {
                return;
            }
            if !self.run_single_plugin_for_dir(desc, job, &mut acc) {
                return;
            }
        }
        if job.job_guard.is_cancelled() || !self.globally_enabled {
            return;
        }
        self.finish_dir_run(job, acc);
    }

    fn run_single_plugin_for_dir(
        &mut self,
        desc: &PluginDescriptor,
        job: &DirJobCtx<'_>,
        acc: &mut DirRunAccumulator,
    ) -> bool {
        let Some(matched) =
            probe_plugin_match(job.canonical_dir, &job.snapshot.direct_subdirs, desc)
        else {
            return true;
        };
        acc.record_scope_root(matched.scope_root.as_deref());
        match self.evaluate_plugin(desc, job, &matched) {
            PluginEvalOutcome::Produced { annotation, ran_vm } => {
                acc.any_metrics_updated |= ran_vm;
                if let Some(ann) = annotation {
                    acc.results
                        .push((desc.manifest.clone(), PluginText::of(desc), ann));
                }
                true
            }
            PluginEvalOutcome::Cancelled => false,
            PluginEvalOutcome::Failed => true,
        }
    }

    fn finish_dir_run(&mut self, job: &DirJobCtx<'_>, acc: DirRunAccumulator) {
        self.dir_scope_roots
            .insert(job.canonical_dir.to_path_buf(), acc.scope_roots);
        self.sync_scope_watcher();
        if acc.any_metrics_updated {
            self.publish_descriptors();
        }
        let inputs: Vec<PluginAnnotationInput<'_>> = acc
            .results
            .iter()
            .map(|(manifest, text, annotation)| PluginAnnotationInput {
                manifest,
                text: text.clone(),
                annotation,
            })
            .collect();
        let composed = compose_directory_annotations(&inputs);
        self.emit(AnnotatorEvent::AnnotationReady {
            location: job.location.clone(),
            scope_root: acc.primary_scope_root,
            composed,
        });
    }

    fn evaluate_plugin(
        &mut self,
        desc: &PluginDescriptor,
        job: &DirJobCtx<'_>,
        matched: &MatchedPluginScope,
    ) -> PluginEvalOutcome {
        let scope_epoch = matched
            .scope_root
            .as_deref()
            .map_or(0, |root| self.epochs.epoch(root));
        let eval = PluginEvalCtx {
            plugin_id: desc.manifest.id.as_str(),
            job,
            matched,
            scope_epoch,
        };
        if let Some(cached) = self.lookup_cached_annotation(&eval) {
            return PluginEvalOutcome::Produced {
                annotation: cached,
                ran_vm: false,
            };
        }
        let outcome = self.invoke_plugin_vm(desc, &eval);
        self.handle_annotate_outcome(&eval, outcome)
    }

    fn lookup_cached_annotation(
        &mut self,
        eval: &PluginEvalCtx<'_>,
    ) -> Option<Option<DirectoryAnnotation>> {
        self.cache.get(&CacheLookup {
            plugin_id: eval.plugin_id,
            canonical_dir: eval.job.canonical_dir,
            scope_root: eval.matched.scope_root.as_deref(),
            scope_epoch: eval.scope_epoch,
            config_rev: self.config_rev,
            now: Instant::now(),
        })
    }

    fn invoke_plugin_vm(
        &mut self,
        desc: &PluginDescriptor,
        eval: &PluginEvalCtx<'_>,
    ) -> Result<Option<DirectoryAnnotation>, LuauError> {
        let git_scope = eval
            .matched
            .scope_root
            .as_deref()
            .and_then(resolve_git_scope);
        let present_watch_paths = collect_present_watch_paths(
            desc,
            eval.matched.scope_root.as_deref(),
            git_scope.as_ref(),
        );
        let ctx = build_directory_ctx(
            eval.job,
            eval.matched,
            eval.scope_epoch,
            present_watch_paths,
        );
        let policy = build_process_policy_context(
            desc,
            eval.job.canonical_dir,
            eval.matched.scope_root.as_deref(),
            git_scope.as_ref(),
        );
        let _policy_guard = self.bridge.push_process_policy(eval.plugin_id, policy);
        let _cancel_guard = self
            .bridge
            .push_cancel(Cancellation::from(eval.job.job_guard.flag()));
        self.manager
            .annotate_directory(eval.plugin_id, &ctx, eval.job.job_guard.flag())
    }

    fn handle_annotate_outcome(
        &mut self,
        eval: &PluginEvalCtx<'_>,
        outcome: Result<Option<DirectoryAnnotation>, LuauError>,
    ) -> PluginEvalOutcome {
        match outcome {
            Ok(annotation) => {
                if eval.job.job_guard.is_cancelled() {
                    return PluginEvalOutcome::Cancelled;
                }
                self.cache.insert(
                    eval.plugin_id.to_owned(),
                    eval.job.canonical_dir.to_path_buf(),
                    CachedAnnotation {
                        scope_root: eval.matched.scope_root.clone(),
                        scope_epoch: eval.scope_epoch,
                        config_rev: self.config_rev,
                        result: annotation.clone(),
                        computed_at: Instant::now(),
                    },
                );
                PluginEvalOutcome::Produced {
                    annotation,
                    ran_vm: true,
                }
            }
            Err(LuauError::Cancelled { .. }) => PluginEvalOutcome::Cancelled,
            Err(_) => {
                self.publish_descriptors();
                self.emit(AnnotatorEvent::Change(PluginChange::HealthChanged {
                    plugin_id: eval.plugin_id.to_owned(),
                }));
                PluginEvalOutcome::Failed
            }
        }
    }

    fn sync_scope_watcher(&mut self) {
        if self.scope_watcher.is_none() {
            return;
        }
        if !self.globally_enabled || self.visible_targets.is_empty() {
            if let Some(watcher) = self.scope_watcher.as_mut() {
                watcher.clear();
            }
            return;
        }

        let active_plugins = self.sorted_active_annotation_plugins();
        let active_roots = self.collect_visible_scope_roots();
        let mut specs = Vec::new();
        for root in active_roots {
            let watch_paths = merge_watch_root_paths(active_plugins.iter().filter_map(|d| {
                let ann = d.manifest.annotations.as_ref()?;
                if ann.watch_root_paths.is_empty() {
                    return None;
                }
                Some(ann.watch_root_paths.as_slice())
            }));
            if watch_paths.is_empty() {
                continue;
            }
            let git_scope = resolve_git_scope(&root);
            specs.push(build_scope_watch_spec(
                &root,
                git_scope.as_ref(),
                &watch_paths,
            ));
        }
        if let Some(watcher) = self.scope_watcher.as_mut() {
            watcher.sync_scopes(specs);
        }
    }

    fn collect_visible_scope_roots(&self) -> Vec<PathBuf> {
        let mut seen = HashSet::new();
        let mut roots = Vec::new();
        for loc in &self.visible_targets {
            let Some(canon) = self.dir_canonical_map.get(loc) else {
                continue;
            };
            let Some(dir_roots) = self.dir_scope_roots.get(canon) else {
                continue;
            };
            for root in dir_roots {
                if seen.insert(root.clone()) {
                    roots.push(root.clone());
                }
            }
        }
        roots
    }
}

struct PluginEvalCtx<'a> {
    plugin_id: &'a str,
    job: &'a DirJobCtx<'a>,
    matched: &'a MatchedPluginScope,
    scope_epoch: u64,
}

#[derive(Default)]
struct DirRunAccumulator {
    scope_roots: Vec<PathBuf>,
    primary_scope_root: Option<PathBuf>,
    results: Vec<(PluginManifest, PluginText, DirectoryAnnotation)>,
    any_metrics_updated: bool,
}

impl DirRunAccumulator {
    fn record_scope_root(&mut self, scope_root: Option<&Path>) {
        let Some(root) = scope_root else {
            return;
        };
        if self.primary_scope_root.is_none() {
            self.primary_scope_root = Some(root.to_path_buf());
        }
        if !self.scope_roots.iter().any(|existing| existing == root) {
            self.scope_roots.push(root.to_path_buf());
        }
    }
}

enum PluginEvalOutcome {
    Produced {
        annotation: Option<DirectoryAnnotation>,
        ran_vm: bool,
    },
    Cancelled,
    Failed,
}

/// A manager for annotation plugins. With plugins switched off globally it only lists manifests,
/// so no entry script and no hook of any plugin runs.
fn annotation_manager(bridge: &Arc<StrataHostBridge>, globally_enabled: bool) -> PluginManager {
    PluginManager::new(Arc::clone(bridge) as Arc<dyn strata_luau::PluginHostBridge>)
        .with_annotate_budget(ANNOTATE_INTERRUPT_BUDGET)
        .with_annotate_wall_clock_budget(ANNOTATE_WALL_CLOCK_BUDGET)
        .with_manifests_only(!globally_enabled)
}

fn build_directory_ctx(
    job: &DirJobCtx<'_>,
    matched: &MatchedPluginScope,
    scope_epoch: u64,
    present_watch_paths: Vec<String>,
) -> DirectoryAnnotateCtx {
    DirectoryAnnotateCtx {
        dir: job.canonical_dir.to_string_lossy().into_owned(),
        scope_root: matched
            .scope_root
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned()),
        rel_dir: matched.rel_dir.clone(),
        scope_epoch,
        matched_children: matched.matched_children.clone(),
        present_watch_paths,
        entries: job.snapshot.entries.clone(),
        entries_truncated: job.snapshot.entries_truncated,
        config: serde_json::Map::new(),
        trigger: job.trigger,
    }
}
