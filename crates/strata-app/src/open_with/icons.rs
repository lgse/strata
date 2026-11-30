// SPDX-License-Identifier: MIT

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use gio::prelude::*;
use rune::{Image, ImageCache};

const MAX_CACHED_ICONS: usize = 256;
const DEFAULT_ICON_SIZE_PT: f32 = 20.0;

/// Resolved source descriptor extracted once from a desktop entry's [`gio::Icon`].
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum IconSpec {
    File(PathBuf),
    Themed(Vec<String>),
    Bytes(Arc<[u8]>),
}

impl IconSpec {
    pub(super) fn from_app(app: &gio::AppInfo) -> Option<Self> {
        let icon = app.icon()?;
        Self::from_gicon(&icon)
    }

    pub(super) fn from_gicon(icon: &gio::Icon) -> Option<Self> {
        if let Some(file_icon) = icon.downcast_ref::<gio::FileIcon>() {
            return file_icon.file().path().map(Self::File);
        }
        if let Some(themed) = icon.downcast_ref::<gio::ThemedIcon>() {
            let names: Vec<String> = themed
                .names()
                .into_iter()
                .map(|name| name.to_string())
                .filter(|name| !name.is_empty())
                .collect();
            return (!names.is_empty()).then_some(Self::Themed(names));
        }
        if let Some(bytes_icon) = icon.downcast_ref::<gio::BytesIcon>() {
            let bytes = bytes_icon.bytes();
            return (!bytes.is_empty()).then(|| Self::Bytes(Arc::from(bytes.as_ref())));
        }
        None
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Metric {
    size_bits: u32,
    scale_bits: u32,
}

impl Metric {
    fn from_values(size_pt: f32, scale: f32) -> (f32, f32, Self) {
        let size = if size_pt.is_finite() && size_pt > 0.0 {
            size_pt
        } else {
            DEFAULT_ICON_SIZE_PT
        };
        let scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };
        (
            size,
            scale,
            Self {
                size_bits: size.to_bits(),
                scale_bits: scale.to_bits(),
            },
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct CacheKey {
    spec: IconSpec,
    metric: Metric,
}

/// Per-window cache of decoded desktop application icons for the Open With chooser.
///
/// Shares the window's [`ImageCache`] when hosted in a real window, and lazily creates a
/// GLib-waking fallback cache in headless/offscreen runs so icons resolve off the UI thread
/// without redundant disk I/O while typing or scrolling. Pending decodes are tracked so
/// [`super::OpenWith`]'s `Part::poll` commits a view rebuild as soon as any icon settles.
#[derive(Default)]
pub(super) struct IconStore {
    fallback_cache: RefCell<Option<Arc<ImageCache>>>,
    entries: RefCell<HashMap<CacheKey, Image>>,
    pending: RefCell<HashSet<CacheKey>>,
}

impl IconStore {
    pub(super) fn resolve(
        &self,
        shared_cache: Option<&Arc<ImageCache>>,
        spec: &IconSpec,
        size_pt: f32,
        scale: f32,
    ) -> Image {
        let (size_pt, scale, metric) = Metric::from_values(size_pt, scale);
        let key = CacheKey {
            spec: spec.clone(),
            metric,
        };
        let mut entries = self.entries.borrow_mut();
        if let Some(existing) = entries.get(&key) {
            if existing.is_ready() {
                return existing.clone();
            }
            self.pending.borrow_mut().insert(key);
            return ready_for_other_metric(&entries, spec).unwrap_or_else(|| existing.clone());
        }
        evict_if_full(&mut entries, &mut self.pending.borrow_mut(), metric);
        let cache = self.cache_for(shared_cache);
        let image = load_icon(&cache, spec, size_pt, scale);
        let ready = image.is_ready();
        entries.insert(key.clone(), image.clone());
        if ready {
            image
        } else {
            self.pending.borrow_mut().insert(key);
            ready_for_other_metric(&entries, spec).unwrap_or(image)
        }
    }

    /// Drains any pending icon decodes that have finished (`Ok` or `Err`), returning whether
    /// at least one settled since the previous poll.
    pub(super) fn take_settled(&self) -> bool {
        let mut pending = self.pending.borrow_mut();
        if pending.is_empty() {
            return false;
        }
        let entries = self.entries.borrow();
        let mut settled = false;
        pending.retain(|key| match entries.get(key) {
            Some(image) if !image.is_ready() => true,
            Some(_) => {
                settled = true;
                false
            }
            None => false,
        });
        settled
    }

    fn cache_for(&self, shared_cache: Option<&Arc<ImageCache>>) -> Arc<ImageCache> {
        if let Some(cache) = shared_cache {
            return Arc::clone(cache);
        }
        let mut slot = self.fallback_cache.borrow_mut();
        Arc::clone(slot.get_or_insert_with(build_fallback_cache))
    }

    #[cfg(test)]
    pub(super) fn cached_image(&self, spec: &IconSpec, size_pt: f32, scale: f32) -> Option<Image> {
        let (_, _, metric) = Metric::from_values(size_pt, scale);
        let key = CacheKey {
            spec: spec.clone(),
            metric,
        };
        self.entries.borrow().get(&key).cloned()
    }
}

fn build_fallback_cache() -> Arc<ImageCache> {
    let scheduled = Arc::new(AtomicBool::new(false));
    Arc::new(ImageCache::new(Arc::new(move || {
        if !scheduled.swap(true, Ordering::AcqRel) {
            let flag = Arc::clone(&scheduled);
            glib::MainContext::default().invoke(move || {
                flag.store(false, Ordering::Release);
            });
        }
    })))
}

fn evict_if_full(
    entries: &mut HashMap<CacheKey, Image>,
    pending: &mut HashSet<CacheKey>,
    current: Metric,
) {
    if entries.len() < MAX_CACHED_ICONS {
        return;
    }
    entries.retain(|key, _| key.metric == current);
    pending.retain(|key| entries.contains_key(key));
    if entries.len() >= MAX_CACHED_ICONS {
        entries.clear();
        pending.clear();
    }
}

fn ready_for_other_metric(entries: &HashMap<CacheKey, Image>, spec: &IconSpec) -> Option<Image> {
    entries
        .iter()
        .find(|(key, img)| &key.spec == spec && img.size().is_some())
        .map(|(_, img)| img.clone())
}

fn load_icon(cache: &ImageCache, spec: &IconSpec, size_pt: f32, scale: f32) -> Image {
    match spec {
        IconSpec::File(path) => cache.file(path, size_pt, scale),
        IconSpec::Themed(names) => {
            let refs: Vec<&str> = names.iter().map(String::as_str).collect();
            cache.themed_icon(&refs, None, size_pt, scale)
        }
        IconSpec::Bytes(bytes) => cache.load_scaled(Arc::clone(bytes), size_pt, scale),
    }
}
