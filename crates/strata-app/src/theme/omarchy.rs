// SPDX-License-Identifier: MIT

//! Omarchy Quattro theme state reading, staged-switch classification, and debounced directory
//! watching with dynamic symlink target rebinding.

use std::{
    cell::{Cell, RefCell},
    fs,
    path::{Path, PathBuf},
    rc::Rc,
};

use gio::prelude::*;
use rune::Tx;
use strata_core::{
    model::{LoadHandle, Location},
    storage,
};
use strata_desktop::settings::OmarchyVariant;
use strata_fs::adapters::{Watched, watch};
use strata_kit::theme::{Theme, omarchy};

use super::watch::DEBOUNCE;
use crate::{App, slots::WeakLater};

#[cfg(test)]
mod tests;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OmarchyState {
    pub(super) slug: String,
    pub(super) colors: String,
}

/// Classification of one disk read of `~/.local/state/omarchy/current`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum OmarchyRead {
    /// Both `theme.name` and `theme/colors.toml` exist and parse into a valid Quattro palette.
    Present(OmarchyState),
    /// `theme.name` still exists, but `theme/colors.toml` is momentarily missing, unreadable, or
    /// invalid (e.g. mid-write or briefly unlinked during a staged theme switch).
    TransientInvalid,
    /// Omarchy theme state is gone (`theme.name` no longer exists).
    Removed,
}

/// Directories the Omarchy watcher tracks for live updates.
pub(super) struct OmarchyWatchTargets {
    pub(super) theme_directory: Option<PathBuf>,
    /// Canonical `current/theme` target plus existing ancestors of `current` up to `HOME`, so
    /// moving, deleting, or recreating `~/.local/state/omarchy` is always observed.
    pub(super) directories: Vec<PathBuf>,
}

/// One disk scan of Omarchy's theme state together with the directories to watch.
pub(super) struct OmarchySnapshot {
    pub(super) read: OmarchyRead,
    pub(super) targets: OmarchyWatchTargets,
}

pub(super) fn omarchy_state_dir() -> PathBuf {
    crate::launch::home_directory().join(".local/state/omarchy/current")
}

pub(super) fn omarchy_theme_of(state: &OmarchyState, variant: OmarchyVariant) -> Option<Theme> {
    let mapped = match variant {
        OmarchyVariant::Lighter => omarchy::Variant::Lighter,
        OmarchyVariant::Darker => omarchy::Variant::Darker,
        OmarchyVariant::Contrast => omarchy::Variant::Contrast,
    };
    omarchy::theme(&state.slug, &state.colors, mapped)
}

pub(super) fn read_omarchy_state(state_dir: &Path) -> OmarchyRead {
    let name_path = state_dir.join("theme.name");
    let Ok(raw_slug) = fs::read_to_string(&name_path) else {
        return if name_path.is_file() {
            OmarchyRead::TransientInvalid
        } else {
            OmarchyRead::Removed
        };
    };
    let slug = raw_slug.trim();
    if slug.is_empty() {
        return OmarchyRead::TransientInvalid;
    }
    let Ok(colors) = fs::read_to_string(state_dir.join("theme/colors.toml")) else {
        return OmarchyRead::TransientInvalid;
    };
    let state = OmarchyState {
        slug: slug.to_owned(),
        colors,
    };
    if omarchy_theme_of(&state, OmarchyVariant::default()).is_some() {
        OmarchyRead::Present(state)
    } else {
        OmarchyRead::TransientInvalid
    }
}

pub(super) fn read_omarchy_snapshot(state_dir: &Path, home_dir: &Path) -> OmarchySnapshot {
    let theme_directory = fs::canonicalize(state_dir.join("theme"))
        .ok()
        .filter(|path| path.is_dir());
    let mut directories = Vec::new();
    for path in theme_directory
        .iter()
        .map(PathBuf::as_path)
        .chain(
            state_dir
                .ancestors()
                .take_while(|path| path.starts_with(home_dir)),
        )
        .filter(|path| path.is_dir())
    {
        if !directories
            .iter()
            .any(|existing: &PathBuf| existing == path)
        {
            directories.push(path.to_path_buf());
        }
    }
    OmarchySnapshot {
        read: read_omarchy_state(state_dir),
        targets: OmarchyWatchTargets {
            theme_directory,
            directories,
        },
    }
}

pub(super) fn is_omarchy_theme_event(state_dir: &Path, file: &gio::File) -> bool {
    file.path().is_some_and(|path| {
        state_dir.starts_with(&path)
            || path == state_dir.join("theme")
            || path == state_dir.join("theme.name")
            || path == state_dir.join("theme/colors.toml")
    })
}

struct MonitorEntry {
    path: PathBuf,
    _handle: LoadHandle,
    #[cfg(test)]
    live: Rc<Cell<bool>>,
}

struct WatcherInner {
    state_dir: PathBuf,
    home_dir: PathBuf,
    later: WeakLater<App>,
    theme_directory: RefCell<Option<PathBuf>>,
    monitors: RefCell<Vec<MonitorEntry>>,
    pending_refresh: RefCell<Option<glib::SourceId>>,
    generation: Cell<u64>,
    #[cfg(test)]
    reload_count: Cell<usize>,
}

/// Watches Omarchy's canonical `current/theme` target directory and state ancestors with a 75 ms
/// debounce, rebinding whenever `current/theme` moves and cleaning up timers/monitors on drop.
pub(super) struct OmarchyWatcher {
    inner: Rc<WatcherInner>,
}

impl OmarchyWatcher {
    pub(super) fn new(
        state_dir: PathBuf,
        home_dir: PathBuf,
        targets: OmarchyWatchTargets,
        later: WeakLater<App>,
    ) -> Self {
        let inner = Rc::new(WatcherInner {
            state_dir,
            home_dir,
            later,
            theme_directory: RefCell::new(None),
            monitors: RefCell::new(Vec::new()),
            pending_refresh: RefCell::new(None),
            generation: Cell::new(0),
            #[cfg(test)]
            reload_count: Cell::new(0),
        });
        rebind_monitors(&inner, &targets.directories, targets.theme_directory);
        Self { inner }
    }

    /// Rebinds monitors after a synchronous reload and invalidates any stale in-flight reads.
    #[cfg(test)]
    pub(super) fn sync_watches(&self, targets: OmarchyWatchTargets) {
        self.inner
            .generation
            .set(self.inner.generation.get().wrapping_add(1));
        rebind_monitors(&self.inner, &targets.directories, targets.theme_directory);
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
    pub(super) fn watched_directories(&self) -> Vec<PathBuf> {
        self.inner
            .monitors
            .borrow()
            .iter()
            .map(|entry| entry.path.clone())
            .collect()
    }

    #[cfg(test)]
    pub(super) fn watched_theme_directory(&self) -> Option<PathBuf> {
        self.inner.theme_directory.borrow().clone()
    }

    #[cfg(test)]
    pub(super) fn all_watches_live(&self) -> bool {
        let monitors = self.inner.monitors.borrow();
        !monitors.is_empty() && monitors.iter().all(|entry| entry.live.get())
    }
}

impl Drop for OmarchyWatcher {
    fn drop(&mut self) {
        if let Some(source) = self.inner.pending_refresh.borrow_mut().take() {
            source.remove();
        }
        self.inner.monitors.borrow_mut().clear();
    }
}

fn rebind_monitors(
    inner: &Rc<WatcherInner>,
    directories: &[PathBuf],
    theme_directory: Option<PathBuf>,
) {
    inner.theme_directory.replace(theme_directory);
    let mut monitors = inner.monitors.take();
    monitors.retain(|entry| directories.contains(&entry.path));
    for path in directories {
        if monitors.iter().any(|entry| &entry.path == path) {
            continue;
        }
        monitors.push(watch_directory(inner, path));
    }
    inner.monitors.replace(monitors);
}

fn watch_directory(inner: &Rc<WatcherInner>, directory: &Path) -> MonitorEntry {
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
            if is_relevant_event(&inner, file, other_file) {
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

fn is_relevant_event(
    inner: &WatcherInner,
    file: &gio::File,
    other_file: Option<&gio::File>,
) -> bool {
    let matches = |candidate: &gio::File| {
        is_omarchy_theme_event(&inner.state_dir, candidate)
            || inner.theme_directory.borrow().as_ref().is_some_and(|dir| {
                candidate
                    .path()
                    .is_some_and(|path| path == dir.join("colors.toml"))
            })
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
    let state_dir = inner.state_dir.clone();
    let home_dir = inner.home_dir.clone();
    let weak_inner = Rc::downgrade(inner);
    let weak_later = inner.later.clone();
    let loaded = storage::writer::run(move || read_omarchy_snapshot(&state_dir, &home_dir));
    glib::MainContext::default().spawn_local(async move {
        let Ok(snapshot) = loaded.await else {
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
        rebind_monitors(
            &inner,
            &snapshot.targets.directories,
            snapshot.targets.theme_directory,
        );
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
            if crate::shell::adopt_omarchy(app, snapshot.read) {
                crate::shell::follow_look_tx(app, tx);
                return true;
            }
            false
        });
    });
}
