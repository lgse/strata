// SPDX-License-Identifier: MIT

//! User token overrides (`$XDG_CONFIG_HOME/strata/overrides.toml`): off-UI-thread reads with
//! warning diagnostics, and a 75 ms debounced watcher that tracks missing config ancestors and
//! multi-hop or dangling symlink targets.

use std::{
    cell::{Cell, RefCell},
    fs, io,
    path::{Path, PathBuf},
    rc::Rc,
    sync::atomic::{AtomicBool, Ordering},
};

use gio::prelude::*;
use rune::Tx;
use strata_components::progress_dock::Notice;
use strata_core::{
    i18n::tr,
    model::{LoadHandle, Location},
    storage,
};
use strata_fs::adapters::{Watched, watch};
use strata_kit::overrides::Overrides;

use super::watch::{DEBOUNCE, nearest_missing_step, parent_directories};
use crate::{App, slots::WeakLater};

#[cfg(test)]
mod tests;

pub(super) const OVERRIDES_FILE: &str = "overrides.toml";
const LEGACY_STYLESHEET_FILE: &str = "style.css";
const LEGACY_STYLESHEET_NOTICE_SECONDS: f64 = 10.0;
const MAX_SYMLINK_HOPS: usize = 40;

static LEGACY_STYLESHEET_NOTICE_SHOWN: AtomicBool = AtomicBool::new(false);

/// Queues the leftover-`style.css` notice for a starting window; shown at most once per process.
pub(crate) fn schedule_legacy_stylesheet_notice(app: &App) {
    crate::shell::window_later(app).then(|app, tx| {
        show_legacy_stylesheet_notice(
            app,
            tx,
            &storage::config_directory(),
            &LEGACY_STYLESHEET_NOTICE_SHOWN,
        )
    });
}

/// Shows the leftover-`style.css` notice when the file is in `config_dir`, unless `shown`
/// is already set. The file is only inspected, never modified or deleted.
pub(super) fn show_legacy_stylesheet_notice(
    app: &mut App,
    tx: &mut Tx,
    config_dir: &Path,
    shown: &AtomicBool,
) -> bool {
    if !config_dir.join(LEGACY_STYLESHEET_FILE).exists() {
        return false;
    }
    if shown.swap(true, Ordering::Relaxed) {
        return false;
    }
    let notice = Notice::new(tr(
        "Strata no longer reads style.css. Move your changes to overrides.toml, then delete style.css.",
    ))
    .heading(tr("Custom stylesheet no longer used"))
    .warning()
    .shown_for(LEGACY_STYLESHEET_NOTICE_SECONDS);
    crate::transfer::show_notice(app, notice, tx);
    true
}

#[cfg(test)]
pub(crate) fn overrides_path() -> PathBuf {
    storage::config_directory().join(OVERRIDES_FILE)
}

/// One disk read of `overrides.toml`: parsed overrides plus an optional I/O read failure.
pub(crate) struct OverridesSnapshot {
    pub(super) path: PathBuf,
    pub(super) overrides: Overrides,
    pub(super) read_error: Option<io::Error>,
}

pub(super) fn read_overrides(path: &Path) -> OverridesSnapshot {
    match fs::read(path) {
        Ok(bytes) => OverridesSnapshot {
            path: path.to_path_buf(),
            overrides: Overrides::from_bytes(&bytes),
            read_error: None,
        },
        Err(error) if error.kind() == io::ErrorKind::NotFound => OverridesSnapshot {
            path: path.to_path_buf(),
            overrides: Overrides::default(),
            read_error: None,
        },
        Err(error) => OverridesSnapshot {
            path: path.to_path_buf(),
            overrides: Overrides::default(),
            read_error: Some(error),
        },
    }
}

pub(super) fn emit_warnings(snapshot: &OverridesSnapshot) {
    if let Some(error) = &snapshot.read_error {
        tracing::warn!(%error, path = %snapshot.path.display(), "cannot read overrides.toml");
    }
    for error in snapshot.overrides.errors() {
        tracing::warn!(%error, path = %snapshot.path.display(), "invalid overrides.toml rule");
    }
}

/// Resolves `path` when it is a symlink, collecting every intermediate hop and the final target
/// (including a dangling target whose parent directory exists). Returns empty for regular files,
/// missing paths, or symlink loops.
pub(super) fn resolve_link_targets(path: &Path) -> Vec<PathBuf> {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return Vec::new();
    };
    if !meta.file_type().is_symlink() {
        return Vec::new();
    }
    let mut targets = Vec::new();
    let mut current = path.to_path_buf();
    for _ in 0..MAX_SYMLINK_HOPS {
        let Ok(raw_target) = fs::read_link(&current) else {
            break;
        };
        let Some(parent) = current.parent() else {
            return Vec::new();
        };
        let next = parent.join(raw_target);
        current = canonicalize_parent_join(next);
        if current.parent().is_some_and(Path::is_dir)
            && !targets.iter().any(|existing| existing == &current)
        {
            targets.push(current.clone());
        }
    }
    if fs::read_link(&current).is_ok() {
        return Vec::new();
    }
    if let Ok(canonical) = fs::canonicalize(path)
        && !targets.iter().any(|existing| existing == &canonical)
    {
        targets.push(canonical);
    }
    targets
}

fn canonicalize_parent_join(path: PathBuf) -> PathBuf {
    let Some(parent) = path.parent() else {
        return path;
    };
    let Some(name) = path.file_name() else {
        return path;
    };
    match fs::canonicalize(parent) {
        Ok(canonical) => canonical.join(name),
        Err(_) => path,
    }
}

struct MonitorEntry {
    path: PathBuf,
    _handle: LoadHandle,
    #[cfg(test)]
    live: Rc<Cell<bool>>,
}

struct WatcherInner {
    directory: PathBuf,
    path: PathBuf,
    later: WeakLater<App>,
    folder_monitor: RefCell<Option<LoadHandle>>,
    ancestor_monitor: RefCell<Option<(PathBuf, LoadHandle)>>,
    linked_targets: RefCell<Vec<PathBuf>>,
    linked_monitors: RefCell<Vec<MonitorEntry>>,
    pending_refresh: RefCell<Option<glib::SourceId>>,
    generation: Cell<u64>,
    #[cfg(test)]
    reload_count: Cell<usize>,
    #[cfg(test)]
    folder_live: Cell<bool>,
    #[cfg(test)]
    ancestor_live: Cell<bool>,
}

/// Watches `$XDG_CONFIG_HOME/strata/overrides.toml` (falling back to the nearest existing
/// ancestor directory if the config directory does not exist yet) plus every resolved symlink
/// hop and target directory with a 75 ms debounce, cleaning up timers and monitors on drop.
pub(super) struct OverridesWatcher {
    inner: Rc<WatcherInner>,
}

impl OverridesWatcher {
    pub(super) fn new(path: PathBuf, later: WeakLater<App>) -> Self {
        let directory = path
            .parent()
            .expect("overrides.toml path has a parent directory")
            .to_path_buf();
        let targets = resolve_link_targets(&path);
        let inner = Rc::new(WatcherInner {
            directory,
            path,
            later,
            folder_monitor: RefCell::new(None),
            ancestor_monitor: RefCell::new(None),
            linked_targets: RefCell::new(Vec::new()),
            linked_monitors: RefCell::new(Vec::new()),
            pending_refresh: RefCell::new(None),
            generation: Cell::new(0),
            #[cfg(test)]
            reload_count: Cell::new(0),
            #[cfg(test)]
            folder_live: Cell::new(false),
            #[cfg(test)]
            ancestor_live: Cell::new(false),
        });
        sync_folder_watch(&inner, false);
        rebind_linked_monitors(&inner, targets);
        Self { inner }
    }

    /// Rebinds symlink target watches after a synchronous reload and invalidates stale reads.
    #[cfg(test)]
    pub(super) fn sync_linked_targets(&self, targets: Vec<PathBuf>) {
        self.inner
            .generation
            .set(self.inner.generation.get().wrapping_add(1));
        rebind_linked_monitors(&self.inner, targets);
    }

    #[cfg(test)]
    pub(super) fn reload_count(&self) -> usize {
        self.inner.reload_count.get()
    }

    #[cfg(test)]
    pub(super) fn has_pending_refresh(&self) -> bool {
        self.inner.pending_refresh.borrow().is_some()
    }

    #[cfg(test)]
    pub(super) fn has_folder_watch(&self) -> bool {
        self.inner.folder_monitor.borrow().is_some()
    }

    #[cfg(test)]
    pub(super) fn is_folder_watch_live(&self) -> bool {
        self.inner.folder_live.get()
    }

    #[cfg(test)]
    pub(super) fn has_ancestor_watch(&self) -> bool {
        self.inner.ancestor_monitor.borrow().is_some()
    }

    #[cfg(test)]
    pub(super) fn is_ancestor_watch_live(&self) -> bool {
        self.inner.ancestor_live.get()
    }

    #[cfg(test)]
    pub(super) fn watched_linked_directories(&self) -> Vec<PathBuf> {
        self.inner
            .linked_monitors
            .borrow()
            .iter()
            .map(|entry| entry.path.clone())
            .collect()
    }

    #[cfg(test)]
    pub(super) fn all_linked_watches_live(&self) -> bool {
        self.inner
            .linked_monitors
            .borrow()
            .iter()
            .all(|entry| entry.live.get())
    }
}

impl Drop for OverridesWatcher {
    fn drop(&mut self) {
        if let Some(source) = self.inner.pending_refresh.borrow_mut().take() {
            source.remove();
        }
        self.inner.folder_monitor.borrow_mut().take();
        self.inner.ancestor_monitor.borrow_mut().take();
        self.inner.linked_monitors.borrow_mut().clear();
    }
}

fn sync_folder_watch(inner: &Rc<WatcherInner>, schedule_on_promote: bool) {
    if inner.folder_monitor.borrow().is_some() {
        return;
    }
    if inner.directory.is_dir() {
        install_folder_watch(inner, schedule_on_promote);
        return;
    }
    install_ancestor_watch(inner);
}

fn install_folder_watch(inner: &Rc<WatcherInner>, schedule_on_promote: bool) {
    inner.ancestor_monitor.borrow_mut().take();
    #[cfg(test)]
    {
        inner.ancestor_live.set(false);
        inner.folder_live.set(false);
    }
    let changed_inner = Rc::downgrade(inner);
    let live_inner = Rc::downgrade(inner);
    let monitor = watch(
        &Location::local(&inner.directory),
        Watched::Folder,
        move |file, other_file| {
            let Some(inner) = changed_inner.upgrade() else {
                return;
            };
            if is_folder_event(&inner, file, other_file) {
                schedule_refresh(&inner);
            }
        },
        move || {
            if let Some(inner) = live_inner.upgrade() {
                #[cfg(test)]
                inner.folder_live.set(true);
                schedule_refresh(&inner);
            }
        },
    );
    inner.folder_monitor.replace(Some(monitor));
    if schedule_on_promote {
        schedule_refresh(inner);
    }
}

fn install_ancestor_watch(inner: &Rc<WatcherInner>) {
    let Some((ancestor, expected_child)) = nearest_missing_step(&inner.directory) else {
        return;
    };
    if inner
        .ancestor_monitor
        .borrow()
        .as_ref()
        .is_some_and(|(watched, _)| *watched == ancestor)
    {
        return;
    }
    #[cfg(test)]
    inner.ancestor_live.set(false);
    let changed_inner = Rc::downgrade(inner);
    let live_inner = Rc::downgrade(inner);
    let monitor = watch(
        &Location::local(&ancestor),
        Watched::Folder,
        move |file, other_file| {
            let Some(inner) = changed_inner.upgrade() else {
                return;
            };
            let matches =
                |candidate: &gio::File| candidate.path().is_some_and(|path| path == expected_child);
            if matches(file) || other_file.is_some_and(matches) {
                sync_folder_watch(&inner, true);
            }
        },
        move || {
            if let Some(inner) = live_inner.upgrade() {
                #[cfg(test)]
                inner.ancestor_live.set(true);
                sync_folder_watch(&inner, true);
            }
        },
    );
    inner.ancestor_monitor.replace(Some((ancestor, monitor)));
}

fn rebind_linked_monitors(inner: &Rc<WatcherInner>, targets: Vec<PathBuf>) {
    let directories = parent_directories(&targets, &inner.directory);
    inner.linked_targets.replace(targets);
    let mut monitors = inner.linked_monitors.take();
    monitors.retain(|entry| directories.contains(&entry.path));
    for path in directories {
        if monitors.iter().any(|entry| entry.path == path) {
            continue;
        }
        monitors.push(watch_linked_directory(inner, &path));
    }
    inner.linked_monitors.replace(monitors);
}

fn watch_linked_directory(inner: &Rc<WatcherInner>, directory: &Path) -> MonitorEntry {
    let changed_inner = Rc::downgrade(inner);
    let live_inner = Rc::downgrade(inner);
    #[cfg(test)]
    let live_flag = Rc::new(Cell::new(false));
    #[cfg(test)]
    let set_live = Rc::clone(&live_flag);
    let handle = watch(
        &Location::local(directory),
        Watched::Folder,
        move |file, other_file| {
            let Some(inner) = changed_inner.upgrade() else {
                return;
            };
            if is_linked_event(&inner, file, other_file) {
                schedule_refresh(&inner);
            }
        },
        move || {
            #[cfg(test)]
            set_live.set(true);
            if let Some(inner) = live_inner.upgrade() {
                schedule_refresh(&inner);
            }
        },
    );
    MonitorEntry {
        path: directory.to_path_buf(),
        _handle: handle,
        #[cfg(test)]
        live: live_flag,
    }
}

fn is_folder_event(inner: &WatcherInner, file: &gio::File, other_file: Option<&gio::File>) -> bool {
    let matches = |candidate: &gio::File| {
        candidate.path().is_some_and(|path| {
            path == inner.path
                || (path == inner.directory && !inner.directory.is_dir())
                || inner.linked_targets.borrow().contains(&path)
        })
    };
    matches(file) || other_file.is_some_and(matches)
}

fn is_linked_event(inner: &WatcherInner, file: &gio::File, other_file: Option<&gio::File>) -> bool {
    let matches = |candidate: &gio::File| {
        candidate
            .path()
            .is_some_and(|path| inner.linked_targets.borrow().contains(&path))
    };
    matches(file) || other_file.is_some_and(matches)
}

fn schedule_refresh(inner: &Rc<WatcherInner>) {
    if let Some(previous) = inner.pending_refresh.borrow_mut().take() {
        previous.remove();
    }
    let weak = Rc::downgrade(inner);
    let source = glib::timeout_add_local_once(DEBOUNCE, move || {
        let Some(inner) = weak.upgrade() else {
            return;
        };
        inner.pending_refresh.borrow_mut().take();
        trigger_reload(&inner);
    });
    inner.pending_refresh.replace(Some(source));
}

fn trigger_reload(inner: &Rc<WatcherInner>) {
    let generation = inner.generation.get().wrapping_add(1);
    inner.generation.set(generation);
    let path = inner.path.clone();
    let weak_inner = Rc::downgrade(inner);
    let weak_later = inner.later.clone();
    let loaded = storage::writer::run(move || {
        let snapshot = read_overrides(&path);
        let targets = resolve_link_targets(&path);
        (snapshot, targets)
    });
    glib::MainContext::default().spawn_local(async move {
        let Ok((snapshot, targets)) = loaded.await else {
            return;
        };
        let Some(inner) = weak_inner.upgrade() else {
            return;
        };
        if inner.generation.get() != generation {
            return;
        }
        #[cfg(test)]
        inner.reload_count.set(inner.reload_count.get() + 1);
        if !inner.directory.is_dir() {
            inner.folder_monitor.borrow_mut().take();
            #[cfg(test)]
            inner.folder_live.set(false);
            install_ancestor_watch(&inner);
        }
        rebind_linked_monitors(&inner, targets);
        let Some(later) = weak_later.upgrade() else {
            return;
        };
        let check_inner = Rc::downgrade(&inner);
        later.then(move |app: &mut App, tx: &mut Tx| {
            if check_inner
                .upgrade()
                .is_none_or(|inner| inner.generation.get() != generation)
            {
                return false;
            }
            if crate::shell::adopt_overrides(app, snapshot) {
                crate::shell::follow_look_tx(app, tx);
                return true;
            }
            false
        });
    });
}
