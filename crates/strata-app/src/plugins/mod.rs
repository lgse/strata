// SPDX-License-Identifier: MIT

//! Process-wide Luau plugin service, off-UI-thread worker, and window `Part`.

mod bridge;
pub(crate) mod images;
mod theme_sync;
mod worker;

#[cfg(test)]
mod tests;

use std::cell::{Cell, RefCell};
use std::cmp::Reverse;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, PoisonError, RwLock};
use std::thread::JoinHandle;
use std::time::Duration;

use rune::{El, Tx};
use strata_core::model::FileEntry;
use strata_desktop::settings::plugins::{
    PluginsConfig, bundled_plugins_dirs, load_plugins_config, plugins_config_path, plugins_dir,
    queue_save_plugins_config,
};
use strata_fs::services::{ListenerGuard, Listeners};
use strata_kit::look::Look;
use strata_luau::{PluginManager, ThemeInfo};
use strata_plugin_ir::{
    PanelCtx, PanelPreview, PluginDescriptor, PluginFindStatus, PluginHealth, PluginKeyEvent,
    PluginKind, PluginSource, PreviewCtx, SimplePreview,
};

pub(crate) use images::DecodedPluginImage;
pub(crate) use theme_sync::{is_light_look, theme_info_from_look};

use bridge::{StrataHostBridge, TimerRegistry};
use worker::{
    WorkerCmd, WorkerEvent, WorkerInit, WorkerShared, load_options_from_config, spawn_worker,
};

use crate::{
    App,
    slots::{Frame, Later, Part, Place, Scope, Setup, WeakLater},
};

const PORTAL_RELOAD_WAIT: Duration = Duration::from_millis(500);

static NEXT_SERVICE_ID: AtomicU64 = AtomicU64::new(1);

thread_local! {
    /// Process-wide shared `PluginService` on the UI thread.
    static SHARED_SERVICE: RefCell<Weak<PluginService>> = const { RefCell::new(Weak::new()) };
    /// Optional strong handle kept alive across windows until explicit shutdown or test teardown.
    static PINNED_SERVICE: RefCell<Option<Rc<PluginService>>> = const { RefCell::new(None) };
    /// Registry of live `PluginService` instances by ID for safe worker-to-UI delivery.
    static SERVICES: RefCell<HashMap<u64, Weak<PluginService>>> = RefCell::new(HashMap::new());
}

/// Service-level change event delivered to UI observers across windows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PluginChange {
    ReloadedAll,
    PluginReloaded {
        plugin_id: String,
    },
    EnabledChanged {
        plugin_id: String,
        enabled: bool,
    },
    OverrideBuiltinChanged {
        plugin_id: String,
        override_builtin: bool,
    },
    ConfigChanged {
        plugin_id: String,
    },
    HealthChanged {
        plugin_id: String,
    },
}

/// Result of attempting to open a file preview with a plugin.
pub(crate) enum PluginOpenOutcome {
    Simple {
        plugin_name: String,
        preview: Box<SimplePreview>,
        decoded_image: Option<DecodedPluginImage>,
    },
    Panel {
        plugin_name: String,
        panel: Box<PanelPreview>,
        decoded_paths: HashMap<String, DecodedPluginImage>,
    },
    Fallback,
    Cancelled,
    Error {
        plugin_name: String,
        message: String,
        traceback: String,
    },
}

/// Interactive update emitted by an open plugin preview session.
pub(crate) enum PluginSessionEvent {
    PanelUpdated {
        panel: Box<PanelPreview>,
        decoded_paths: HashMap<String, DecodedPluginImage>,
        find_status: Option<PluginFindStatus>,
        update_find_status: bool,
    },
    FindStatusUpdated(Option<PluginFindStatus>),
    Error {
        message: String,
        traceback: String,
    },
}

type ChangeCallback = Rc<dyn Fn(PluginChange)>;
type OpenCallback = Box<dyn FnOnce(PluginOpenOutcome)>;
type SessionCallback = Rc<dyn Fn(PluginSessionEvent)>;
#[cfg(test)]
type ClipboardSink = Rc<dyn Fn(String)>;

/// Configuration specifying plugin discovery roots and persistence path.
#[derive(Clone, Debug)]
struct ServicePaths {
    user_dir: PathBuf,
    bundled_dirs: Vec<PathBuf>,
    config_path: PathBuf,
    enable_watcher: bool,
}

impl ServicePaths {
    fn standard() -> Self {
        Self {
            user_dir: plugins_dir(),
            bundled_dirs: bundled_plugins_dirs(),
            config_path: plugins_config_path(),
            enable_watcher: true,
        }
    }

    fn roots(&self) -> Vec<(PathBuf, PluginSource)> {
        let mut out = Vec::with_capacity(self.bundled_dirs.len() + 1);
        for dir in &self.bundled_dirs {
            out.push((dir.clone(), PluginSource::Bundled));
        }
        out.push((self.user_dir.clone(), PluginSource::User));
        out
    }
}

/// Process-wide Luau plugin service shared across all Strata windows and portal choosers.
pub(crate) struct PluginService {
    id: u64,
    paths: ServicePaths,
    config: RefCell<PluginsConfig>,
    descriptors: Arc<RwLock<Arc<Vec<PluginDescriptor>>>>,
    revision: Arc<AtomicU64>,
    ui_config_revision: Cell<u64>,
    theme: Arc<RwLock<ThemeInfo>>,
    globally_enabled: AtomicBool,
    listeners: Rc<Listeners<ChangeCallback>>,
    windows: RefCell<Vec<WeakLater<App>>>,
    next_session_id: Cell<u64>,
    pending_opens: RefCell<HashMap<u64, OpenCallback>>,
    sessions: RefCell<HashMap<u64, SessionCallback>>,
    worker_tx: Sender<WorkerCmd>,
    worker_handle: RefCell<Option<JoinHandle<()>>>,
    #[cfg(test)]
    test_clipboard: RefCell<Option<ClipboardSink>>,
}

fn load_initial_config(path: &Path) -> PluginsConfig {
    load_plugins_config(path).unwrap_or_else(|err| {
        tracing::warn!(
            path = %path.display(),
            %err,
            "unable to load plugins.toml; falling back to defaults"
        );
        PluginsConfig::default()
    })
}

fn build_host_bridge(
    service_id: u64,
    theme: &Arc<RwLock<ThemeInfo>>,
    timers: &Arc<TimerRegistry>,
) -> Arc<StrataHostBridge> {
    let clipboard_sink: Arc<dyn Fn(String) + Send + Sync> = Arc::new(move |text| {
        glib::MainContext::default().invoke(move || {
            dispatch_clipboard_copy(service_id, text);
        });
    });
    Arc::new(StrataHostBridge::new(
        Arc::clone(theme),
        Arc::clone(timers),
        clipboard_sink,
    ))
}

fn discover_initial_manager(
    paths: &ServicePaths,
    config: &PluginsConfig,
    bridge: &Arc<StrataHostBridge>,
) -> (PluginManager, Arc<RwLock<Arc<Vec<PluginDescriptor>>>>) {
    let roots = paths.roots();
    let mut manager =
        PluginManager::new(Arc::clone(bridge) as Arc<dyn strata_luau::PluginHostBridge>);
    let load_opts = load_options_from_config(config);
    for err in manager.discover_dirs(&roots, &load_opts) {
        tracing::warn!(%err, "plugin startup discovery issue");
    }
    let initial = Arc::new(manager.descriptors());
    (manager, Arc::new(RwLock::new(initial)))
}

impl PluginService {
    fn new(paths: ServicePaths) -> Rc<Self> {
        let service_id = NEXT_SERVICE_ID.fetch_add(1, Ordering::Relaxed);
        let config = load_initial_config(&paths.config_path);
        let theme = Arc::new(RwLock::new(ThemeInfo::default()));
        let timers = Arc::new(TimerRegistry::new());
        let bridge = build_host_bridge(service_id, &theme, &timers);
        let (manager, descriptors) = discover_initial_manager(&paths, &config, &bridge);
        let revision = Arc::new(AtomicU64::new(1));
        let (worker_tx, worker_handle) = spawn_worker(WorkerInit {
            service_id,
            manager,
            bridge,
            timers,
            shared: WorkerShared {
                descriptors: Arc::clone(&descriptors),
                revision: Arc::clone(&revision),
            },
            roots: paths.roots(),
            user_dir: paths.user_dir.clone(),
            config: config.clone(),
            enable_watcher: paths.enable_watcher,
            deliver: Arc::new(|target_id, event| {
                glib::MainContext::default().invoke(move || {
                    dispatch_worker_event(target_id, event);
                });
            }),
        });
        let service = Rc::new(Self {
            id: service_id,
            paths,
            config: RefCell::new(config),
            descriptors,
            revision,
            ui_config_revision: Cell::new(0),
            theme,
            globally_enabled: AtomicBool::new(true),
            listeners: Rc::new(Listeners::new()),
            windows: RefCell::new(Vec::new()),
            next_session_id: Cell::new(1),
            pending_opens: RefCell::new(HashMap::new()),
            sessions: RefCell::new(HashMap::new()),
            worker_tx,
            worker_handle: RefCell::new(worker_handle),
            #[cfg(test)]
            test_clipboard: RefCell::new(None),
        });
        SERVICES.with(|map| {
            map.borrow_mut().insert(service_id, Rc::downgrade(&service));
        });
        service
    }

    #[cfg(test)]
    pub(crate) fn new_for_test(
        user_dir: PathBuf,
        bundled_dirs: Vec<PathBuf>,
        config_path: PathBuf,
        enable_watcher: bool,
    ) -> Rc<Self> {
        Self::new(ServicePaths {
            user_dir,
            bundled_dirs,
            config_path,
            enable_watcher,
        })
    }

    #[cfg(test)]
    pub(crate) fn set_clipboard_sink_for_test(&self, sink: impl Fn(String) + 'static) {
        *self.test_clipboard.borrow_mut() = Some(Rc::new(sink));
    }

    #[cfg(test)]
    pub(crate) fn poll_watcher_now(&self) {
        let _ = self.worker_tx.send(WorkerCmd::PollWatcher);
    }

    /// Snapshot of all discovered plugins (active, disabled, and errored).
    pub(crate) fn descriptors(&self) -> Arc<Vec<PluginDescriptor>> {
        Arc::clone(
            &self
                .descriptors
                .read()
                .unwrap_or_else(PoisonError::into_inner),
        )
    }

    /// Snapshot of discovered plugins overlaid with the UI thread's latest saved `plugins.toml`
    /// overrides (`enabled`, `override_builtin`, and merged `manifest.defaults` + `settings`),
    /// avoiding stale reads while worker updates are still in flight.
    pub(crate) fn effective_descriptors(&self) -> Vec<PluginDescriptor> {
        let base = self.descriptors();
        let cfg = self.config.borrow();
        base.iter()
            .map(|desc| {
                let mut merged = desc.clone();
                let is_bundled = matches!(merged.source, PluginSource::Bundled);
                merged.enabled = cfg.effective_enabled(
                    &merged.manifest.id,
                    is_bundled,
                    merged.manifest.default_enabled,
                );
                merged.override_builtin = cfg.effective_override_builtin(
                    &merged.manifest.id,
                    merged
                        .manifest
                        .preview
                        .as_ref()
                        .is_some_and(|p| p.override_builtin),
                );
                let mut settings = merged.manifest.defaults.clone();
                if let Some(entry) = cfg.plugins.get(&merged.manifest.id) {
                    for (k, v) in &entry.settings {
                        settings.insert(k.clone(), v.clone());
                    }
                }
                merged.settings = settings;
                merged
            })
            .collect()
    }

    /// Monotonic revision counter bumped on every discovery, reload, health, or config change.
    pub(crate) fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }

    /// Combined `(worker_revision, ui_config_revision)` tracking both worker publishes and
    /// synchronous UI-thread configuration edits.
    pub(crate) fn ui_revision(&self) -> (u64, u64) {
        (self.revision(), self.ui_config_revision.get())
    }

    fn bump_ui_config_revision(&self) {
        let next = self.ui_config_revision.get().wrapping_add(1);
        self.ui_config_revision.set(next);
    }

    /// User plugins directory (`$XDG_CONFIG_HOME/strata/plugins`).
    pub(crate) fn plugins_dir(&self) -> PathBuf {
        self.paths.user_dir.clone()
    }

    /// Returns whether plugin `id` has any saved setting overrides in `plugins.toml`.
    pub(crate) fn has_setting_overrides(&self, id: &str) -> bool {
        self.config
            .borrow()
            .plugins
            .get(id)
            .is_some_and(|entry| !entry.settings.is_empty())
    }

    /// Subscribes to service-level plugin changes until the returned guard is dropped.
    pub(crate) fn observe(&self, cb: ChangeCallback) -> ListenerGuard<ChangeCallback> {
        self.listeners.add(cb)
    }

    /// Sets the global `Preferences::plugins_enabled` gate mirrored from settings.
    pub(crate) fn set_globally_enabled(&self, enabled: bool) {
        self.globally_enabled.store(enabled, Ordering::Release);
    }

    /// Returns whether plugins are globally enabled.
    pub(crate) fn globally_enabled(&self) -> bool {
        self.globally_enabled.load(Ordering::Acquire)
    }

    /// Enables or disables plugin `id`, persisting to `plugins.toml` and updating the worker.
    pub(crate) fn set_enabled(&self, id: &str, enabled: bool) {
        {
            let mut cfg = self.config.borrow_mut();
            cfg.set_enabled(id, enabled);
        }
        self.bump_ui_config_revision();
        self.save_config_async();
        let _ = self.worker_tx.send(WorkerCmd::SetEnabled {
            plugin_id: id.to_owned(),
            enabled,
        });
    }

    /// Updates `override_builtin` for plugin `id`, persisting to `plugins.toml`.
    pub(crate) fn set_override_builtin(&self, id: &str, override_builtin: bool) {
        {
            let mut cfg = self.config.borrow_mut();
            cfg.set_override_builtin(id, override_builtin);
        }
        self.bump_ui_config_revision();
        self.save_config_async();
        let _ = self.worker_tx.send(WorkerCmd::SetOverrideBuiltin {
            plugin_id: id.to_owned(),
            override_builtin: Some(override_builtin),
        });
    }

    /// Updates a single schema setting for plugin `id`, persisting to `plugins.toml`.
    pub(crate) fn set_setting(&self, id: &str, key: String, value: serde_json::Value) {
        let overrides = {
            let mut cfg = self.config.borrow_mut();
            cfg.set_setting(id, key, value);
            self.json_overrides_for(&cfg, id)
        };
        self.bump_ui_config_revision();
        self.save_config_async();
        let _ = self.worker_tx.send(WorkerCmd::SetSetting {
            plugin_id: id.to_owned(),
            overrides,
        });
    }

    /// Resets all user setting overrides for plugin `id` back to manifest defaults.
    pub(crate) fn reset_settings(&self, id: &str) {
        {
            let mut cfg = self.config.borrow_mut();
            cfg.reset_plugin_settings(id);
        }
        self.bump_ui_config_revision();
        self.save_config_async();
        let _ = self.worker_tx.send(WorkerCmd::ResetSettings {
            plugin_id: id.to_owned(),
        });
    }

    /// Re-discovers all plugins and reloads every enabled VM on the worker thread.
    pub(crate) fn reload_all(&self) {
        let cfg = self.config.borrow().clone();
        let _ = self.worker_tx.send(WorkerCmd::ReloadAll {
            roots: self.paths.roots(),
            config: cfg,
            reply: None,
        });
    }

    /// Reloads a single plugin's `manifest.toml` and entry script in a fresh sandboxed VM.
    pub(crate) fn reload_plugin(&self, id: &str) {
        let _ = self.worker_tx.send(WorkerCmd::ReloadPlugin {
            plugin_id: id.to_owned(),
        });
    }

    /// Re-reads `plugins.toml` and re-discovers manifests from disk (used when a portal chooser opens).
    pub(crate) fn reload_from_disk(&self) {
        let fresh = load_plugins_config(&self.paths.config_path).unwrap_or_else(|err| {
            tracing::warn!(
                path = %self.paths.config_path.display(),
                %err,
                "unable to reload plugins.toml from disk"
            );
            self.config.borrow().clone()
        });
        *self.config.borrow_mut() = fresh.clone();
        self.bump_ui_config_revision();
        let (reply_tx, reply_rx) = mpsc::channel();
        if self
            .worker_tx
            .send(WorkerCmd::ReloadAll {
                roots: self.paths.roots(),
                config: fresh,
                reply: Some(reply_tx),
            })
            .is_ok()
        {
            let _ = reply_rx.recv_timeout(PORTAL_RELOAD_WAIT);
        }
    }

    /// Syncs semantic `strata.theme` palette tokens from `look`, returning whether they changed.
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "convenience helper for callers without theme name"
        )
    )]
    pub(crate) fn sync_theme(&self, look: &Look) -> bool {
        self.sync_theme_named(look, "strata")
    }

    /// Syncs semantic `strata.theme` palette tokens and theme name from `look`, returning whether they changed.
    pub(crate) fn sync_theme_named(&self, look: &Look, theme_name: &str) -> bool {
        let next = theme_info_from_look(look, theme_name);
        let mut slot = self.theme.write().unwrap_or_else(PoisonError::into_inner);
        if *slot == next {
            return false;
        }
        *slot = next;
        true
    }

    /// Returns matching active preview plugin IDs partitioned into `(pre_builtin, post_builtin)`,
    /// each sorted by `(priority desc, id asc)`.
    pub(crate) fn candidates_for(
        &self,
        entry: &FileEntry,
        mime: Option<&str>,
    ) -> (Vec<String>, Vec<String>) {
        if entry.is_directory() || entry.location.native_path().is_none() {
            return (Vec::new(), Vec::new());
        }
        let name = entry.native_name.to_string_lossy();
        let guessed;
        let effective_mime = match mime.filter(|m| !m.is_empty()) {
            Some(m) => m,
            None => {
                guessed = strata_fs::services::guess_content_type(Path::new(&entry.native_name)).0;
                &guessed
            }
        };

        let list = self.descriptors();
        let mut pre: Vec<(i32, String)> = Vec::new();
        let mut post: Vec<(i32, String)> = Vec::new();
        for desc in list.iter() {
            if !desc.enabled
                || !matches!(desc.health, PluginHealth::Active)
                || !desc.manifest.has_kind(PluginKind::Preview)
            {
                continue;
            }
            let Some(matcher) = desc.manifest.preview.as_ref() else {
                continue;
            };
            if !matcher.matches(&name, effective_mime) {
                continue;
            }
            if desc.override_builtin {
                pre.push((matcher.priority, desc.manifest.id.clone()));
            } else {
                post.push((matcher.priority, desc.manifest.id.clone()));
            }
        }
        let sort_key = |a: &(i32, String), b: &(i32, String)| {
            (Reverse(a.0), a.1.as_str()).cmp(&(Reverse(b.0), b.1.as_str()))
        };
        pre.sort_by(sort_key);
        post.sort_by(sort_key);
        (
            pre.into_iter().map(|(_, id)| id).collect(),
            post.into_iter().map(|(_, id)| id).collect(),
        )
    }

    /// Dispatches an async `OpenPreview` job to the Luau worker, returning its monotonic `session_id`.
    pub(crate) fn start_preview(
        &self,
        plugin_id: &str,
        ctx: PreviewCtx,
        cancel: Arc<AtomicBool>,
        on_result: impl FnOnce(PluginOpenOutcome) + 'static,
    ) -> u64 {
        let session_id = self.next_session_id.get();
        self.next_session_id.set(session_id.wrapping_add(1).max(1));
        self.pending_opens
            .borrow_mut()
            .insert(session_id, Box::new(on_result));
        let _ = self.worker_tx.send(WorkerCmd::OpenPreview {
            session_id,
            plugin_id: plugin_id.to_owned(),
            ctx: Box::new(ctx),
            cancel,
        });
        session_id
    }

    /// Attaches a UI callback to receive live updates for an active plugin preview session.
    pub(crate) fn attach_session(&self, session_id: u64, on_event: SessionCallback) {
        self.sessions.borrow_mut().insert(session_id, on_event);
    }

    pub(crate) fn send_action(
        &self,
        plugin_id: &str,
        session_id: u64,
        action_id: String,
        payload: serde_json::Value,
        panel_ctx: PanelCtx,
    ) {
        let _ = self.worker_tx.send(WorkerCmd::Action {
            session_id,
            plugin_id: plugin_id.to_owned(),
            action_id,
            payload,
            panel_ctx: Box::new(panel_ctx),
        });
    }

    pub(crate) fn send_key(
        &self,
        plugin_id: &str,
        session_id: u64,
        event: PluginKeyEvent,
        panel_ctx: PanelCtx,
    ) {
        let _ = self.worker_tx.send(WorkerCmd::Key {
            session_id,
            plugin_id: plugin_id.to_owned(),
            event,
            panel_ctx: Box::new(panel_ctx),
        });
    }

    pub(crate) fn send_find(
        &self,
        plugin_id: &str,
        session_id: u64,
        query: String,
        panel_ctx: PanelCtx,
    ) {
        let _ = self.worker_tx.send(WorkerCmd::Find {
            session_id,
            plugin_id: plugin_id.to_owned(),
            query,
            panel_ctx: Box::new(panel_ctx),
        });
    }

    pub(crate) fn send_find_step(
        &self,
        plugin_id: &str,
        session_id: u64,
        forward: bool,
        panel_ctx: PanelCtx,
    ) {
        let _ = self.worker_tx.send(WorkerCmd::FindStep {
            session_id,
            plugin_id: plugin_id.to_owned(),
            forward,
            panel_ctx: Box::new(panel_ctx),
        });
    }

    pub(crate) fn send_find_end(&self, plugin_id: &str, session_id: u64, panel_ctx: PanelCtx) {
        let _ = self.worker_tx.send(WorkerCmd::FindEnd {
            session_id,
            plugin_id: plugin_id.to_owned(),
            panel_ctx: Box::new(panel_ctx),
        });
    }

    pub(crate) fn send_render(&self, plugin_id: &str, session_id: u64, panel_ctx: PanelCtx) {
        let _ = self.worker_tx.send(WorkerCmd::Render {
            session_id,
            plugin_id: plugin_id.to_owned(),
            panel_ctx: Box::new(panel_ctx),
        });
    }

    pub(crate) fn close_session(&self, plugin_id: &str, session_id: u64) {
        self.pending_opens.borrow_mut().remove(&session_id);
        self.sessions.borrow_mut().remove(&session_id);
        let _ = self.worker_tx.send(WorkerCmd::CloseSession {
            session_id,
            plugin_id: plugin_id.to_owned(),
        });
    }

    fn register_window(&self, later: WeakLater<App>) {
        let mut windows = self.windows.borrow_mut();
        windows.retain(WeakLater::is_live);
        windows.push(later);
    }

    fn json_overrides_for(
        &self,
        cfg: &PluginsConfig,
        id: &str,
    ) -> serde_json::Map<String, serde_json::Value> {
        let mut out = serde_json::Map::new();
        if let Some(entry) = cfg.plugins.get(id) {
            for (k, v) in &entry.settings {
                out.insert(k.clone(), v.clone());
            }
        }
        out
    }

    fn save_config_async(&self) {
        let path = self.paths.config_path.clone();
        let cfg = self.config.borrow().clone();
        glib::MainContext::default().spawn_local(async move {
            let _ = queue_save_plugins_config(path, cfg).await;
        });
    }

    fn handle_worker_event(&self, event: WorkerEvent) {
        match event {
            WorkerEvent::Change(change) => {
                self.listeners.notify(|cb| cb(change.clone()));
            }
            WorkerEvent::OpenFinished {
                session_id,
                plugin_id,
                outcome,
                health_changed,
            } => {
                if let Some(cb) = self.pending_opens.borrow_mut().remove(&session_id) {
                    cb(outcome);
                } else {
                    // Request was already cancelled/dropped before reply arrived.
                    let _ = self.worker_tx.send(WorkerCmd::CloseSession {
                        session_id,
                        plugin_id: plugin_id.clone(),
                    });
                }
                if health_changed {
                    let change = PluginChange::HealthChanged { plugin_id };
                    self.listeners.notify(|cb| cb(change.clone()));
                }
            }
            WorkerEvent::Session {
                session_id,
                plugin_id,
                event,
                health_changed,
            } => {
                let callback = self.sessions.borrow().get(&session_id).cloned();
                if let Some(cb) = callback {
                    cb(event);
                }
                if health_changed {
                    let change = PluginChange::HealthChanged { plugin_id };
                    self.listeners.notify(|cb| cb(change.clone()));
                }
            }
        }
        crate::host::queues::wake_pending();
    }

    fn handle_clipboard_copy(&self, text: String) {
        #[cfg(test)]
        if let Some(sink) = self.test_clipboard.borrow().as_ref().cloned() {
            sink(text);
            return;
        }
        let target = {
            let mut windows = self.windows.borrow_mut();
            windows.retain(WeakLater::is_live);
            windows.iter().find_map(WeakLater::upgrade)
        };
        if let Some(later) = target {
            later.then(move |app: &mut App, _: &mut Tx| {
                app.clipboard.write_text(&text);
                false
            });
            crate::host::queues::wake_pending();
        }
    }
}

impl Drop for PluginService {
    fn drop(&mut self) {
        let _ = self.worker_tx.send(WorkerCmd::Shutdown);
        if let Some(handle) = self.worker_handle.borrow_mut().take() {
            let _ = handle.join();
        }
        let id = self.id;
        let _ = SERVICES.try_with(|map| {
            if let Ok(mut map) = map.try_borrow_mut() {
                map.remove(&id);
            }
        });
    }
}

fn dispatch_worker_event(service_id: u64, event: WorkerEvent) {
    let service = SERVICES.with(|map| map.borrow().get(&service_id).and_then(Weak::upgrade));
    if let Some(service) = service {
        service.handle_worker_event(event);
    }
}

fn dispatch_clipboard_copy(service_id: u64, text: String) {
    let service = SERVICES.with(|map| map.borrow().get(&service_id).and_then(Weak::upgrade));
    if let Some(service) = service {
        service.handle_clipboard_copy(text);
    }
}

/// Returns the process-wide shared [`PluginService`], creating and discovering plugins once.
pub(crate) fn shared() -> Rc<PluginService> {
    SHARED_SERVICE.with(|slot| {
        let mut slot = slot.borrow_mut();
        slot.upgrade().unwrap_or_else(|| {
            let fresh = PluginService::new(ServicePaths::standard());
            *slot = Rc::downgrade(&fresh);
            PINNED_SERVICE.with(|pinned| *pinned.borrow_mut() = Some(Rc::clone(&fresh)));
            fresh
        })
    })
}

/// Ensures plugins are discovered at process startup before the first window renders.
pub(crate) fn ensure_loaded() {
    let _ = shared();
}

/// Reloads `plugins.toml` and manifests from disk on the active shared service (for portal choosers).
pub(crate) fn reload_from_disk() {
    let existing = SHARED_SERVICE.with(|slot| slot.borrow().upgrade());
    match existing {
        Some(svc) => svc.reload_from_disk(),
        None => {
            let _ = shared();
        }
    }
}

/// Returns whether any enabled, active preview plugin matches `entry`.
pub(crate) fn has_matching_preview_plugin(entry: &FileEntry, mime: Option<&str>) -> bool {
    let Some(svc) = SHARED_SERVICE.with(|slot| slot.borrow().upgrade()) else {
        return false;
    };
    if !svc.globally_enabled() {
        return false;
    }
    let (pre, post) = svc.candidates_for(entry, mime);
    !pre.is_empty() || !post.is_empty()
}

/// Shuts down the pinned process-wide plugin worker before exit.
pub(crate) fn shutdown() {
    let _ = PINNED_SERVICE.try_with(|pinned| {
        let _ = pinned.borrow_mut().take();
    });
}

/// Window-scoped [`Part`] connecting a window to the process-wide [`PluginService`].
pub(crate) struct Plugins {
    service: Rc<PluginService>,
    #[cfg(test)]
    later: Later<App>,
    _observer: ListenerGuard<ChangeCallback>,
}

fn nothing(_: &App, _: &mut Frame<'_, App>) -> Option<El> {
    None
}

impl Part for Plugins {
    const SCOPE: Scope = Scope::Window;
    const PLACE: Place<App> = Place::Overlays(nothing);

    fn new(setup: &Setup<'_>) -> Self {
        let service = shared();
        service.set_globally_enabled(setup.settings.plugins_enabled);
        Self::attach_service(service, setup.later.clone())
    }
}

impl Plugins {
    fn attach_service(service: Rc<PluginService>, later: Later<App>) -> Self {
        service.register_window(later.downgrade());
        let observer_later = later.clone();
        let observer = service.observe(Rc::new(move |change| {
            let change_for_ui = change.clone();
            observer_later.then(move |app: &mut App, tx: &mut Tx| {
                crate::preview::on_plugin_change(app, &change_for_ui, tx)
            });
        }));
        Self {
            service,
            #[cfg(test)]
            later,
            _observer: observer,
        }
    }

    pub(crate) fn service(&self) -> Rc<PluginService> {
        Rc::clone(&self.service)
    }

    #[cfg(test)]
    pub(crate) fn swap_service_for_test(&mut self, service: Rc<PluginService>) {
        let replacement = Self::attach_service(service, self.later.clone());
        *self = replacement;
    }
}

/// Returns the [`PluginService`] attached to `app`.
pub(crate) fn service(app: &App) -> Rc<PluginService> {
    app.plugins.service()
}

/// Syncs `strata.theme` tokens in the active [`PluginService`] from `app.look`,
/// returning `true` when the palette or theme identity changed.
pub(crate) fn sync_theme(app: &App) -> bool {
    let prefs = crate::shell::preferences(app);
    let theme_name = if prefs.mode == "omarchy" {
        "omarchy"
    } else {
        prefs.theme.as_str()
    };
    app.plugins.service.sync_theme_named(&app.look, theme_name)
}

#[cfg(test)]
pub(crate) struct TestServiceGuard {
    prev_weak: Weak<PluginService>,
    prev_pinned: Option<Rc<PluginService>>,
}

#[cfg(test)]
impl Drop for TestServiceGuard {
    fn drop(&mut self) {
        let prev_weak = std::mem::take(&mut self.prev_weak);
        let prev_pinned = self.prev_pinned.take();
        let _ = SHARED_SERVICE.try_with(|slot| *slot.borrow_mut() = prev_weak);
        let _ = PINNED_SERVICE.try_with(|slot| *slot.borrow_mut() = prev_pinned);
    }
}

/// Installs an isolated test [`PluginService`] as the thread-local shared service until dropped.
#[cfg(test)]
pub(crate) fn install_test_service(service: Rc<PluginService>) -> TestServiceGuard {
    let prev_weak = SHARED_SERVICE
        .with(|slot| std::mem::replace(&mut *slot.borrow_mut(), Rc::downgrade(&service)));
    let prev_pinned = PINNED_SERVICE.with(|slot| slot.borrow_mut().replace(service));
    TestServiceGuard {
        prev_weak,
        prev_pinned,
    }
}
