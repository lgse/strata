// SPDX-License-Identifier: MIT

//! Multi-worker plugin descriptor snapshots and deterministic merging.
//!
//! `strata-luau-worker` owns `PluginKind::Preview` descriptors (plus invalid-manifest diagnostics),
//! `strata-luau-annotator` owns `PluginKind::Annotations` descriptors, and `strata-luau-sidebar`
//! owns `PluginKind::Sidebar` descriptors. [`DescriptorStore`] maintains all three slices
//! independently and recomputes a deterministically sorted merged snapshot on every publication.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock};

use strata_desktop::settings::plugins::{PluginOrigin, PluginsConfig};
use strata_plugin_ir::{PluginDescriptor, PluginHealth, PluginSource};

/// Whether `plugins.toml` lets `desc` run: a bundled plugin by its manifest's default, a user
/// plugin only once the user has allowed everything its manifest asks for.
pub(crate) fn enabled_in(config: &PluginsConfig, desc: &PluginDescriptor) -> bool {
    let id = &desc.manifest.id;
    match desc.source {
        PluginSource::Bundled => config.effective_enabled(
            id,
            PluginOrigin::Bundled {
                default_enabled: desc.manifest.default_enabled,
            },
        ),
        PluginSource::User => config.effective_enabled(
            id,
            PluginOrigin::User {
                permissions: &desc.manifest.permissions(),
            },
        ),
    }
}

/// Each worker's plugins, `None` until that worker has published its first discovery.
struct DescriptorSnapshots {
    preview: Option<Vec<PluginDescriptor>>,
    annotations: Option<Vec<PluginDescriptor>>,
    sidebar: Option<Vec<PluginDescriptor>>,
    search: Option<Vec<PluginDescriptor>>,
}

pub(crate) struct DescriptorStore {
    inner: Mutex<DescriptorSnapshots>,
    merged: RwLock<Arc<Vec<PluginDescriptor>>>,
    revision: AtomicU64,
    discovered: AtomicBool,
}

impl DescriptorStore {
    /// A store that lists nothing: each worker fills its own slice once it has discovered its
    /// plugins, and until then a reader sees no plugins rather than waiting for one.
    pub(crate) fn empty() -> Self {
        Self {
            inner: Mutex::new(DescriptorSnapshots {
                preview: None,
                annotations: None,
                sidebar: None,
                search: None,
            }),
            merged: RwLock::new(Arc::new(Vec::new())),
            revision: AtomicU64::new(1),
            discovered: AtomicBool::new(false),
        }
    }

    /// Whether every worker has published its first discovery. Before that an empty list means
    /// the plugins are not known yet, not that there are none.
    pub(crate) fn discovered(&self) -> bool {
        self.discovered.load(Ordering::Acquire)
    }

    #[cfg(test)]
    pub(crate) fn set_discovered_for_test(&self, discovered: bool) {
        self.discovered.store(discovered, Ordering::Release);
    }

    pub(crate) fn update_preview(&self, preview: Vec<PluginDescriptor>) {
        let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        guard.preview = Some(preview);
        self.republish_locked(&guard);
    }

    pub(crate) fn update_annotations(&self, annotations: Vec<PluginDescriptor>) {
        let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        guard.annotations = Some(annotations);
        self.republish_locked(&guard);
    }

    pub(crate) fn update_sidebar(&self, sidebar: Vec<PluginDescriptor>) {
        let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        guard.sidebar = Some(sidebar);
        self.republish_locked(&guard);
    }

    pub(crate) fn update_search(&self, search: Vec<PluginDescriptor>) {
        let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        guard.search = Some(search);
        self.republish_locked(&guard);
    }

    fn republish_locked(&self, guard: &DescriptorSnapshots) {
        let [preview, annotations, sidebar, search] = [
            &guard.preview,
            &guard.annotations,
            &guard.sidebar,
            &guard.search,
        ]
        .map(Option::as_deref);
        let next = Arc::new(merge_descriptors(
            preview.unwrap_or_default(),
            annotations.unwrap_or_default(),
            sidebar.unwrap_or_default(),
            search.unwrap_or_default(),
        ));
        *self.merged.write().unwrap_or_else(PoisonError::into_inner) = next;
        if preview.is_some() && annotations.is_some() && sidebar.is_some() && search.is_some() {
            self.discovered.store(true, Ordering::Release);
        }
        self.revision.fetch_add(1, Ordering::Release);
    }

    pub(crate) fn snapshot(&self) -> Arc<Vec<PluginDescriptor>> {
        Arc::clone(&self.merged.read().unwrap_or_else(PoisonError::into_inner))
    }

    pub(crate) fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }
}

/// Deterministically merges `preview`, `annotations`, and `sidebar` worker descriptors
/// sorted by `id ASC`.
///
/// For multi-kind plugins: `PluginHealth::Error` wins over `Active` / `Disabled` and metrics
/// combine via [`strata_plugin_ir::PluginMetrics::merge_from`].
pub(crate) fn merge_descriptors(
    preview: &[PluginDescriptor],
    annotations: &[PluginDescriptor],
    sidebar: &[PluginDescriptor],
    search: &[PluginDescriptor],
) -> Vec<PluginDescriptor> {
    let mut by_id: BTreeMap<String, PluginDescriptor> = BTreeMap::new();
    for slice in [preview, annotations, sidebar, search] {
        for desc in slice {
            match by_id.get_mut(&desc.manifest.id) {
                Some(existing) => {
                    existing.health = merge_health(&existing.health, &desc.health);
                    existing.metrics.merge_from(&desc.metrics);
                }
                None => {
                    by_id.insert(desc.manifest.id.clone(), desc.clone());
                }
            }
        }
    }
    by_id.into_values().collect()
}

fn merge_health(a: &PluginHealth, b: &PluginHealth) -> PluginHealth {
    match (a, b) {
        (PluginHealth::Error { .. }, _) => a.clone(),
        (_, PluginHealth::Error { .. }) => b.clone(),
        (PluginHealth::Active, _) | (_, PluginHealth::Active) => PluginHealth::Active,
        (PluginHealth::Disabled, PluginHealth::Disabled) => PluginHealth::Disabled,
    }
}
