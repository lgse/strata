// SPDX-License-Identifier: MIT

//! Window-scoped [`Plugins`] [`Part`], live browser/focus/preference wiring, and annotation store access.

use std::cell::RefCell;
#[cfg(test)]
use std::path::Path;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use rune::{El, Tx};
use strata_core::model::Location;
use strata_fs::app::BrowserEvent;
use strata_fs::services::ListenerGuard;

use super::{
    AnnotationStore, ChangeCallback, ComposedColumn, ComposedDirectoryAnnotation, NEXT_WINDOW_ID,
    PluginChange, PluginService, shared,
};
use crate::{
    App, shell,
    slots::{Frame, Later, Listener, Part, Place, Scope, Setup},
};

/// Window-scoped [`Part`] connecting a window to the process-wide [`PluginService`].
pub(crate) struct Plugins {
    window_id: u64,
    service: Rc<PluginService>,
    store: AnnotationStore,
    last_synced_dirs: RefCell<Vec<Location>>,
    seen_annotation_rev: u64,
    seen_sidebar_rev: u64,
    seen_ui_rev: (u64, u64),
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

    fn listen(_: &Setup<'_>) -> Option<Listener<App>> {
        Some(Box::new(|event, browser, heard| match event {
            BrowserEvent::ColumnAdded { .. }
            | BrowserEvent::ColumnReloaded { .. }
            | BrowserEvent::Reset
            | BrowserEvent::ColumnsTruncated { .. }
            | BrowserEvent::ColumnsRelocated { .. } => {
                heard.then(on_visible_dirs_changed);
            }
            BrowserEvent::EntriesSpliced { depth, .. }
            | BrowserEvent::EntriesInserted { depth, .. }
            | BrowserEvent::EntriesReplaced { depth, .. } => {
                if let Some(loc) = browser.location_at(*depth)
                    && loc.native_path().is_some()
                {
                    heard.then(move |app: &mut App, _: &mut Tx| {
                        app.plugins.on_dir_changed(loc);
                        false
                    });
                }
            }
            BrowserEvent::ColumnRefreshing { depth } => {
                if let Some(loc) = browser.location_at(*depth)
                    && loc.native_path().is_some()
                {
                    heard.then(move |app: &mut App, _: &mut Tx| {
                        app.plugins.on_refresh(loc);
                        false
                    });
                }
            }
            _ => {}
        }))
    }

    fn switched(app: &mut App, tx: &mut Tx) {
        let _ = on_visible_dirs_changed(app, tx);
    }

    fn tab_shown(app: &mut App, tx: &mut Tx) {
        let _ = on_visible_dirs_changed(app, tx);
    }

    fn poll(app: &mut App, _clock: f64, tx: &mut Tx) -> bool {
        sync_visible_dirs(app);
        let global_rev = app.plugins.global_annotation_rev();
        let sidebar_rev = app.plugins.service.global_sidebar_rev();
        let ui_rev = app.plugins.service.ui_revision();
        let mut changed = false;
        if global_rev != app.plugins.seen_annotation_rev || ui_rev != app.plugins.seen_ui_rev {
            app.plugins.seen_annotation_rev = global_rev;
            app.plugins.seen_ui_rev = ui_rev;
            changed |= crate::list::sync_plugin_columns(app);
            changed |= crate::sort::sync_plugin_sorts(app, true, tx);
        }
        if sidebar_rev != app.plugins.seen_sidebar_rev {
            app.plugins.seen_sidebar_rev = sidebar_rev;
            changed |= crate::sidebar::sync_plugin_sections(app, Some(tx));
        }
        changed | crate::sort::flush_deferred_plugin_sorts(app, tx)
    }
}

impl Drop for Plugins {
    fn drop(&mut self) {
        self.service.unregister_window(self.window_id);
    }
}

impl Plugins {
    fn attach_service(service: Rc<PluginService>, later: Later<App>) -> Self {
        let window_id = NEXT_WINDOW_ID.fetch_add(1, Ordering::Relaxed);
        service.register_window(window_id, later.downgrade());
        let observer_later = later.clone();
        let observer = service.observe(Rc::new(move |change| {
            let change_for_ui = change.clone();
            observer_later.then(move |app: &mut App, tx: &mut Tx| {
                handle_plugin_change(app, &change_for_ui, tx)
            });
        }));
        let store = if service.globally_enabled() {
            service.snapshot_annotation_store()
        } else {
            AnnotationStore::default()
        };
        let seen_annotation_rev = service.global_annotation_rev();
        let seen_sidebar_rev = service.global_sidebar_rev();
        let seen_ui_rev = service.ui_revision();
        Self {
            window_id,
            service,
            store,
            last_synced_dirs: RefCell::new(Vec::new()),
            seen_annotation_rev,
            seen_sidebar_rev,
            seen_ui_rev,
            #[cfg(test)]
            later,
            _observer: observer,
        }
    }

    pub(crate) fn window_id(&self) -> u64 {
        self.window_id
    }

    pub(crate) fn service(&self) -> Rc<PluginService> {
        Rc::clone(&self.service)
    }

    /// Syncs this window's visible directory list (1 for List/Icons; all open columns for Columns).
    pub(crate) fn sync_visible_dirs(&self, targets: Vec<Location>) {
        {
            let mut last = self.last_synced_dirs.borrow_mut();
            if *last == targets {
                return;
            }
            *last = targets.clone();
        }
        self.service
            .sync_window_visible_dirs(self.window_id, targets);
    }

    /// Notifies the annotator that working-tree entries changed in `loc` (150ms debounce).
    pub(crate) fn on_dir_changed(&self, loc: Location) {
        self.service.on_dir_changed(loc);
    }

    /// Forces immediate cache invalidation and re-annotation for `loc` (`F5` / manual refresh).
    pub(crate) fn on_refresh(&self, loc: Location) {
        self.service.on_refresh(loc);
    }

    /// Notifies the annotator that this window regained focus (1s per-root cooldown).
    pub(crate) fn on_window_focused(&self) {
        self.service.on_window_focused();
    }

    /// Returns the composed directory annotation for `loc` with zero UI-thread FS I/O.
    pub(crate) fn annotation_for(&self, loc: &Location) -> Option<&ComposedDirectoryAnnotation> {
        if !self.service.globally_enabled() {
            return None;
        }
        self.store.get(loc)
    }

    /// Returns a cheap `Arc` clone of the composed directory annotation for `loc`, if cached.
    pub(crate) fn annotation_arc_for(
        &self,
        loc: &Location,
    ) -> Option<Arc<ComposedDirectoryAnnotation>> {
        if !self.service.globally_enabled() {
            return None;
        }
        self.store.get_arc(loc)
    }

    /// Returns the active plugin columns for `loc`, falling back to last-active same-`scope_root`
    /// columns during `< 5 ms` intra-repo directory transitions to prevent column flicker.
    pub(crate) fn columns_for_location(&self, loc: &Location) -> Vec<ComposedColumn> {
        if !self.service.globally_enabled() {
            return Vec::new();
        }
        if let Some(ann) = self.store.get(loc) {
            return ann.columns.clone();
        }
        if let Some(last_root) = self.store.last_active_scope_root()
            && loc.native_path().is_some_and(|p| p.starts_with(last_root))
            && let Some(cols) = self.store.last_active_columns_for_scope(last_root)
        {
            return cols.to_vec();
        }
        Vec::new()
    }

    /// Returns the worker-reported canonical `scope_root` associated with `loc`, if known.
    #[cfg(test)]
    pub(crate) fn scope_root_for(&self, loc: &Location) -> Option<&Path> {
        if !self.service.globally_enabled() {
            return None;
        }
        self.store.scope_root_for(loc)
    }

    /// Returns the most recently active `scope_root` hint to avoid List column flicker.
    #[cfg(test)]
    pub(crate) fn last_active_scope_root(&self) -> Option<&Path> {
        if !self.service.globally_enabled() {
            return None;
        }
        self.store.last_active_scope_root()
    }

    /// Returns last-active columns if `scope_root` matches the active scope hint.
    #[cfg(test)]
    pub(crate) fn last_active_columns_for_scope(
        &self,
        scope_root: &Path,
    ) -> Option<&[ComposedColumn]> {
        if !self.service.globally_enabled() {
            return None;
        }
        self.store.last_active_columns_for_scope(scope_root)
    }

    /// Returns the monotonic revision for `loc` (`0` when absent or globally disabled).
    pub(crate) fn annotation_rev(&self, loc: &Location) -> u64 {
        if !self.service.globally_enabled() {
            return 0;
        }
        self.store.rev_for(loc)
    }

    /// Returns the global monotonic annotation revision across all directories.
    pub(crate) fn global_annotation_rev(&self) -> u64 {
        self.service.global_annotation_rev()
    }

    /// Toggles `Preferences::plugins_enabled` across the service and immediately syncs local state.
    pub(crate) fn set_globally_enabled(&mut self, enabled: bool) {
        if !enabled {
            self.store.clear();
        }
        self.service.set_globally_enabled(enabled);
    }

    pub(super) fn apply_annotation_ready(
        &mut self,
        loc: Location,
        scope_root: Option<PathBuf>,
        composed: Arc<ComposedDirectoryAnnotation>,
    ) {
        if self.service.globally_enabled() {
            self.store.upsert(loc, scope_root, composed);
        }
    }

    pub(super) fn clear_local_annotations(&mut self) {
        self.store.clear();
    }

    #[cfg(test)]
    pub(crate) fn inject_annotation_for_test(
        &mut self,
        loc: Location,
        scope_root: Option<PathBuf>,
        composed: ComposedDirectoryAnnotation,
    ) {
        self.store.upsert(loc, scope_root, Arc::new(composed));
    }

    #[cfg(test)]
    pub(crate) fn swap_service_for_test(&mut self, service: Rc<PluginService>) {
        let replacement = Self::attach_service(service, self.later.clone());
        *self = replacement;
    }

    #[cfg(test)]
    pub(crate) fn new_for_test(service: Rc<PluginService>, later: Later<App>) -> Self {
        Self::attach_service(service, later)
    }
}

fn handle_plugin_change(app: &mut App, change: &PluginChange, tx: &mut Tx) -> bool {
    let mut changed = crate::preview::on_plugin_change(app, change, tx);
    match change {
        PluginChange::EnabledChanged {
            plugin_id,
            enabled: false,
        } => {
            crate::sort::clear_plugin_by_id(app, plugin_id, tx);
            let _ = crate::list::sync_plugin_columns(app);
            let _ = crate::sidebar::sync_plugin_sections(app, Some(tx));
            changed = true;
        }
        PluginChange::ReloadedAll
        | PluginChange::PluginReloaded { .. }
        | PluginChange::EnabledChanged { enabled: true, .. }
        | PluginChange::ConfigChanged { .. } => {
            changed |= crate::list::sync_plugin_columns(app);
            changed |= crate::sort::sync_plugin_sorts(app, true, tx);
            changed |= crate::sidebar::sync_plugin_sections(app, Some(tx));
        }
        PluginChange::OverrideBuiltinChanged { .. } | PluginChange::HealthChanged { .. } => {
            changed |= crate::sidebar::sync_plugin_sections(app, Some(tx));
        }
    }
    changed
}

/// Collects the window's currently visible directories (all open columns in Columns view;
/// active directory in List/Icons) and syncs them with `PluginService`.
pub(crate) fn sync_visible_dirs(app: &App) {
    let targets = visible_dirs(app);
    app.plugins.sync_visible_dirs(targets);
}

fn visible_dirs(app: &App) -> Vec<Location> {
    if shell::view_focus(app) == Some(crate::columns::VIEW) {
        let mut out = Vec::new();
        for depth in 0..app.columns.column_count() {
            if let Some(loc) = app.columns.listing(depth).map(|c| c.location().clone())
                && !out.contains(&loc)
            {
                out.push(loc);
            }
        }
        for loc in (0..).map_while(|depth| app.browser.location_at(depth)) {
            if !out.contains(&loc) {
                out.push(loc);
            }
        }
        out
    } else {
        app.browser.active_location().into_iter().collect()
    }
}

fn on_visible_dirs_changed(app: &mut App, tx: &mut Tx) -> bool {
    sync_visible_dirs(app);
    let cols = crate::list::sync_plugin_columns(app);
    let sort = crate::sort::sync_plugin_sorts(app, true, tx);
    cols | sort
}

/// Centralized live sync for `Preferences::plugins_enabled`.
///
/// Clears active plugin sorts and List plugin columns immediately when disabled, and
/// re-syncs visible directories when re-enabled.
pub(crate) fn sync_globally_enabled(app: &mut App, enabled: bool, tx: &mut Tx) -> bool {
    let was = app.plugins.service.globally_enabled();
    if was == enabled {
        return false;
    }
    app.plugins.set_globally_enabled(enabled);
    if !enabled {
        crate::sort::clear_all_plugin_sorts(app, tx);
        crate::list::sync_plugin_columns(app);
        crate::sidebar::sync_plugin_sections(app, Some(tx));
    } else {
        app.plugins.last_synced_dirs.borrow_mut().clear();
        sync_visible_dirs(app);
        crate::sidebar::sync_plugin_sections(app, Some(tx));
    }
    true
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
