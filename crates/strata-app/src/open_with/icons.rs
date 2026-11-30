// SPDX-License-Identifier: MIT

use std::{
    cell::RefCell,
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

use gio::prelude::*;
use rune::{Image, ImageCache};

use crate::{
    App,
    slots::{Later, WeakLater},
};

const MAX_CACHED_ICONS: usize = 256;
const DEFAULT_ICON_SIZE_PT: f32 = 20.0;

static NEXT_STORE_ID: AtomicU64 = AtomicU64::new(1);

thread_local! {
    static FALLBACK_WAKES: RefCell<HashMap<u64, WeakLater<App>>> = RefCell::new(HashMap::new());
}

fn register_fallback_wake(id: u64, later: WeakLater<App>) {
    FALLBACK_WAKES.with(|targets| {
        targets.borrow_mut().insert(id, later);
    });
}

fn unregister_fallback_wake(id: u64) {
    FALLBACK_WAKES.with(|targets| {
        if let Ok(mut targets) = targets.try_borrow_mut() {
            targets.remove(&id);
        }
    });
}

fn notify_fallback_wake(id: u64) {
    let later = FALLBACK_WAKES.with(|targets| {
        let mut targets = targets.borrow_mut();
        let upgraded = targets.get(&id).and_then(WeakLater::upgrade);
        if upgraded.is_none() {
            targets.remove(&id);
        }
        upgraded
    });
    if let Some(later) = later {
        later.then(|_, _| true);
    }
}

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
/// without redundant disk I/O while typing or scrolling.
pub(super) struct IconStore {
    id: u64,
    fallback_cache: RefCell<Option<Arc<ImageCache>>>,
    entries: RefCell<HashMap<CacheKey, Image>>,
}

impl IconStore {
    pub(super) fn new(later: Later<App>) -> Self {
        let id = NEXT_STORE_ID.fetch_add(1, Ordering::Relaxed);
        register_fallback_wake(id, later.downgrade());
        Self {
            id,
            fallback_cache: RefCell::new(None),
            entries: RefCell::new(HashMap::new()),
        }
    }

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
            return ready_for_other_metric(&entries, spec).unwrap_or_else(|| existing.clone());
        }
        evict_if_full(&mut entries, metric);
        let cache = self.cache_for(shared_cache);
        let image = load_icon(&cache, spec, size_pt, scale);
        entries.insert(key, image.clone());
        if image.is_ready() {
            image
        } else {
            ready_for_other_metric(&entries, spec).unwrap_or(image)
        }
    }

    fn cache_for(&self, shared_cache: Option<&Arc<ImageCache>>) -> Arc<ImageCache> {
        if let Some(cache) = shared_cache {
            return Arc::clone(cache);
        }
        let mut slot = self.fallback_cache.borrow_mut();
        Arc::clone(slot.get_or_insert_with(|| build_fallback_cache(self.id)))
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

impl Drop for IconStore {
    fn drop(&mut self) {
        unregister_fallback_wake(self.id);
    }
}

fn build_fallback_cache(store_id: u64) -> Arc<ImageCache> {
    let scheduled = Arc::new(AtomicBool::new(false));
    Arc::new(ImageCache::new(Arc::new(move || {
        if !scheduled.swap(true, Ordering::AcqRel) {
            let flag = Arc::clone(&scheduled);
            glib::MainContext::default().invoke(move || {
                flag.store(false, Ordering::Release);
                notify_fallback_wake(store_id);
            });
        }
    })))
}

fn evict_if_full(entries: &mut HashMap<CacheKey, Image>, current: Metric) {
    if entries.len() < MAX_CACHED_ICONS {
        return;
    }
    entries.retain(|key, _| key.metric == current);
    if entries.len() >= MAX_CACHED_ICONS {
        entries.clear();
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
