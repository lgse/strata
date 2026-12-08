// SPDX-License-Identifier: MIT

//! Dual-worker plugin descriptor snapshots and deterministic merging.
//!
//! `strata-luau-worker` owns `PluginKind::Preview` descriptors (plus invalid-manifest diagnostics)
//! while `strata-luau-annotator` owns `PluginKind::Annotations` descriptors. [`DescriptorStore`]
//! maintains both halves independently and recomputes a deterministically sorted merged snapshot
//! on every publication.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock};

use strata_plugin_ir::{PluginDescriptor, PluginHealth};

struct DescriptorSnapshots {
    preview: Vec<PluginDescriptor>,
    annotations: Vec<PluginDescriptor>,
}

/// Thread-safe dual-worker descriptor store maintaining separate `preview` and `annotations`
/// snapshots and recomputing a deterministically sorted merged snapshot on every publication.
pub(crate) struct DescriptorStore {
    inner: Mutex<DescriptorSnapshots>,
    merged: RwLock<Arc<Vec<PluginDescriptor>>>,
    revision: AtomicU64,
}

impl DescriptorStore {
    pub(crate) fn new(preview: Vec<PluginDescriptor>, annotations: Vec<PluginDescriptor>) -> Self {
        let initial = Arc::new(merge_descriptors(&preview, &annotations));
        Self {
            inner: Mutex::new(DescriptorSnapshots {
                preview,
                annotations,
            }),
            merged: RwLock::new(initial),
            revision: AtomicU64::new(1),
        }
    }

    pub(crate) fn update_preview(&self, preview: Vec<PluginDescriptor>) {
        let next = {
            let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
            guard.preview = preview;
            Arc::new(merge_descriptors(&guard.preview, &guard.annotations))
        };
        *self.merged.write().unwrap_or_else(PoisonError::into_inner) = next;
        self.revision.fetch_add(1, Ordering::Release);
    }

    pub(crate) fn update_annotations(&self, annotations: Vec<PluginDescriptor>) {
        let next = {
            let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
            guard.annotations = annotations;
            Arc::new(merge_descriptors(&guard.preview, &guard.annotations))
        };
        *self.merged.write().unwrap_or_else(PoisonError::into_inner) = next;
        self.revision.fetch_add(1, Ordering::Release);
    }

    pub(crate) fn snapshot(&self) -> Arc<Vec<PluginDescriptor>> {
        Arc::clone(&self.merged.read().unwrap_or_else(PoisonError::into_inner))
    }

    pub(crate) fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }
}

/// Deterministically merges `preview` and `annotations` worker descriptors sorted by `id ASC`.
///
/// For dual-kind (`["preview", "annotations"]`) plugins: `PluginHealth::Error` wins over
/// `Active` / `Disabled` and metrics combine via [`strata_plugin_ir::PluginMetrics::merge_from`].
pub(crate) fn merge_descriptors(
    preview: &[PluginDescriptor],
    annotations: &[PluginDescriptor],
) -> Vec<PluginDescriptor> {
    let mut by_id: BTreeMap<String, PluginDescriptor> = BTreeMap::new();
    for desc in preview {
        by_id.insert(desc.manifest.id.clone(), desc.clone());
    }
    for ann in annotations {
        match by_id.get_mut(&ann.manifest.id) {
            Some(existing) => {
                existing.health = merge_health(&existing.health, &ann.health);
                existing.metrics.merge_from(&ann.metrics);
            }
            None => {
                by_id.insert(ann.manifest.id.clone(), ann.clone());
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
