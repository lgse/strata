// SPDX-License-Identifier: MIT

//! Dedicated off-UI-thread annotation worker (`strata-luau-annotator`).
//!
//! Owns a `PluginKind::Annotations`-filtered [`PluginManager`], [`ScopeWatcher`],
//! [`AnnotationCache`], [`ScopeEpochTable`], and shared [`StrataHostBridge`].
//! All `canonicalize()`, marker probing, `exclude_paths` `~/` expansion, `.git`
//! gitfile validation, and Luau `annotate_directory` calls run exclusively on this thread.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::os::unix::fs::MetadataExt;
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
    AnnotateTrigger, DirectoryAnnotateCtx, DirectoryAnnotation, DirectoryEntryInfo,
    MAX_ANNOTATE_INPUT_ENTRIES, MAX_CHILD_MARKER_PROBES, PluginDescriptor, PluginHealth,
    PluginKind, PluginManifest, PluginSource, ProcessScope,
};
use strata_preview::sandbox::Cancellation;

use super::cache::{AnnotationCache, CacheLookup, CachedAnnotation, ScopeEpochTable};
use super::compose::{
    ComposedDirectoryAnnotation, PluginAnnotationInput, compose_directory_annotations,
};
use super::git_scope::{
    ResolvedGitScope, build_scope_watch_spec, merge_watch_root_paths, resolve_git_scope,
    resolve_watch_root_path,
};
use crate::plugins::bridge::{ProcessPolicyContext, StrataHostBridge, WorkspaceProcessContext};
use crate::plugins::worker::load_options_from_config;
use crate::plugins::{DescriptorStore, PluginChange};

/// Navigation coalescing window before invoking annotation plugins on a newly visible directory.
const NAV_COALESCE: Duration = Duration::from_millis(30);
/// Debounce window for working-tree edits reported via `DirChanged`.
const DIR_CHANGE_DEBOUNCE: Duration = Duration::from_millis(150);
/// Per-scope-root cooldown for unconditional `WindowFocused` epoch bumps.
const FOCUS_COOLDOWN: Duration = Duration::from_secs(1);
/// Maximum worker sleep interval while idle.
const IDLE_POLL_INTERVAL: Duration = Duration::from_millis(250);
/// Maximum parent directories walked when probing `[annotations].ancestor_markers`.
const MAX_ANCESTOR_DEPTH: usize = 64;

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

    /// Immediately cancels any running job (used on service shutdown).
    pub(crate) fn cancel_all(&self) {
        let guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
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

/// Commands sent from `PluginService` to the `strata-luau-annotator` worker thread.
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
    },
    SetSetting {
        plugin_id: String,
        overrides: serde_json::Map<String, serde_json::Value>,
    },
    ResetSettings {
        plugin_id: String,
    },
    WakeScopes,
    Shutdown,
}

/// Events delivered from `strata-luau-annotator` back to the UI-thread `PluginService`.
pub(crate) enum AnnotatorEvent {
    AnnotationReady {
        location: Location,
        scope_root: Option<PathBuf>,
        composed: ComposedDirectoryAnnotation,
    },
    Change(PluginChange),
    Wake,
}

/// Startup bundle passed to [`spawn_annotator`].
pub(crate) struct AnnotatorInit {
    pub(crate) service_id: u64,
    pub(crate) manager: PluginManager,
    pub(crate) bridge: Arc<StrataHostBridge>,
    pub(crate) descriptors: Arc<DescriptorStore>,
    pub(crate) active_cancel: Arc<ActiveJobCancel>,
    pub(crate) roots: Vec<(PathBuf, PluginSource)>,
    pub(crate) config: PluginsConfig,
    pub(crate) globally_enabled: bool,
    pub(crate) deliver: Arc<dyn Fn(u64, AnnotatorEvent) + Send + Sync>,
}

/// Spawns the dedicated `strata-luau-annotator` background thread.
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

struct DirSnapshot {
    entries: Vec<DirectoryEntryInfo>,
    entries_truncated: bool,
    direct_subdirs: Vec<String>,
}

struct DirJobCtx<'a> {
    location: &'a Location,
    canonical_dir: &'a Path,
    snapshot: &'a DirSnapshot,
    trigger: AnnotateTrigger,
    job_guard: &'a JobCancelGuard,
}

struct MatchedPluginScope {
    scope_root: Option<PathBuf>,
    rel_dir: Option<String>,
    matched_children: Vec<String>,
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
            manager: init.manager,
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
            AnnotatorCmd::SetEnabled { plugin_id, enabled } => {
                self.handle_set_enabled(&plugin_id, enabled);
            }
            AnnotatorCmd::SetSetting {
                plugin_id,
                overrides,
            } => self.handle_update_config(&plugin_id, overrides),
            AnnotatorCmd::ResetSettings { plugin_id } => self.handle_reset_settings(&plugin_id),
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
            let Some(canon) = self.resolve_cached_canonical(&loc) else {
                continue;
            };
            let roots = self
                .dir_scope_roots
                .get(&canon)
                .cloned()
                .unwrap_or_default();
            if roots.is_empty() {
                if self.allow_focus_key(&canon, now, &mut touched_keys) {
                    self.cache.invalidate_dir(&canon);
                    self.schedule_immediate(loc, now, AnnotateTrigger::Focus);
                }
                continue;
            }
            let mut any_bumped = false;
            for root in &roots {
                if self.allow_focus_key(root, now, &mut touched_keys) {
                    self.epochs.bump(root);
                    any_bumped = true;
                }
            }
            if any_bumped {
                self.schedule_immediate(loc, now, AnnotateTrigger::Focus);
            }
        }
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

    fn handle_set_globally_enabled(&mut self, enabled: bool) {
        self.globally_enabled = enabled;
        if !enabled {
            self.pending_jobs.clear();
            self.pending_dir_changes.clear();
            self.cache.clear();
            self.epochs.clear();
            self.clear_watches();
            return;
        }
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
        self.bridge.clear_all_process_policies();
        let mut fresh = build_annotation_manager(&self.bridge);
        let opts = load_options_from_config(&self.config);
        for err in fresh.discover_dirs_for_kind(Some(PluginKind::Annotations), &self.roots, &opts) {
            tracing::warn!(%err, "annotation plugin discovery issue");
        }
        self.manager = fresh;
        self.config_rev = self.config_rev.wrapping_add(1);
        self.cache.clear();
        self.publish_descriptors();
        self.requeue_all_visible(AnnotateTrigger::ConfigChange);
        self.sync_scope_watcher();
    }

    fn handle_reload_plugin(&mut self, plugin_id: &str) {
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

    fn handle_set_enabled(&mut self, plugin_id: &str, enabled: bool) {
        self.config.set_enabled(plugin_id, enabled);
        match self.manager.set_enabled(plugin_id, enabled) {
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
        let mut scope_roots_for_dir: Vec<PathBuf> = Vec::new();
        let mut primary_scope_root: Option<PathBuf> = None;
        let mut results: Vec<(PluginManifest, PluginSource, DirectoryAnnotation)> = Vec::new();
        let mut any_metrics_updated = false;

        for desc in active_plugins {
            if job.job_guard.is_cancelled() || !self.globally_enabled {
                return;
            }
            let Some(matched) =
                probe_plugin_match(job.canonical_dir, &job.snapshot.direct_subdirs, desc)
            else {
                continue;
            };
            if let Some(ref root) = matched.scope_root {
                if primary_scope_root.is_none() {
                    primary_scope_root = Some(root.clone());
                }
                if !scope_roots_for_dir.contains(root) {
                    scope_roots_for_dir.push(root.clone());
                }
            }
            match self.evaluate_plugin(desc, job, &matched) {
                PluginEvalOutcome::Produced { annotation, ran_vm } => {
                    any_metrics_updated |= ran_vm;
                    if let Some(ann) = annotation {
                        results.push((desc.manifest.clone(), desc.source, ann));
                    }
                }
                PluginEvalOutcome::Cancelled => return,
                PluginEvalOutcome::Failed => {}
            }
        }

        if job.job_guard.is_cancelled() || !self.globally_enabled {
            return;
        }
        self.dir_scope_roots
            .insert(job.canonical_dir.to_path_buf(), scope_roots_for_dir);
        self.sync_scope_watcher();
        if any_metrics_updated {
            self.publish_descriptors();
        }
        let inputs: Vec<PluginAnnotationInput<'_>> = results
            .iter()
            .map(|(manifest, source, annotation)| PluginAnnotationInput {
                manifest,
                source: *source,
                annotation,
            })
            .collect();
        let composed = compose_directory_annotations(&inputs);
        self.emit(AnnotatorEvent::AnnotationReady {
            location: job.location.clone(),
            scope_root: primary_scope_root,
            composed,
        });
    }

    fn evaluate_plugin(
        &mut self,
        desc: &PluginDescriptor,
        job: &DirJobCtx<'_>,
        matched: &MatchedPluginScope,
    ) -> PluginEvalOutcome {
        let plugin_id = desc.manifest.id.as_str();
        let scope_epoch = matched
            .scope_root
            .as_deref()
            .map_or(0, |root| self.epochs.epoch(root));
        let now = Instant::now();

        if let Some(cached) = self.cache.get(&CacheLookup {
            plugin_id,
            canonical_dir: job.canonical_dir,
            scope_root: matched.scope_root.as_deref(),
            scope_epoch,
            config_rev: self.config_rev,
            now,
        }) {
            return PluginEvalOutcome::Produced {
                annotation: cached,
                ran_vm: false,
            };
        }

        let git_scope = matched.scope_root.as_deref().and_then(resolve_git_scope);
        let present_watch_paths =
            collect_present_watch_paths(desc, matched.scope_root.as_deref(), git_scope.as_ref());
        let ctx = build_directory_ctx(job, matched, scope_epoch, present_watch_paths);

        let policy = build_process_policy_context(
            desc,
            job.canonical_dir,
            matched.scope_root.as_deref(),
            git_scope.as_ref(),
        );
        let _policy_guard = self.bridge.push_process_policy(plugin_id, policy);
        let _cancel_guard = self
            .bridge
            .push_cancel(Cancellation::from(job.job_guard.flag()));

        let outcome = self
            .manager
            .annotate_directory(plugin_id, &ctx, job.job_guard.flag());

        match outcome {
            Ok(annotation) => {
                if job.job_guard.is_cancelled() {
                    return PluginEvalOutcome::Cancelled;
                }
                self.cache.insert(
                    plugin_id.to_owned(),
                    job.canonical_dir.to_path_buf(),
                    CachedAnnotation {
                        scope_root: matched.scope_root.clone(),
                        scope_epoch,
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
                    plugin_id: plugin_id.to_owned(),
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

enum PluginEvalOutcome {
    Produced {
        annotation: Option<DirectoryAnnotation>,
        ran_vm: bool,
    },
    Cancelled,
    Failed,
}

/// Creates a `PluginManager` configured with the annotation CPU and wall-clock budgets.
pub(crate) fn build_annotation_manager(bridge: &Arc<StrataHostBridge>) -> PluginManager {
    PluginManager::new(Arc::clone(bridge) as Arc<dyn strata_luau::PluginHostBridge>)
        .with_annotate_budget(ANNOTATE_INTERRUPT_BUDGET)
        .with_annotate_wall_clock_budget(ANNOTATE_WALL_CLOCK_BUDGET)
}

fn read_directory_snapshot(canonical_dir: &Path) -> Option<DirSnapshot> {
    let read_dir = fs::read_dir(canonical_dir).ok()?;
    let mut entries = Vec::new();
    let mut entries_truncated = false;
    let mut direct_subdirs = Vec::new();

    for item in read_dir {
        let Ok(entry) = item else {
            continue;
        };
        if entries.len() >= MAX_ANNOTATE_INPUT_ENTRIES {
            entries_truncated = true;
            break;
        }
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let is_hidden = name.starts_with('.');
        let sym_meta = fs::symlink_metadata(&path).ok();
        let is_symlink = sym_meta
            .as_ref()
            .is_some_and(|m| m.file_type().is_symlink());
        let is_dir = if is_symlink {
            fs::metadata(&path).is_ok_and(|m| m.is_dir())
        } else {
            sym_meta.as_ref().is_some_and(fs::Metadata::is_dir)
        };
        if is_dir {
            direct_subdirs.push(name.clone());
        }
        entries.push(DirectoryEntryInfo {
            name,
            is_dir,
            is_symlink,
            is_hidden,
        });
    }

    entries.sort_by(|a, b| a.name.cmp(&b.name));
    direct_subdirs.sort();
    direct_subdirs.truncate(MAX_CHILD_MARKER_PROBES);
    Some(DirSnapshot {
        entries,
        entries_truncated,
        direct_subdirs,
    })
}

fn probe_plugin_match(
    canonical_dir: &Path,
    direct_subdirs: &[String],
    desc: &PluginDescriptor,
) -> Option<MatchedPluginScope> {
    let matcher = desc.manifest.annotations.as_ref()?;
    let (scope_root, rel_dir) = find_ancestor_scope_root(canonical_dir, &matcher.ancestor_markers);
    if is_path_excluded(desc, canonical_dir, scope_root.as_deref()) {
        return None;
    }
    let matched_children =
        probe_child_markers(canonical_dir, direct_subdirs, &matcher.child_markers);
    let has_markers = !matcher.ancestor_markers.is_empty() || !matcher.child_markers.is_empty();
    if has_markers && scope_root.is_none() && matched_children.is_empty() {
        return None;
    }
    Some(MatchedPluginScope {
        scope_root,
        rel_dir,
        matched_children,
    })
}

/// Walks upward from `canonical_dir` (stopping at filesystem mount boundaries or `MAX_ANCESTOR_DEPTH`
/// levels) to locate the nearest ancestor containing any marker in `ancestor_markers`.
pub(crate) fn find_ancestor_scope_root(
    canonical_dir: &Path,
    ancestor_markers: &[String],
) -> (Option<PathBuf>, Option<String>) {
    if ancestor_markers.is_empty() {
        return (None, None);
    }
    let Ok(start_dev) = fs::metadata(canonical_dir).map(|m| m.dev()) else {
        return (None, None);
    };
    let mut cur = canonical_dir;
    for _ in 0..=MAX_ANCESTOR_DEPTH {
        let Ok(cur_dev) = fs::metadata(cur).map(|m| m.dev()) else {
            break;
        };
        if cur_dev != start_dev {
            break;
        }
        if ancestor_markers
            .iter()
            .any(|marker| fs::symlink_metadata(cur.join(marker)).is_ok())
        {
            let rel = canonical_dir
                .strip_prefix(cur)
                .ok()
                .map(path_to_posix_string)
                .unwrap_or_default();
            return (Some(cur.to_path_buf()), Some(rel));
        }
        let Some(parent) = cur.parent() else {
            break;
        };
        if parent == cur {
            break;
        }
        cur = parent;
    }
    (None, None)
}

fn path_to_posix_string(rel: &Path) -> String {
    let parts: Vec<String> = rel
        .components()
        .filter_map(|c| match c {
            std::path::Component::Normal(seg) => Some(seg.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();
    parts.join("/")
}

fn probe_child_markers(
    canonical_dir: &Path,
    direct_subdirs: &[String],
    child_markers: &[String],
) -> Vec<String> {
    if child_markers.is_empty() || direct_subdirs.is_empty() {
        return Vec::new();
    }
    let mut matched = Vec::new();
    for subdir in direct_subdirs.iter().take(MAX_CHILD_MARKER_PROBES) {
        let dir_path = canonical_dir.join(subdir);
        if child_markers
            .iter()
            .any(|marker| fs::symlink_metadata(dir_path.join(marker)).is_ok())
        {
            matched.push(subdir.clone());
        }
    }
    matched
}

/// Host-side `exclude_paths_setting` check with `~/` expansion (without exposing `$HOME` to Luau).
pub(crate) fn is_path_excluded(
    desc: &PluginDescriptor,
    canonical_dir: &Path,
    scope_root: Option<&Path>,
) -> bool {
    let Some(setting_key) = desc
        .manifest
        .annotations
        .as_ref()
        .and_then(|a| a.exclude_paths_setting.as_deref())
    else {
        return false;
    };
    let Some(serde_json::Value::Array(items)) = desc.settings.get(setting_key) else {
        return false;
    };
    let home = std::env::var_os("HOME").map(PathBuf::from);
    items.iter().any(|val| {
        let Some(raw) = val.as_str() else {
            return false;
        };
        matches_excluded_prefix(raw, home.as_deref(), canonical_dir, scope_root)
    })
}

pub(crate) fn matches_excluded_prefix(
    raw: &str,
    home: Option<&Path>,
    canonical_dir: &Path,
    scope_root: Option<&Path>,
) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return false;
    }
    let expanded = expand_tilde(trimmed, home);
    let Some(expanded) = expanded else {
        return false;
    };
    let candidate_canon = fs::canonicalize(&expanded).ok();
    let matches_path = |target: &Path| {
        target.starts_with(&expanded)
            || candidate_canon
                .as_deref()
                .is_some_and(|c| target.starts_with(c))
    };
    matches_path(canonical_dir) || scope_root.is_some_and(matches_path)
}

fn expand_tilde(raw: &str, home: Option<&Path>) -> Option<PathBuf> {
    if raw == "~" {
        return home.map(Path::to_path_buf);
    }
    if let Some(rest) = raw.strip_prefix("~/") {
        return home.map(|h| h.join(rest));
    }
    Some(PathBuf::from(raw))
}

fn collect_present_watch_paths(
    desc: &PluginDescriptor,
    scope_root: Option<&Path>,
    git_scope: Option<&ResolvedGitScope>,
) -> Vec<String> {
    let Some(root) = scope_root else {
        return Vec::new();
    };
    let Some(matcher) = desc.manifest.annotations.as_ref() else {
        return Vec::new();
    };
    let mut present = Vec::new();
    for rel in &matcher.watch_root_paths {
        let resolved = resolve_watch_root_path(root, git_scope, rel);
        if fs::symlink_metadata(&resolved).is_ok() {
            present.push(rel.clone());
        }
    }
    present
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

fn build_process_policy_context(
    desc: &PluginDescriptor,
    canonical_dir: &Path,
    scope_root: Option<&Path>,
    git_scope: Option<&ResolvedGitScope>,
) -> ProcessPolicyContext {
    let policy = desc.manifest.process.as_ref();
    let scope = policy.map_or(ProcessScope::ActiveFile, |p| p.scope);
    let allowed_programs = policy
        .map(|p| p.allowed_programs.clone())
        .unwrap_or_default();

    let workspace = match scope {
        ProcessScope::ActiveFile => None,
        ProcessScope::Directory => Some(WorkspaceProcessContext {
            root: canonical_dir.to_path_buf(),
            default_cwd_rel: PathBuf::new(),
            extra_ro_binds: Vec::new(),
            host_env: Vec::new(),
            git_scope_active: false,
        }),
        ProcessScope::AncestorRoot => scope_root.map(|root| {
            let default_cwd_rel = canonical_dir
                .strip_prefix(root)
                .unwrap_or_else(|_| Path::new(""))
                .to_path_buf();
            let (extra_ro_binds, host_env, git_scope_active) = match git_scope {
                Some(gs) => (gs.extra_ro_binds.clone(), gs.host_env.clone(), true),
                None => (Vec::new(), Vec::new(), false),
            };
            WorkspaceProcessContext {
                root: root.to_path_buf(),
                default_cwd_rel,
                extra_ro_binds,
                host_env,
                git_scope_active,
            }
        }),
    };

    ProcessPolicyContext {
        scope,
        allowed_programs,
        workspace,
    }
}

fn manifest_exists_for_annotations(roots: &[(PathBuf, PluginSource)], plugin_id: &str) -> bool {
    for (root, _) in roots {
        let Ok(entries) = fs::read_dir(root) else {
            continue;
        };
        for entry in entries.flatten() {
            let manifest_path = entry.path().join("manifest.toml");
            let Ok(content) = fs::read_to_string(&manifest_path) else {
                continue;
            };
            if let Ok(manifest) = PluginManifest::from_toml_str(&content)
                && manifest.id == plugin_id
                && manifest.has_kind(PluginKind::Annotations)
            {
                return true;
            }
        }
    }
    false
}
