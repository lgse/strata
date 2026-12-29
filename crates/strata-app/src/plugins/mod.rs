// SPDX-License-Identifier: MIT

//! Process-wide Luau plugin service, off-UI-thread worker, and window `Part`.

pub(crate) mod annotations;
mod bridge;
mod descriptors;
pub(crate) mod images;
mod part;
pub(crate) mod search;
mod shutdown;
pub(crate) mod sidebar;
mod text;
mod theme_sync;
mod unix_http;
mod worker;
mod workers;

#[cfg(test)]
mod tests;

use std::cell::{Cell, RefCell};
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, PoisonError, RwLock};
use std::thread::JoinHandle;
use std::time::Duration;

use rune::Tx;
use strata_core::model::{FileEntry, Location};
use strata_desktop::settings::plugins::{
    PluginColumnOverride, PluginsConfig, load_plugins_config, queue_save_plugins_config,
};
use strata_fs::services::{ListenerGuard, Listeners};
use strata_kit::look::Look;
use strata_luau::ThemeInfo;
use strata_plugin_ir::{
    Capability, PanelCtx, PanelPreview, PluginDescriptor, PluginFindStatus, PluginHealth,
    PluginKeyEvent, PluginKind, PluginSource, PreviewCtx, SidebarRefreshTrigger, SimplePreview,
};

pub(crate) use annotations::{ComposedColumn, ComposedDirectoryAnnotation};
pub(crate) use images::DecodedPluginImage;
pub(crate) use part::{Plugins, service, sync_globally_enabled, sync_theme};
pub(crate) use search::{SearchOutcome, SearchProviderInfo};
pub(crate) use sidebar::ComposedSidebarSection;
pub(crate) use text::PluginText;
pub(crate) use theme_sync::{is_light_look, theme_info_from_look};

use annotations::{ActiveJobCancel, AnnotationStore, AnnotatorCmd, AnnotatorEvent};
use descriptors::DescriptorStore;
#[cfg(test)]
use descriptors::merge_descriptors;
use search::{SearchCancel, SearchCmd, SearchEvent};
use sidebar::{SidebarCancel, SidebarCmd, SidebarEvent, SidebarPluginStore};
use worker::{WorkerCmd, WorkerEvent};
use workers::ServicePaths;

use crate::{
    App,
    slots::{Later, WeakLater},
};

const PORTAL_RELOAD_WAIT: Duration = Duration::from_millis(500);

static NEXT_SERVICE_ID: AtomicU64 = AtomicU64::new(1);
static NEXT_WINDOW_ID: AtomicU64 = AtomicU64::new(1);

thread_local! {
    static SHARED_SERVICE: RefCell<Weak<PluginService>> = const { RefCell::new(Weak::new()) };
    /// Optional strong handle kept alive across windows until explicit shutdown or test teardown.
    static PINNED_SERVICE: RefCell<Option<Rc<PluginService>>> = const { RefCell::new(None) };
    /// Registry of live `PluginService` instances by ID for safe worker-to-UI delivery.
    static SERVICES: RefCell<HashMap<u64, Weak<PluginService>>> = RefCell::new(HashMap::new());
}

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
type SearchCallback = Box<dyn FnOnce(SearchOutcome)>;
#[cfg(test)]
type ClipboardSink = Rc<dyn Fn(String)>;

pub(crate) struct PluginService {
    id: u64,
    paths: ServicePaths,
    config: RefCell<PluginsConfig>,
    descriptors: Arc<DescriptorStore>,
    ui_config_revision: Cell<u64>,
    theme: Arc<RwLock<ThemeInfo>>,
    globally_enabled: AtomicBool,
    listeners: Rc<Listeners<ChangeCallback>>,
    windows: RefCell<HashMap<u64, WeakLater<App>>>,
    window_visible_dirs: RefCell<HashMap<u64, Vec<Location>>>,
    annotations: RefCell<AnnotationStore>,
    global_annotation_rev: AtomicU64,
    active_cancel: Arc<ActiveJobCancel>,
    sidebar_store: RefCell<SidebarPluginStore>,
    global_sidebar_rev: AtomicU64,
    sidebar_epoch: Cell<u64>,
    sidebar_cancel: Arc<SidebarCancel>,
    next_session_id: Cell<u64>,
    pending_opens: RefCell<HashMap<u64, OpenCallback>>,
    sessions: RefCell<HashMap<u64, SessionCallback>>,
    worker_tx: Sender<WorkerCmd>,
    worker_handle: RefCell<Option<JoinHandle<()>>>,
    annotator_tx: Sender<AnnotatorCmd>,
    annotator_handle: RefCell<Option<JoinHandle<()>>>,
    sidebar_tx: Sender<SidebarCmd>,
    sidebar_handle: RefCell<Option<JoinHandle<()>>>,
    search_cancel: Arc<SearchCancel>,
    search_tx: Sender<SearchCmd>,
    search_handle: RefCell<Option<JoinHandle<()>>>,
    next_search_id: Cell<u64>,
    search_pending: RefCell<HashMap<u64, SearchCallback>>,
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

impl PluginService {
    /// Starts the workers and returns at once. No plugin directory is read and no plugin code
    /// runs on the calling thread: each worker discovers its own plugins and publishes them, so
    /// the service lists none until then. `plugins_enabled` is `Preferences::plugins_enabled`.
    fn new(paths: ServicePaths, plugins_enabled: bool) -> Rc<Self> {
        let service_id = NEXT_SERVICE_ID.fetch_add(1, Ordering::Relaxed);
        let config = load_initial_config(&paths.config_path);
        let theme = Arc::new(RwLock::new(ThemeInfo::default()));
        let workers = workers::spawn(&workers::Start {
            service_id,
            paths: &paths,
            config: &config,
            theme: &theme,
            globally_enabled: plugins_enabled,
        });
        let sidebar_store = SidebarPluginStore::default();
        let initial_sidebar_rev = sidebar_store.rev();

        let service = Rc::new(Self {
            id: service_id,
            paths,
            config: RefCell::new(config),
            descriptors: workers.descriptors,
            ui_config_revision: Cell::new(0),
            theme,
            globally_enabled: AtomicBool::new(plugins_enabled),
            listeners: Rc::new(Listeners::new()),
            windows: RefCell::new(HashMap::new()),
            window_visible_dirs: RefCell::new(HashMap::new()),
            annotations: RefCell::new(AnnotationStore::default()),
            global_annotation_rev: AtomicU64::new(0),
            active_cancel: workers.active_cancel,
            sidebar_store: RefCell::new(sidebar_store),
            global_sidebar_rev: AtomicU64::new(initial_sidebar_rev),
            sidebar_epoch: Cell::new(1),
            sidebar_cancel: workers.sidebar_cancel,
            next_session_id: Cell::new(1),
            pending_opens: RefCell::new(HashMap::new()),
            sessions: RefCell::new(HashMap::new()),
            worker_tx: workers.worker_tx,
            worker_handle: RefCell::new(workers.worker_handle),
            annotator_tx: workers.annotator_tx,
            annotator_handle: RefCell::new(workers.annotator_handle),
            sidebar_tx: workers.sidebar_tx,
            sidebar_handle: RefCell::new(workers.sidebar_handle),
            search_cancel: workers.search_cancel,
            search_tx: workers.search_tx,
            search_handle: RefCell::new(workers.search_handle),
            next_search_id: Cell::new(1),
            search_pending: RefCell::new(HashMap::new()),
            #[cfg(test)]
            test_clipboard: RefCell::new(None),
        });
        SERVICES.with(|map| {
            map.borrow_mut().insert(service_id, Rc::downgrade(&service));
        });
        service
    }

    #[cfg(test)]
    pub(crate) fn set_clipboard_sink_for_test(&self, sink: impl Fn(String) + 'static) {
        *self.test_clipboard.borrow_mut() = Some(Rc::new(sink));
    }

    #[cfg(test)]
    pub(crate) fn poll_watcher_now(&self) {
        let _ = self.worker_tx.send(WorkerCmd::PollWatcher);
    }

    pub(crate) fn descriptors(&self) -> Arc<Vec<PluginDescriptor>> {
        self.descriptors.snapshot()
    }

    /// Whether every worker has finished its first discovery, so that no descriptors means no
    /// plugin is installed.
    pub(crate) fn discovered(&self) -> bool {
        self.descriptors.discovered()
    }

    /// Whether the user turned this user plugin on and its manifest has since asked for more.
    pub(crate) fn awaits_consent(&self, desc: &PluginDescriptor) -> bool {
        desc.source == PluginSource::User
            && self
                .config
                .borrow()
                .awaits_consent(&desc.manifest.id, &desc.manifest.permissions())
    }

    /// Descriptors with the UI thread's own `plugins.toml` edits applied; the workers' snapshot lags
    /// behind an edit until they have processed it.
    pub(crate) fn effective_descriptors(&self) -> Vec<PluginDescriptor> {
        let base = self.descriptors();
        let cfg = self.config.borrow();
        base.iter()
            .map(|desc| {
                let mut merged = desc.clone();
                merged.enabled = descriptors::enabled_in(&cfg, desc);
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

    pub(crate) fn revision(&self) -> u64 {
        self.descriptors.revision()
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

    pub(crate) fn plugins_dir(&self) -> PathBuf {
        self.paths.user_dir.clone()
    }

    pub(crate) fn plugins_config_snapshot(&self) -> PluginsConfig {
        self.config.borrow().clone()
    }

    pub(crate) fn column_override(
        &self,
        plugin_id: &str,
        col_key: &str,
    ) -> Option<PluginColumnOverride> {
        self.config
            .borrow()
            .column_override(plugin_id, col_key)
            .cloned()
    }

    pub(crate) fn set_column_override(
        &self,
        plugin_id: &str,
        col_key: &str,
        override_val: PluginColumnOverride,
    ) {
        {
            let mut cfg = self.config.borrow_mut();
            cfg.set_column_override(plugin_id, col_key, override_val);
        }
        self.bump_ui_config_revision();
        self.save_config_async();
    }

    pub(crate) fn clear_column_overrides_for(&self, columns: &[(String, String)]) {
        if columns.is_empty() {
            return;
        }
        let changed = {
            let mut cfg = self.config.borrow_mut();
            let mut changed = false;
            for (plugin_id, col_key) in columns {
                if cfg.column_override(plugin_id, col_key).is_some() {
                    cfg.set_column_override(plugin_id, col_key, PluginColumnOverride::default());
                    changed = true;
                }
            }
            changed
        };
        if changed {
            self.bump_ui_config_revision();
            self.save_config_async();
        }
    }

    pub(crate) fn has_setting_overrides(&self, id: &str) -> bool {
        self.config
            .borrow()
            .plugins
            .get(id)
            .is_some_and(|entry| !entry.settings.is_empty())
    }

    pub(crate) fn observe(&self, cb: ChangeCallback) -> ListenerGuard<ChangeCallback> {
        self.listeners.add(cb)
    }

    /// Active `PluginKind::Search` providers, sorted by display label for the Ctrl+K switcher.
    pub(crate) fn search_providers(&self) -> Vec<SearchProviderInfo> {
        if !self.globally_enabled() {
            return Vec::new();
        }
        let cfg = self.config.borrow();
        let mut providers: Vec<SearchProviderInfo> = self
            .descriptors()
            .iter()
            .filter(|desc| {
                desc.manifest.has_kind(PluginKind::Search)
                    && matches!(desc.health, PluginHealth::Active)
                    && descriptors::enabled_in(&cfg, desc)
            })
            .filter_map(|desc| {
                desc.manifest
                    .search
                    .as_ref()
                    .map(|search| SearchProviderInfo {
                        id: desc.manifest.id.clone(),
                        label: search.label.clone(),
                    })
            })
            .collect();
        providers.sort_by(|a, b| {
            a.label
                .to_lowercase()
                .cmp(&b.label.to_lowercase())
                .then_with(|| a.id.cmp(&b.id))
        });
        providers
    }

    /// Sends `query` to the search provider `plugin_id` and hands the outcome to `on_result`
    /// on the UI thread. A newer request cancels the running hook.
    pub(crate) fn request_search(
        &self,
        plugin_id: &str,
        query: &str,
        on_result: impl FnOnce(SearchOutcome) + 'static,
    ) {
        let request_id = self.next_search_id.get();
        self.next_search_id.set(request_id.wrapping_add(1).max(1));
        self.search_pending
            .borrow_mut()
            .insert(request_id, Box::new(on_result));
        self.search_cancel.cancel_running();
        let _ = self.search_tx.send(SearchCmd::Query {
            plugin_id: plugin_id.to_owned(),
            query: query.to_owned(),
            request_id,
        });
    }

    fn bump_sidebar_epoch(&self) -> u64 {
        let next = self.sidebar_epoch.get().wrapping_add(1).max(1);
        self.sidebar_epoch.set(next);
        next
    }

    fn recompose_sidebar(&self) -> bool {
        let descriptors = self.descriptors();
        let cfg = self.config.borrow();
        let enabled = self.globally_enabled();
        let mut store = self.sidebar_store.borrow_mut();
        let changed = store.recompose(&descriptors, &cfg, enabled);
        if changed {
            self.global_sidebar_rev
                .store(store.rev(), Ordering::Release);
        }
        changed
    }

    fn notify_sidebar_updated(&self) {
        self.for_each_live_window(|later| {
            later.then(|app: &mut App, tx: &mut Tx| {
                crate::sidebar::sync_plugin_sections(app, Some(tx))
            });
        });
    }

    pub(crate) fn global_sidebar_rev(&self) -> u64 {
        self.global_sidebar_rev.load(Ordering::Acquire)
    }

    pub(crate) fn composed_sidebar_sections(&self) -> Arc<Vec<ComposedSidebarSection>> {
        if !self.globally_enabled() {
            return Arc::new(Vec::new());
        }
        self.sidebar_store.borrow().sections()
    }

    pub(crate) fn set_sidebar_section_collapsed(
        &self,
        plugin_id: &str,
        section_id: &str,
        collapsed: bool,
    ) {
        {
            let mut cfg = self.config.borrow_mut();
            cfg.set_sidebar_section_collapsed(plugin_id, section_id.to_owned(), collapsed);
        }
        self.bump_ui_config_revision();
        self.save_config_async();
        if self.recompose_sidebar() {
            self.notify_sidebar_updated();
            crate::host::queues::wake_pending();
        }
    }

    pub(crate) fn refresh_sidebar_plugin(&self, plugin_id: &str, trigger: SidebarRefreshTrigger) {
        if !self.globally_enabled() {
            return;
        }
        let _ = self.sidebar_tx.send(SidebarCmd::RefreshPlugin {
            plugin_id: plugin_id.to_owned(),
            trigger,
            epoch: self.sidebar_epoch.get(),
        });
    }

    pub(crate) fn invoke_sidebar_action(
        &self,
        plugin_id: &str,
        section_id: &str,
        item_id: &str,
        action_id: &str,
        window_id: u64,
    ) {
        if !self.globally_enabled() {
            return;
        }
        let _ = self.sidebar_tx.send(SidebarCmd::InvokeAction {
            plugin_id: plugin_id.to_owned(),
            section_id: section_id.to_owned(),
            item_id: item_id.to_owned(),
            action_id: action_id.to_owned(),
            window_id,
            action_epoch: self.sidebar_epoch.get(),
        });
    }

    /// Mirrors a live change of `Preferences::plugins_enabled`. Every worker drops its plugin VMs
    /// when the switch goes off and loads them again when it comes back on.
    pub(crate) fn set_globally_enabled(&self, enabled: bool) {
        let prev = self.globally_enabled.swap(enabled, Ordering::AcqRel);
        if prev == enabled {
            return;
        }
        let sidebar_epoch = self.bump_sidebar_epoch();
        self.active_cancel.set_globally_enabled(enabled);
        self.sidebar_cancel.set_globally_enabled(enabled);
        self.search_cancel.set_globally_enabled(enabled);
        let _ = self.worker_tx.send(WorkerCmd::SetGloballyEnabled(enabled));
        let _ = self
            .annotator_tx
            .send(AnnotatorCmd::SetGloballyEnabled(enabled));
        let _ = self.sidebar_tx.send(SidebarCmd::SetGloballyEnabled {
            enabled,
            epoch: sidebar_epoch,
        });
        let _ = self
            .search_tx
            .send(SearchCmd::SetGloballyEnabled { enabled });

        if !enabled {
            if self.annotations.borrow_mut().clear() {
                self.global_annotation_rev
                    .store(self.annotations.borrow().global_rev(), Ordering::Release);
            }
            self.sidebar_store.borrow_mut().clear_snapshots();
            self.recompose_sidebar();
            self.for_each_live_window(|later| {
                later.then(|app: &mut App, tx: &mut Tx| {
                    app.plugins.clear_local_annotations();
                    crate::sort::clear_all_plugin_sorts(app, tx);
                    crate::list::sync_plugin_columns(app);
                    crate::sidebar::sync_plugin_sections(app, Some(tx));
                    true
                });
            });
            crate::host::queues::wake_pending();
        } else {
            let union = self.collect_visible_union();
            self.active_cancel.set_visible(&union);
            let _ = self
                .annotator_tx
                .send(AnnotatorCmd::SyncVisibleDirs { targets: union });
            if self.recompose_sidebar() {
                self.notify_sidebar_updated();
            }
            crate::host::queues::wake_pending();
        }
    }

    pub(crate) fn globally_enabled(&self) -> bool {
        self.globally_enabled.load(Ordering::Acquire)
    }

    /// Updates the visible directories tracked for `window_id` and syncs the deduplicated union
    /// to `strata-luau-annotator` (cancelling any in-flight job that left all live windows).
    pub(crate) fn sync_window_visible_dirs(&self, window_id: u64, targets: Vec<Location>) {
        self.window_visible_dirs
            .borrow_mut()
            .insert(window_id, targets);
        let union = self.collect_visible_union();
        self.active_cancel.set_visible(&union);
        if self.globally_enabled() {
            let _ = self
                .annotator_tx
                .send(AnnotatorCmd::SyncVisibleDirs { targets: union });
        }
    }

    pub(crate) fn on_dir_changed(&self, loc: Location) {
        if self.globally_enabled() && loc.native_path().is_some() {
            let _ = self
                .annotator_tx
                .send(AnnotatorCmd::DirChanged { location: loc });
        }
    }

    pub(crate) fn on_refresh(&self, loc: Location) {
        if self.globally_enabled() && loc.native_path().is_some() {
            let _ = self
                .annotator_tx
                .send(AnnotatorCmd::RefreshDir { location: loc });
        }
    }

    pub(crate) fn on_window_focused(&self) {
        if self.globally_enabled() {
            let _ = self.annotator_tx.send(AnnotatorCmd::WindowFocused);
            let _ = self.sidebar_tx.send(SidebarCmd::WindowFocused {
                epoch: self.sidebar_epoch.get(),
            });
        }
    }

    #[cfg(test)]
    pub(crate) fn annotation_for(
        &self,
        loc: &Location,
    ) -> Option<Arc<ComposedDirectoryAnnotation>> {
        if !self.globally_enabled() {
            return None;
        }
        self.annotations.borrow().get_arc(loc)
    }

    #[cfg(test)]
    pub(crate) fn annotation_rev(&self, loc: &Location) -> u64 {
        if !self.globally_enabled() {
            return 0;
        }
        self.annotations.borrow().rev_for(loc)
    }

    pub(crate) fn global_annotation_rev(&self) -> u64 {
        self.global_annotation_rev.load(Ordering::Acquire)
    }

    #[cfg(test)]
    pub(crate) fn tracked_window_count(&self) -> usize {
        self.window_visible_dirs.borrow().len()
    }

    /// Turning a user plugin on records what its manifest asks for as the listed descriptor
    /// has it, which is what Settings showed. The workers hold the plugin to that record, so a
    /// manifest changed on disk since is not allowed anything more.
    pub(crate) fn set_enabled(&self, id: &str, enabled: bool) {
        let granted = self
            .descriptors()
            .iter()
            .find(|desc| desc.manifest.id == id && desc.source == PluginSource::User)
            .filter(|_| enabled)
            .map(|desc| desc.manifest.permissions())
            .unwrap_or_default();
        {
            let mut cfg = self.config.borrow_mut();
            cfg.set_enabled(id, enabled, granted.clone());
        }
        let sidebar_epoch = self.bump_sidebar_epoch();
        if !enabled {
            self.sidebar_cancel.cancel_plugin(id);
            self.sidebar_store.borrow_mut().remove_plugin(id);
        }
        if self.recompose_sidebar() {
            self.notify_sidebar_updated();
        }
        self.bump_ui_config_revision();
        self.save_config_async();
        let _ = self.worker_tx.send(WorkerCmd::SetEnabled {
            plugin_id: id.to_owned(),
            enabled,
            granted: granted.clone(),
        });
        let _ = self.annotator_tx.send(AnnotatorCmd::SetEnabled {
            plugin_id: id.to_owned(),
            enabled,
            granted: granted.clone(),
        });
        let _ = self.sidebar_tx.send(SidebarCmd::SetEnabled {
            plugin_id: id.to_owned(),
            enabled,
            granted: granted.clone(),
            epoch: sidebar_epoch,
        });
        if !enabled {
            self.search_cancel.cancel_running();
        }
        let _ = self.search_tx.send(SearchCmd::SetEnabled {
            plugin_id: id.to_owned(),
            enabled,
            granted,
        });
    }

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
            overrides: overrides.clone(),
        });
        let _ = self.annotator_tx.send(AnnotatorCmd::SetSetting {
            plugin_id: id.to_owned(),
            overrides: overrides.clone(),
        });
        let _ = self.sidebar_tx.send(SidebarCmd::SetSetting {
            plugin_id: id.to_owned(),
            overrides: overrides.clone(),
            epoch: self.sidebar_epoch.get(),
        });
        let _ = self.search_tx.send(SearchCmd::SetSetting {
            plugin_id: id.to_owned(),
            overrides,
        });
    }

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
        let _ = self.annotator_tx.send(AnnotatorCmd::ResetSettings {
            plugin_id: id.to_owned(),
        });
        let _ = self.sidebar_tx.send(SidebarCmd::ResetSettings {
            plugin_id: id.to_owned(),
            epoch: self.sidebar_epoch.get(),
        });
        let _ = self.search_tx.send(SearchCmd::ResetSettings {
            plugin_id: id.to_owned(),
        });
    }

    pub(crate) fn reload_all(&self) {
        let cfg = self.config.borrow().clone();
        let roots = self.paths.roots();
        let sidebar_epoch = self.bump_sidebar_epoch();
        self.sidebar_cancel.cancel_running();
        self.sidebar_store.borrow_mut().clear_snapshots();
        if self.recompose_sidebar() {
            self.notify_sidebar_updated();
        }
        let _ = self.worker_tx.send(WorkerCmd::ReloadAll {
            roots: roots.clone(),
            config: cfg.clone(),
            reply: None,
        });
        let _ = self.annotator_tx.send(AnnotatorCmd::ReloadAll {
            roots: roots.clone(),
            config: cfg.clone(),
            reply: None,
        });
        let _ = self.sidebar_tx.send(SidebarCmd::ReloadAll {
            roots: roots.clone(),
            config: cfg.clone(),
            epoch: sidebar_epoch,
            reply: None,
        });
        let _ = self.search_tx.send(SearchCmd::ReloadAll {
            roots,
            config: cfg,
            reply: None,
        });
    }

    pub(crate) fn reload_plugin(&self, id: &str) {
        let sidebar_epoch = self.bump_sidebar_epoch();
        self.sidebar_cancel.cancel_plugin(id);
        self.sidebar_store.borrow_mut().remove_plugin(id);
        if self.recompose_sidebar() {
            self.notify_sidebar_updated();
        }
        let _ = self.worker_tx.send(WorkerCmd::ReloadPlugin {
            plugin_id: id.to_owned(),
        });
        let _ = self.annotator_tx.send(AnnotatorCmd::ReloadPlugin {
            plugin_id: id.to_owned(),
        });
        let _ = self.sidebar_tx.send(SidebarCmd::ReloadPlugin {
            plugin_id: id.to_owned(),
            epoch: sidebar_epoch,
        });
        self.search_cancel.cancel_running();
        let _ = self.search_tx.send(SearchCmd::ReloadPlugin {
            plugin_id: id.to_owned(),
        });
    }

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
        let sidebar_epoch = self.bump_sidebar_epoch();
        self.sidebar_cancel.cancel_running();
        self.sidebar_store.borrow_mut().clear_snapshots();
        let roots = self.paths.roots();
        let (worker_tx_reply, worker_rx_reply) = mpsc::channel();
        let (ann_tx_reply, ann_rx_reply) = mpsc::channel();
        let (sidebar_tx_reply, sidebar_rx_reply) = mpsc::channel();
        let worker_sent = self
            .worker_tx
            .send(WorkerCmd::ReloadAll {
                roots: roots.clone(),
                config: fresh.clone(),
                reply: Some(worker_tx_reply),
            })
            .is_ok();
        let ann_sent = self
            .annotator_tx
            .send(AnnotatorCmd::ReloadAll {
                roots: roots.clone(),
                config: fresh.clone(),
                reply: Some(ann_tx_reply),
            })
            .is_ok();
        let sidebar_sent = self
            .sidebar_tx
            .send(SidebarCmd::ReloadAll {
                roots: roots.clone(),
                config: fresh.clone(),
                epoch: sidebar_epoch,
                reply: Some(sidebar_tx_reply),
            })
            .is_ok();
        let (search_tx_reply, search_rx_reply) = mpsc::channel();
        let search_sent = self
            .search_tx
            .send(SearchCmd::ReloadAll {
                roots,
                config: fresh,
                reply: Some(search_tx_reply),
            })
            .is_ok();
        if worker_sent {
            let _ = worker_rx_reply.recv_timeout(PORTAL_RELOAD_WAIT);
        }
        if ann_sent {
            let _ = ann_rx_reply.recv_timeout(PORTAL_RELOAD_WAIT);
        }
        if sidebar_sent {
            let _ = sidebar_rx_reply.recv_timeout(PORTAL_RELOAD_WAIT);
        }
        if search_sent {
            let _ = search_rx_reply.recv_timeout(PORTAL_RELOAD_WAIT);
        }
        if self.recompose_sidebar() {
            self.notify_sidebar_updated();
        }
    }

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

    pub(super) fn register_window(&self, window_id: u64, later: WeakLater<App>) {
        let count = {
            let mut windows = self.windows.borrow_mut();
            windows.retain(|_, w| w.is_live());
            windows.insert(window_id, later);
            windows.len()
        };
        self.sidebar_cancel.set_active_windows(count);
        let _ = self.sidebar_tx.send(SidebarCmd::SetActiveWindows {
            count,
            epoch: self.sidebar_epoch.get(),
        });
    }

    /// Unregisters a closing window so its visible directories no longer pin `ScopeWatcher` watches
    /// and sidebar polling pauses once zero windows remain.
    pub(crate) fn unregister_window(&self, window_id: u64) {
        let count = {
            let mut windows = self.windows.borrow_mut();
            windows.remove(&window_id);
            windows.retain(|_, w| w.is_live());
            windows.len()
        };
        self.sidebar_cancel.set_active_windows(count);
        let _ = self.sidebar_tx.send(SidebarCmd::SetActiveWindows {
            count,
            epoch: self.sidebar_epoch.get(),
        });
        let removed = self.window_visible_dirs.borrow_mut().remove(&window_id);
        if removed.is_some() {
            let union = self.collect_visible_union();
            self.active_cancel.set_visible(&union);
            let _ = self
                .annotator_tx
                .send(AnnotatorCmd::SyncVisibleDirs { targets: union });
        }
    }

    fn collect_visible_union(&self) -> Vec<Location> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for dirs in self.window_visible_dirs.borrow().values() {
            for loc in dirs {
                if seen.insert(loc.clone()) {
                    out.push(loc.clone());
                }
            }
        }
        out
    }

    fn for_each_live_window(&self, mut f: impl FnMut(&Later<App>)) {
        let live: Vec<Later<App>> = {
            let mut windows = self.windows.borrow_mut();
            windows.retain(|_, w| w.is_live());
            windows.values().filter_map(WeakLater::upgrade).collect()
        };
        for later in &live {
            f(later);
        }
    }

    /// A worker published descriptors that no listener is told about: draw the windows again,
    /// so that a page listing the plugins shows what it published.
    fn redraw_windows(&self) {
        self.for_each_live_window(|later| later.then(|_: &mut App, _: &mut Tx| true));
    }

    fn snapshot_annotation_store(&self) -> AnnotationStore {
        self.annotations.borrow().clone()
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
            WorkerEvent::Wake => self.redraw_windows(),
            WorkerEvent::WatcherChange(change) => {
                match &change {
                    PluginChange::ReloadedAll => {
                        let roots = self.paths.roots();
                        let config = self.config.borrow().clone();
                        let sidebar_epoch = self.bump_sidebar_epoch();
                        self.sidebar_cancel.cancel_running();
                        let _ = self.annotator_tx.send(AnnotatorCmd::ReloadAll {
                            roots: roots.clone(),
                            config: config.clone(),
                            reply: None,
                        });
                        let _ = self.sidebar_tx.send(SidebarCmd::ReloadAll {
                            roots: roots.clone(),
                            config: config.clone(),
                            epoch: sidebar_epoch,
                            reply: None,
                        });
                        let _ = self.search_tx.send(SearchCmd::ReloadAll {
                            roots,
                            config,
                            reply: None,
                        });
                    }
                    PluginChange::PluginReloaded { plugin_id } => {
                        let sidebar_epoch = self.bump_sidebar_epoch();
                        self.sidebar_cancel.cancel_plugin(plugin_id);
                        let _ = self.annotator_tx.send(AnnotatorCmd::ReloadPlugin {
                            plugin_id: plugin_id.clone(),
                        });
                        let _ = self.sidebar_tx.send(SidebarCmd::ReloadPlugin {
                            plugin_id: plugin_id.clone(),
                            epoch: sidebar_epoch,
                        });
                        self.search_cancel.cancel_running();
                        let _ = self.search_tx.send(SearchCmd::ReloadPlugin {
                            plugin_id: plugin_id.clone(),
                        });
                    }
                    _ => {}
                }
                self.listeners.notify(|cb| cb(change.clone()));
            }
            WorkerEvent::NonPreviewReloaded { plugin_id } => {
                let sidebar_epoch = self.bump_sidebar_epoch();
                self.sidebar_cancel.cancel_plugin(&plugin_id);
                let _ = self.annotator_tx.send(AnnotatorCmd::ReloadPlugin {
                    plugin_id: plugin_id.clone(),
                });
                let _ = self.sidebar_tx.send(SidebarCmd::ReloadPlugin {
                    plugin_id: plugin_id.clone(),
                    epoch: sidebar_epoch,
                });
                self.search_cancel.cancel_running();
                let _ = self.search_tx.send(SearchCmd::ReloadPlugin { plugin_id });
            }
            WorkerEvent::OpenFinished {
                session_id,
                plugin_id,
                outcome,
                health_changed,
            } => {
                let pending = self.pending_opens.borrow_mut().remove(&session_id);
                if let Some(cb) = pending {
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

    fn handle_annotator_event(&self, event: AnnotatorEvent) {
        match event {
            AnnotatorEvent::AnnotationReady {
                location,
                scope_root,
                composed,
            } => {
                if !self.globally_enabled() {
                    return;
                }
                let composed_arc = Arc::new(composed);
                let changed = {
                    let mut store = self.annotations.borrow_mut();
                    let changed = store.upsert(
                        location.clone(),
                        scope_root.clone(),
                        Arc::clone(&composed_arc),
                    );
                    if changed {
                        self.global_annotation_rev
                            .store(store.global_rev(), Ordering::Release);
                    }
                    changed
                };
                if changed {
                    self.for_each_live_window(|later| {
                        let loc = location.clone();
                        let root = scope_root.clone();
                        let ann = Arc::clone(&composed_arc);
                        later.then(move |app: &mut App, tx: &mut Tx| {
                            app.plugins.apply_annotation_ready(loc, root, ann);
                            crate::list::sync_plugin_columns(app);
                            crate::sort::sync_plugin_sorts(app, true, tx);
                            true
                        });
                    });
                }
            }
            AnnotatorEvent::Change(change) => {
                self.listeners.notify(|cb| cb(change.clone()));
            }
            AnnotatorEvent::Wake => self.redraw_windows(),
        }
        crate::host::queues::wake_pending();
    }

    fn handle_sidebar_event(&self, event: SidebarEvent) {
        match event {
            SidebarEvent::SnapshotUpdated {
                plugin_id,
                snapshot,
                epoch,
            } => {
                if epoch != self.sidebar_epoch.get() || !self.globally_enabled() {
                    return;
                }
                if !self.is_sidebar_plugin_effectively_enabled(&plugin_id) {
                    return;
                }
                self.sidebar_store
                    .borrow_mut()
                    .upsert_snapshot(plugin_id, snapshot);
                if self.recompose_sidebar() {
                    self.notify_sidebar_updated();
                }
            }
            SidebarEvent::PluginCleared { plugin_id, epoch } => {
                if epoch != self.sidebar_epoch.get() {
                    return;
                }
                self.sidebar_store.borrow_mut().remove_plugin(&plugin_id);
                if self.recompose_sidebar() {
                    self.notify_sidebar_updated();
                }
            }
            SidebarEvent::ActionCompleted {
                plugin_id,
                action_epoch,
                window_id,
                open_uri,
                copy_text,
            } => {
                self.handle_sidebar_action_completed(
                    &plugin_id,
                    action_epoch,
                    window_id,
                    open_uri,
                    copy_text,
                );
            }
            SidebarEvent::Change(change) => {
                if self.recompose_sidebar() {
                    self.notify_sidebar_updated();
                }
                self.listeners.notify(|cb| cb(change.clone()));
            }
            SidebarEvent::Wake => {
                if self.recompose_sidebar() {
                    self.notify_sidebar_updated();
                }
                self.redraw_windows();
            }
        }
        crate::host::queues::wake_pending();
    }

    fn handle_search_event(&self, event: SearchEvent) {
        match event {
            SearchEvent::Results {
                request_id,
                response,
            } => {
                if let Some(callback) = self.search_pending.borrow_mut().remove(&request_id) {
                    callback(SearchOutcome::Results(response));
                }
            }
            SearchEvent::Failed {
                request_id,
                message,
            } => {
                if let Some(callback) = self.search_pending.borrow_mut().remove(&request_id) {
                    callback(SearchOutcome::Failed(message));
                }
            }
            SearchEvent::Cancelled { request_id } => {
                self.search_pending.borrow_mut().remove(&request_id);
            }
            SearchEvent::Change(change) => {
                self.listeners.notify(|cb| cb(change.clone()));
            }
            SearchEvent::Wake => self.redraw_windows(),
        }
        crate::host::queues::wake_pending();
    }

    fn is_sidebar_plugin_effectively_enabled(&self, plugin_id: &str) -> bool {
        let descriptors = self.descriptors();
        let Some(desc) = descriptors.iter().find(|d| d.manifest.id == plugin_id) else {
            return false;
        };
        if !desc.manifest.has_kind(PluginKind::Sidebar)
            || !matches!(desc.health, PluginHealth::Active)
        {
            return false;
        }
        descriptors::enabled_in(&self.config.borrow(), desc)
    }

    fn handle_sidebar_action_completed(
        &self,
        plugin_id: &str,
        action_epoch: u64,
        window_id: u64,
        open_uri: Option<String>,
        copy_text: Option<String>,
    ) {
        if action_epoch != self.sidebar_epoch.get() || !self.globally_enabled() {
            return;
        }
        let descriptors = self.descriptors();
        let Some(desc) = descriptors.iter().find(|d| d.manifest.id == plugin_id) else {
            return;
        };
        let enabled = descriptors::enabled_in(&self.config.borrow(), desc);
        if !enabled || !matches!(desc.health, PluginHealth::Active) {
            return;
        }
        let target_later = {
            let mut windows = self.windows.borrow_mut();
            windows.retain(|_, w| w.is_live());
            windows.get(&window_id).and_then(WeakLater::upgrade)
        };
        let Some(later) = target_later else {
            return;
        };
        let allowed_copy =
            copy_text.filter(|_| desc.manifest.has_capability(Capability::Clipboard));
        #[cfg(test)]
        let allowed_copy = if let (Some(text), Some(sink)) =
            (allowed_copy.as_ref(), self.test_clipboard.borrow().as_ref())
        {
            sink(text.clone());
            None
        } else {
            allowed_copy
        };
        if allowed_copy.is_none() && open_uri.is_none() {
            return;
        }
        later.then(move |app: &mut App, tx: &mut Tx| {
            if let Some(text) = allowed_copy {
                app.clipboard.write_text(&text);
            }
            if let Some(raw_uri) = open_uri
                && let Some(loc) =
                    crate::sidebar::resolve_plugin_uri(&raw_uri, app.browser.is_chooser_mode())
            {
                app.browser.navigate_location(loc, false);
                crate::shell::settle(app, tx);
                return true;
            }
            false
        });
    }

    fn handle_clipboard_copy(&self, text: String) {
        #[cfg(test)]
        if let Some(sink) = self.test_clipboard.borrow().as_ref().cloned() {
            sink(text);
            return;
        }
        let target = {
            let mut windows = self.windows.borrow_mut();
            windows.retain(|_, w| w.is_live());
            windows.values().find_map(WeakLater::upgrade)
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
        self.active_cancel.cancel_all();
        self.sidebar_cancel.cancel_all();
        self.search_cancel.cancel_all();
        let _ = self.worker_tx.send(WorkerCmd::Shutdown);
        let _ = self.annotator_tx.send(AnnotatorCmd::Shutdown);
        let _ = self.sidebar_tx.send(SidebarCmd::Shutdown);
        let _ = self.search_tx.send(SearchCmd::Shutdown);
        let workers = [
            &self.worker_handle,
            &self.annotator_handle,
            &self.sidebar_handle,
            &self.search_handle,
        ];
        shutdown::join_within(
            workers
                .into_iter()
                .filter_map(|worker| worker.borrow_mut().take()),
            shutdown::GRACE,
        );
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

fn dispatch_annotator_event(service_id: u64, event: AnnotatorEvent) {
    let service = SERVICES.with(|map| map.borrow().get(&service_id).and_then(Weak::upgrade));
    if let Some(service) = service {
        service.handle_annotator_event(event);
    }
}

fn dispatch_sidebar_event(service_id: u64, event: SidebarEvent) {
    let service = SERVICES.with(|map| map.borrow().get(&service_id).and_then(Weak::upgrade));
    if let Some(service) = service {
        service.handle_sidebar_event(event);
    }
}

fn dispatch_search_event(service_id: u64, event: SearchEvent) {
    let service = SERVICES.with(|map| map.borrow().get(&service_id).and_then(Weak::upgrade));
    if let Some(service) = service {
        service.handle_search_event(event);
    }
}

fn dispatch_clipboard_copy(service_id: u64, text: String) {
    let service = SERVICES.with(|map| map.borrow().get(&service_id).and_then(Weak::upgrade));
    if let Some(service) = service {
        service.handle_clipboard_copy(text);
    }
}

/// Returns the process-wide shared [`PluginService`], starting it with `plugins_enabled` if
/// there is none yet.
fn shared(plugins_enabled: bool) -> Rc<PluginService> {
    SHARED_SERVICE.with(|slot| {
        let mut slot = slot.borrow_mut();
        slot.upgrade().unwrap_or_else(|| {
            let fresh = PluginService::new(ServicePaths::standard(), plugins_enabled);
            *slot = Rc::downgrade(&fresh);
            PINNED_SERVICE.with(|pinned| *pinned.borrow_mut() = Some(Rc::clone(&fresh)));
            fresh
        })
    })
}

/// Starts the plugin workers at process startup, so their discovery runs beside the setup of the
/// first window rather than ahead of it.
pub(crate) fn start(plugins_enabled: bool) {
    let _ = shared(plugins_enabled);
}

/// Reloads `plugins.toml` and every plugin from disk under `plugins_enabled`, which is applied
/// first: a switch turned off since the workers started must not run an entry script here.
pub(crate) fn reload_from_disk(plugins_enabled: bool) {
    if let Some(svc) = SHARED_SERVICE.with(|slot| slot.borrow().upgrade()) {
        svc.set_globally_enabled(plugins_enabled);
        svc.reload_from_disk();
    }
}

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

/// Drops the process-wide pin; the workers stop when the last holder of the service goes.
pub(crate) fn shutdown() {
    let _ = PINNED_SERVICE.try_with(|pinned| {
        let _ = pinned.borrow_mut().take();
    });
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
