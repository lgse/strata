// SPDX-License-Identifier: MIT

//! Debounced, `.toml`-filtered custom theme watcher that also follows symlinked theme targets
//! (including dangling links whose parent directories already exist) and rebinds watches on reload.

use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

use gio::prelude::*;
use rune::Tx;
use strata_core::{
    model::{LoadHandle, Location},
    storage,
};
use strata_fs::adapters::{Watched, watch};
use strata_kit::{
    overrides::OverrideError,
    theme::{Theme, ThemeError, parse_custom},
};

use crate::{App, slots::WeakLater};

#[cfg(test)]
mod tests;

pub(super) const DEBOUNCE: Duration = Duration::from_millis(75);
const MAX_SYMLINK_HOPS: usize = 40;

#[derive(Debug)]
pub(super) enum CustomThemeWarning {
    Read { path: PathBuf, error: io::Error },
    Parse { path: PathBuf, error: ThemeError },
    Token { path: PathBuf, error: OverrideError },
}

/// One disk scan of `themes_directory()`: parsed custom themes, all `.toml` stems present on disk
/// (including symlinks), and any read/parse warnings to emit on the UI thread.
pub(crate) struct CustomThemeSnapshot {
    pub(super) themes: Vec<Theme>,
    pub(super) present_ids: HashSet<String>,
    pub(super) warnings: Vec<CustomThemeWarning>,
}

pub(super) fn emit_warnings(warnings: &[CustomThemeWarning]) {
    for warning in warnings {
        match warning {
            CustomThemeWarning::Read { path, error } => {
                tracing::warn!(%error, path = %path.display(), "cannot read custom theme");
            }
            CustomThemeWarning::Parse { path, error } => {
                tracing::warn!(%error, path = %path.display(), "invalid custom theme");
            }
            CustomThemeWarning::Token { path, error } => {
                tracing::warn!(%error, path = %path.display(), "invalid token in custom theme");
            }
        }
    }
}

pub(super) fn read_custom_themes_in(directory: &Path) -> CustomThemeSnapshot {
    let mut snapshot = CustomThemeSnapshot {
        themes: Vec::new(),
        present_ids: HashSet::new(),
        warnings: Vec::new(),
    };
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) => {
            if error.kind() != io::ErrorKind::NotFound {
                snapshot.warnings.push(CustomThemeWarning::Read {
                    path: directory.to_path_buf(),
                    error,
                });
            }
            return snapshot;
        }
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !is_toml_extension(&path) || path.is_dir() {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        snapshot.present_ids.insert(stem.to_owned());
        let contents = match fs::read_to_string(&path) {
            Ok(contents) => contents,
            Err(error) => {
                // Dangling symlinks return NotFound until a generator writes their target.
                if error.kind() != io::ErrorKind::NotFound {
                    snapshot
                        .warnings
                        .push(CustomThemeWarning::Read { path, error });
                }
                continue;
            }
        };
        match parse_custom(stem, &contents) {
            Ok(theme) => {
                for error in theme.tokens.errors() {
                    snapshot.warnings.push(CustomThemeWarning::Token {
                        path: path.clone(),
                        error: error.clone(),
                    });
                }
                snapshot.themes.push(theme);
            }
            Err(error) => snapshot
                .warnings
                .push(CustomThemeWarning::Parse { path, error }),
        }
    }
    snapshot
}

pub(super) fn linked_theme_targets(directory: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(directory) else {
        return Vec::new();
    };
    entries
        .filter_map(Result::ok)
        .filter(|entry| {
            is_toml_extension(&entry.path())
                && entry
                    .file_type()
                    .is_ok_and(|file_type| file_type.is_symlink())
        })
        .filter_map(|entry| resolve_theme_link(&entry.path()))
        .collect()
}

/// Resolves a `.toml` symlink to its canonical target path. A missing target still resolves
/// through its symlink chain and canonical parent directory so its folder is watched until the
/// file appears.
fn resolve_theme_link(link: &Path) -> Option<PathBuf> {
    if let Ok(canonical) = fs::canonicalize(link) {
        return Some(canonical);
    }
    let mut current = link.to_path_buf();
    for _ in 0..MAX_SYMLINK_HOPS {
        let Ok(raw_target) = fs::read_link(&current) else {
            break;
        };
        current = current.parent()?.join(raw_target);
    }
    if fs::read_link(&current).is_ok() {
        return None;
    }
    Some(
        fs::canonicalize(current.parent()?)
            .ok()?
            .join(current.file_name()?),
    )
}

/// Returns `(existing_ancestor, expected_child)` for a missing `directory` so the watcher can
/// observe external creation of `directory` (or its missing parent) after startup.
pub(super) fn nearest_missing_step(directory: &Path) -> Option<(PathBuf, PathBuf)> {
    let mut child = directory;
    while let Some(parent) = child.parent() {
        if parent.is_dir() {
            return Some((parent.to_path_buf(), child.to_path_buf()));
        }
        child = parent;
    }
    None
}

fn is_toml_extension(path: &Path) -> bool {
    path.extension().and_then(|ext| ext.to_str()) == Some("toml")
}

/// Each target's parent directory, once, omitting `skip_dir` which already has the folder watch.
pub(super) fn parent_directories(targets: &[PathBuf], skip_dir: &Path) -> Vec<PathBuf> {
    let mut directories: Vec<PathBuf> = Vec::new();
    for parent in targets.iter().filter_map(|target| target.parent()) {
        if parent != skip_dir && !directories.iter().any(|path| path == parent) {
            directories.push(parent.to_path_buf());
        }
    }
    directories
}

struct WatcherInner {
    directory: PathBuf,
    later: WeakLater<App>,
    folder_monitor: RefCell<Option<LoadHandle>>,
    ancestor_monitor: RefCell<Option<(PathBuf, LoadHandle)>>,
    linked_targets: RefCell<Vec<PathBuf>>,
    linked_monitors: RefCell<Vec<(PathBuf, LoadHandle)>>,
    pending_refresh: RefCell<Option<glib::SourceId>>,
    generation: Cell<u64>,
    #[cfg(test)]
    reload_count: Cell<usize>,
    #[cfg(test)]
    ancestor_live: Cell<bool>,
}

/// Watches `themes_directory()` and every resolved `.toml` symlink target directory with a 75 ms
/// debounce, cleaning up all timers and monitor handles on drop.
pub(super) struct CustomThemeWatcher {
    inner: Rc<WatcherInner>,
}

impl CustomThemeWatcher {
    pub(super) fn new(directory: PathBuf, later: WeakLater<App>) -> Self {
        let targets = linked_theme_targets(&directory);
        let inner = Rc::new(WatcherInner {
            directory,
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
            ancestor_live: Cell::new(false),
        });
        sync_folder_watch(&inner, false);
        rebind_linked_monitors(&inner, targets);
        Self { inner }
    }

    pub(super) fn ensure_folder_watch(&self) {
        sync_folder_watch(&self.inner, false);
    }

    /// Rebinds symlink target watches after a synchronous reload and invalidates stale in-flight reads.
    pub(super) fn sync_linked_targets(&self, targets: Vec<PathBuf>) {
        self.inner
            .generation
            .set(self.inner.generation.get().wrapping_add(1));
        rebind_linked_monitors(&self.inner, targets);
    }

    #[cfg(test)]
    pub(super) fn watched_linked_directories(&self) -> Vec<PathBuf> {
        self.inner
            .linked_monitors
            .borrow()
            .iter()
            .map(|(path, _)| path.clone())
            .collect()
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
    pub(super) fn has_ancestor_watch(&self) -> bool {
        self.inner.ancestor_monitor.borrow().is_some()
    }

    #[cfg(test)]
    pub(super) fn is_ancestor_watch_live(&self) -> bool {
        self.inner.ancestor_live.get()
    }
}

impl Drop for CustomThemeWatcher {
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
    monitors.retain(|(path, _)| directories.contains(path));
    for path in directories {
        if monitors.iter().any(|(watched, _)| *watched == path) {
            continue;
        }
        let monitor = watch_linked_directory(inner, &path);
        monitors.push((path, monitor));
    }
    inner.linked_monitors.replace(monitors);
}

fn watch_linked_directory(inner: &Rc<WatcherInner>, directory: &Path) -> LoadHandle {
    let changed_inner = Rc::downgrade(inner);
    let live_inner = Rc::downgrade(inner);
    watch(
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
            if let Some(inner) = live_inner.upgrade() {
                schedule_refresh(&inner);
            }
        },
    )
}

fn is_folder_event(inner: &WatcherInner, file: &gio::File, other_file: Option<&gio::File>) -> bool {
    let matches = |candidate: &gio::File| {
        is_custom_theme_file(&inner.directory, candidate) || is_linked_file(inner, candidate)
    };
    matches(file) || other_file.is_some_and(matches)
}

fn is_linked_event(inner: &WatcherInner, file: &gio::File, other_file: Option<&gio::File>) -> bool {
    is_linked_file(inner, file) || other_file.is_some_and(|other| is_linked_file(inner, other))
}

fn is_custom_theme_file(directory: &Path, file: &gio::File) -> bool {
    file.path()
        .is_some_and(|path| path.parent() == Some(directory) && is_toml_extension(&path))
}

fn is_linked_file(inner: &WatcherInner, file: &gio::File) -> bool {
    file.path()
        .is_some_and(|path| inner.linked_targets.borrow().contains(&path))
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
    let directory = inner.directory.clone();
    let weak_inner = Rc::downgrade(inner);
    let weak_later = inner.later.clone();
    let loaded = storage::writer::run(move || {
        let snapshot = read_custom_themes_in(&directory);
        let targets = linked_theme_targets(&directory);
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
            if crate::shell::adopt_custom_themes(app, snapshot) {
                crate::shell::follow_look_tx(app, tx);
                return true;
            }
            false
        });
    });
}
