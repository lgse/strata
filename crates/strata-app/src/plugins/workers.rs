// SPDX-License-Identifier: MIT

//! Where the plugin workers look for plugins, and how the service starts them.
//!
//! Starting them lists no plugin directory and runs no plugin code: each worker discovers its own
//! plugins as its first job and publishes them to the shared [`DescriptorStore`], which starts
//! empty. A plugin whose entry script stalls therefore delays only its own worker.

use std::path::PathBuf;
#[cfg(test)]
use std::rc::Rc;
use std::sync::mpsc::Sender;
use std::sync::{Arc, RwLock};
use std::thread::JoinHandle;

use strata_desktop::settings::plugins::{
    PluginsConfig, bundled_plugins_dirs, plugins_config_path, plugins_dir,
    restore_missing_bundled_plugins,
};
use strata_luau::ThemeInfo;
use strata_plugin_ir::{PluginKind, PluginManifest, PluginSource};

#[cfg(test)]
use super::PluginService;
use super::annotations::{ActiveJobCancel, AnnotatorCmd, AnnotatorInit, spawn_annotator};
use super::bridge::{StrataHostBridge, TimerRegistry};
use super::descriptors::DescriptorStore;
use super::search::{
    SearchCancel, SearchCmd, SearchInit, dispatch_search_event, spawn_search_worker,
};
use super::sidebar::{
    SidebarCancel, SidebarCmd, SidebarInit, dispatch_sidebar_event, spawn_sidebar_worker,
};
use super::worker::{WorkerCmd, WorkerInit, spawn_worker};
use super::{dispatch_annotator_event, dispatch_clipboard_copy, dispatch_worker_event};

#[cfg(test)]
mod tests;

#[derive(Clone, Debug)]
pub(super) struct ServicePaths {
    pub(super) user_dir: PathBuf,
    pub(super) bundled_dirs: Vec<PathBuf>,
    pub(super) config_path: PathBuf,
    pub(super) enable_watcher: bool,
}

impl ServicePaths {
    /// A hosted test that installs no service of its own gets no bundled plugins and no watcher:
    /// a bundled plugin a test turned on would run `git` or query the host's tailscaled, and its
    /// sidebar section would depend on what the machine has installed.
    pub(super) fn standard() -> Self {
        let hosted_test = cfg!(test);
        if !hosted_test && cfg!(feature = "plugins") {
            restore_missing_bundled_plugins();
        }
        Self {
            user_dir: plugins_dir(),
            bundled_dirs: if hosted_test {
                Vec::new()
            } else {
                bundled_plugins_dirs()
            },
            config_path: plugins_config_path(),
            enable_watcher: !hosted_test,
        }
    }

    pub(super) fn roots(&self) -> Vec<(PathBuf, PluginSource)> {
        let mut out = Vec::with_capacity(self.bundled_dirs.len() + 1);
        for dir in &self.bundled_dirs {
            out.push((dir.clone(), PluginSource::Bundled));
        }
        out.push((self.user_dir.clone(), PluginSource::User));
        out
    }
}

/// Whether a plugin folder under `roots` declares `plugin_id` with `kind`, for a reload of a
/// plugin the worker has not loaded yet.
pub(super) fn manifest_exists_for_kind(
    roots: &[(PathBuf, PluginSource)],
    plugin_id: &str,
    kind: PluginKind,
) -> bool {
    roots
        .iter()
        .filter_map(|(root, _)| std::fs::read_dir(root).ok())
        .flat_map(|entries| entries.flatten())
        .filter_map(|entry| std::fs::read_to_string(entry.path().join("manifest.toml")).ok())
        .filter_map(|content| PluginManifest::from_toml_str(&content).ok())
        .any(|manifest| manifest.id == plugin_id && manifest.has_kind(kind))
}

/// Single-owner `PluginChange` rule: of the workers that load a plugin, only the first in this
/// order reports its changes, so a plugin of several kinds is announced once.
const CHANGE_OWNER_ORDER: [PluginKind; 4] = [
    PluginKind::Preview,
    PluginKind::Annotations,
    PluginKind::Sidebar,
    PluginKind::Search,
];

pub(super) fn reports_changes_as(manifest: &PluginManifest, kind: PluginKind) -> bool {
    CHANGE_OWNER_ORDER
        .iter()
        .take_while(|earlier| **earlier != kind)
        .all(|earlier| !manifest.has_kind(*earlier))
}

pub(super) struct Start<'a> {
    pub(super) service_id: u64,
    pub(super) paths: &'a ServicePaths,
    pub(super) config: &'a PluginsConfig,
    pub(super) theme: &'a Arc<RwLock<ThemeInfo>>,
    /// `Preferences::plugins_enabled` as the service starts. The workers read it before their
    /// first discovery, so a plugin switched off globally never has its entry script run.
    pub(super) globally_enabled: bool,
}

pub(super) struct ServiceWorkers {
    pub(super) descriptors: Arc<DescriptorStore>,
    pub(super) active_cancel: Arc<ActiveJobCancel>,
    pub(super) sidebar_cancel: Arc<SidebarCancel>,
    pub(super) search_cancel: Arc<SearchCancel>,
    pub(super) worker_tx: Sender<WorkerCmd>,
    pub(super) worker_handle: Option<JoinHandle<()>>,
    pub(super) annotator_tx: Sender<AnnotatorCmd>,
    pub(super) annotator_handle: Option<JoinHandle<()>>,
    pub(super) sidebar_tx: Sender<SidebarCmd>,
    pub(super) sidebar_handle: Option<JoinHandle<()>>,
    pub(super) search_tx: Sender<SearchCmd>,
    pub(super) search_handle: Option<JoinHandle<()>>,
}

pub(super) fn spawn(start: &Start<'_>) -> ServiceWorkers {
    let descriptors = Arc::new(DescriptorStore::empty());
    let active_cancel = Arc::new(ActiveJobCancel::new(start.globally_enabled));
    let sidebar_cancel = Arc::new(SidebarCancel::new(start.globally_enabled));
    let search_cancel = Arc::new(SearchCancel::new(start.globally_enabled));
    if !cfg!(feature = "plugins") {
        descriptors.update_preview(Vec::new());
        descriptors.update_annotations(Vec::new());
        descriptors.update_sidebar(Vec::new());
        descriptors.update_search(Vec::new());
        return ServiceWorkers {
            descriptors,
            active_cancel,
            sidebar_cancel,
            search_cancel,
            worker_tx: std::sync::mpsc::channel().0,
            worker_handle: None,
            annotator_tx: std::sync::mpsc::channel().0,
            annotator_handle: None,
            sidebar_tx: std::sync::mpsc::channel().0,
            sidebar_handle: None,
            search_tx: std::sync::mpsc::channel().0,
            search_handle: None,
        };
    }
    let (worker_tx, worker_handle) = spawn_preview(start, &descriptors);
    let (annotator_tx, annotator_handle) = spawn_annotations(start, &descriptors, &active_cancel);
    let (sidebar_tx, sidebar_handle) = spawn_sidebar(start, &descriptors, &sidebar_cancel);
    let (search_tx, search_handle) = spawn_search(start, &descriptors, &search_cancel);
    // A worker that could not start never publishes, and the list would wait for it for good.
    if worker_handle.is_none() {
        descriptors.update_preview(Vec::new());
    }
    if annotator_handle.is_none() {
        descriptors.update_annotations(Vec::new());
    }
    if sidebar_handle.is_none() {
        descriptors.update_sidebar(Vec::new());
    }
    if search_handle.is_none() {
        descriptors.update_search(Vec::new());
    }
    ServiceWorkers {
        descriptors,
        active_cancel,
        sidebar_cancel,
        search_cancel,
        worker_tx,
        worker_handle,
        annotator_tx,
        annotator_handle,
        sidebar_tx,
        sidebar_handle,
        search_tx,
        search_handle,
    }
}

fn host_bridge(start: &Start<'_>, timers: &Arc<TimerRegistry>) -> Arc<StrataHostBridge> {
    let service_id = start.service_id;
    let clipboard_sink: Arc<dyn Fn(String) + Send + Sync> = Arc::new(move |text| {
        glib::MainContext::default().invoke(move || {
            dispatch_clipboard_copy(service_id, text);
        });
    });
    Arc::new(StrataHostBridge::new(
        Arc::clone(start.theme),
        Arc::clone(timers),
        clipboard_sink,
    ))
}

/// Annotation and sidebar hooks run on navigation, file changes and timers, never from a user
/// action, so their bridge refuses clipboard writes.
fn background_bridge(start: &Start<'_>) -> Arc<StrataHostBridge> {
    let bridge = host_bridge(start, &Arc::new(TimerRegistry::new()));
    bridge.set_clipboard_allowed(false);
    bridge
}

fn spawn_preview(
    start: &Start<'_>,
    descriptors: &Arc<DescriptorStore>,
) -> (Sender<WorkerCmd>, Option<JoinHandle<()>>) {
    let timers = Arc::new(TimerRegistry::new());
    spawn_worker(WorkerInit {
        service_id: start.service_id,
        bridge: host_bridge(start, &timers),
        timers,
        descriptors: Arc::clone(descriptors),
        roots: start.paths.roots(),
        user_dir: start.paths.user_dir.clone(),
        config: start.config.clone(),
        enable_watcher: start.paths.enable_watcher,
        globally_enabled: start.globally_enabled,
        deliver: Arc::new(|target_id, event| {
            glib::MainContext::default().invoke(move || {
                dispatch_worker_event(target_id, event);
            });
        }),
    })
}

fn spawn_annotations(
    start: &Start<'_>,
    descriptors: &Arc<DescriptorStore>,
    active_cancel: &Arc<ActiveJobCancel>,
) -> (Sender<AnnotatorCmd>, Option<JoinHandle<()>>) {
    spawn_annotator(AnnotatorInit {
        service_id: start.service_id,
        bridge: background_bridge(start),
        descriptors: Arc::clone(descriptors),
        active_cancel: Arc::clone(active_cancel),
        roots: start.paths.roots(),
        config: start.config.clone(),
        globally_enabled: start.globally_enabled,
        deliver: Arc::new(|target_id, event| {
            glib::MainContext::default().invoke(move || {
                dispatch_annotator_event(target_id, event);
            });
        }),
    })
}

fn spawn_sidebar(
    start: &Start<'_>,
    descriptors: &Arc<DescriptorStore>,
    cancel: &Arc<SidebarCancel>,
) -> (Sender<SidebarCmd>, Option<JoinHandle<()>>) {
    spawn_sidebar_worker(SidebarInit {
        service_id: start.service_id,
        bridge: background_bridge(start),
        descriptors: Arc::clone(descriptors),
        cancel: Arc::clone(cancel),
        roots: start.paths.roots(),
        config: start.config.clone(),
        globally_enabled: start.globally_enabled,
        initial_epoch: 1,
        deliver: Arc::new(|target_id, event| {
            glib::MainContext::default().invoke(move || {
                dispatch_sidebar_event(target_id, event);
            });
        }),
    })
}

fn spawn_search(
    start: &Start<'_>,
    descriptors: &Arc<DescriptorStore>,
    cancel: &Arc<SearchCancel>,
) -> (Sender<SearchCmd>, Option<JoinHandle<()>>) {
    spawn_search_worker(SearchInit {
        service_id: start.service_id,
        bridge: background_bridge(start),
        descriptors: Arc::clone(descriptors),
        cancel: Arc::clone(cancel),
        roots: start.paths.roots(),
        config: start.config.clone(),
        globally_enabled: start.globally_enabled,
        deliver: Arc::new(|target_id, event| {
            glib::MainContext::default().invoke(move || {
                dispatch_search_event(target_id, event);
            });
        }),
    })
}

#[cfg(test)]
fn turn_on_user_plugins(user_dir: &std::path::Path, config_path: &std::path::Path) {
    use strata_core::util::ui_thread;
    use strata_desktop::settings::plugins::{load_plugins_config, save_plugins_config};

    let _setup = ui_thread::allow(ui_thread::Exception::TestSetup);
    let mut config = load_plugins_config(config_path).unwrap_or_default();
    let mut changed = false;
    for entry in std::fs::read_dir(user_dir).into_iter().flatten().flatten() {
        let manifest = std::fs::read_to_string(entry.path().join("manifest.toml"))
            .ok()
            .and_then(|text| strata_plugin_ir::PluginManifest::from_toml_str(&text).ok());
        let Some(manifest) = manifest else {
            continue;
        };
        let chosen = config.plugins.get(&manifest.id);
        if chosen.is_none_or(|stored| stored.enabled.is_none()) {
            config.set_enabled(&manifest.id, true, manifest.permissions());
            changed = true;
        }
    }
    if changed {
        save_plugins_config(config_path, &config).expect("record the test's consent");
    }
}

#[cfg(test)]
impl PluginService {
    /// A service over a test's own folders, handed over once every worker has finished its first
    /// discovery and this thread has heard of it. The user plugins already there are turned on
    /// first, as their user would have in Settings, unless `config_path` records a choice.
    pub(crate) fn new_for_test(
        user_dir: PathBuf,
        bundled_dirs: Vec<PathBuf>,
        config_path: PathBuf,
        enable_watcher: bool,
    ) -> Rc<Self> {
        turn_on_user_plugins(&user_dir, &config_path);
        let service = Self::new(
            ServicePaths {
                user_dir,
                bundled_dirs,
                config_path,
                enable_watcher,
            },
            true,
        );
        service.settle_workers();
        service
    }

    /// A service over a test's `user_dir`, handed over as the application gets it: at once, its
    /// workers still discovering. Its user plugins are turned on as [`Self::new_for_test`] does.
    pub(crate) fn start_for_test(
        user_dir: PathBuf,
        config_path: PathBuf,
        plugins_enabled: bool,
    ) -> Rc<Self> {
        turn_on_user_plugins(&user_dir, &config_path);
        Self::new(
            ServicePaths {
                user_dir,
                bundled_dirs: Vec::new(),
                config_path,
                enable_watcher: false,
            },
            plugins_enabled,
        )
    }

    /// Makes the service answer as it does while a worker is still on its first discovery, or
    /// as it does once they all have published.
    pub(crate) fn set_discovered_for_test(&self, discovered: bool) {
        self.descriptors.set_discovered_for_test(discovered);
    }

    /// Returns once each worker has handled every command sent to it so far, its first discovery
    /// among them, and this thread has dispatched what they reported meanwhile.
    pub(crate) fn settle_workers(&self) {
        let (reply, done) = std::sync::mpsc::channel();
        let asked = [
            self.worker_tx
                .send(WorkerCmd::Barrier(reply.clone()))
                .is_ok(),
            self.annotator_tx
                .send(AnnotatorCmd::Barrier(reply.clone()))
                .is_ok(),
            self.sidebar_tx
                .send(SidebarCmd::Barrier(reply.clone()))
                .is_ok(),
            self.search_tx.send(SearchCmd::Barrier(reply)).is_ok(),
        ];
        for _ in asked.into_iter().filter(|sent| *sent) {
            done.recv_timeout(crate::test_support::PATIENCE)
                .expect("every plugin worker answers");
        }
        let context = glib::MainContext::default();
        while context.iteration(false) {}
    }
}
