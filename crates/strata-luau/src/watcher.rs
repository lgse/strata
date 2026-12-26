// SPDX-License-Identifier: MIT

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use notify::event::ModifyKind;
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};

use strata_plugin_ir::{LOCALES_DIR, locale_of_file};

use crate::error::LuauError;
use crate::runtime::{PluginManager, load_manifest_file};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReloadEvent {
    pub path: PathBuf,
    pub plugin_dir: Option<PathBuf>,
    pub plugin_id: Option<String>,
}

pub struct PluginWatcher {
    _watcher: RecommendedWatcher,
    rx: Receiver<ReloadEvent>,
    watched_roots: Vec<PathBuf>,
}

impl PluginWatcher {
    pub fn new(roots: impl IntoIterator<Item = PathBuf>) -> Result<Self, LuauError> {
        let (tx, rx) = mpsc::channel();
        let mut watched_roots = Vec::new();
        for root in roots {
            if root.is_dir() {
                watched_roots.push(std::fs::canonicalize(&root).unwrap_or(root));
            }
        }

        let roots_cb = watched_roots.clone();
        let mut watcher = notify::recommended_watcher(move |res: notify::Result<Event>| {
            let Ok(event) = res else {
                return;
            };
            if !is_relevant_event_kind(&event.kind) {
                return;
            }
            let folder_change = is_folder_arrival_or_departure(&event.kind);
            for path in event.paths {
                let plugin_dir = if is_plugin_source_file(&path) {
                    find_owning_plugin_dir(&path, &roots_cb)
                } else if folder_change && is_plugin_folder_slot(&path, &roots_cb) {
                    path.join("manifest.toml").is_file().then(|| path.clone())
                } else {
                    continue;
                };
                let plugin_id = plugin_dir
                    .as_ref()
                    .and_then(|dir| load_manifest_file(&dir.join("manifest.toml")).ok())
                    .map(|m| m.id);
                let _ = tx.send(ReloadEvent {
                    path,
                    plugin_dir,
                    plugin_id,
                });
            }
        })
        .map_err(|e| LuauError::Watcher(e.to_string()))?;

        for root in &watched_roots {
            watcher
                .watch(root, RecursiveMode::Recursive)
                .map_err(|e| LuauError::Watcher(format!("watch {}: {e}", root.display())))?;
        }

        Ok(Self {
            _watcher: watcher,
            rx,
            watched_roots,
        })
    }

    #[must_use]
    pub fn watched_roots(&self) -> &[PathBuf] {
        &self.watched_roots
    }

    #[must_use]
    pub fn try_recv(&self) -> Option<ReloadEvent> {
        self.rx.try_recv().ok()
    }

    #[must_use]
    pub fn recv_timeout(&self, timeout: Duration) -> Option<ReloadEvent> {
        self.rx.recv_timeout(timeout).ok()
    }

    #[must_use]
    pub fn drain_events(&self) -> Vec<ReloadEvent> {
        let mut events = Vec::new();
        let mut seen = HashSet::new();
        while let Ok(ev) = self.rx.try_recv() {
            let key = ev
                .plugin_id
                .clone()
                .or_else(|| {
                    ev.plugin_dir
                        .as_ref()
                        .map(|d| d.to_string_lossy().into_owned())
                })
                .unwrap_or_else(|| ev.path.to_string_lossy().into_owned());
            if seen.insert(key) {
                events.push(ev);
            }
        }
        events
    }

    pub fn apply_pending_reloads(
        &self,
        manager: &mut PluginManager,
    ) -> Vec<Result<String, LuauError>> {
        let events = self.drain_events();
        let mut results = Vec::new();
        let mut reloaded_ids = HashSet::new();

        for ev in events {
            let plugin_id = ev
                .plugin_id
                .as_deref()
                .filter(|id| manager.descriptor(id).is_some())
                .map(str::to_owned)
                .or_else(|| manager.plugin_id_for_path(&ev.path));
            let Some(id) = plugin_id else {
                continue;
            };
            if !reloaded_ids.insert(id.clone()) {
                continue;
            }
            match manager.reload_plugin(&id) {
                Ok(()) => {
                    let effective_id = manager.plugin_id_for_path(&ev.path).unwrap_or(id);
                    results.push(Ok(effective_id));
                }
                Err(err) => results.push(Err(err)),
            }
        }
        results
    }
}

fn is_relevant_event_kind(kind: &EventKind) -> bool {
    matches!(
        kind,
        EventKind::Create(_) | EventKind::Modify(_) | EventKind::Remove(_)
    )
}

fn is_folder_arrival_or_departure(kind: &EventKind) -> bool {
    matches!(
        kind,
        EventKind::Create(_) | EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(_))
    )
}

/// Whether `path` is a folder directly under a watched root, or a name there that is gone.
///
/// A plugin folder that is moved or renamed as a whole raises one event for the folder and none
/// for the files in it.
fn is_plugin_folder_slot(path: &Path, roots: &[PathBuf]) -> bool {
    let under_root = path
        .parent()
        .is_some_and(|parent| roots.iter().any(|root| root == parent));
    under_root && (path.is_dir() || path.symlink_metadata().is_err())
}

fn is_plugin_source_file(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    if name == "manifest.toml" {
        return true;
    }
    let in_locales = path
        .parent()
        .and_then(Path::file_name)
        .is_some_and(|parent| parent == LOCALES_DIR);
    if in_locales && locale_of_file(name).is_some() {
        return true;
    }
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("luau"))
}

fn find_owning_plugin_dir(path: &Path, roots: &[PathBuf]) -> Option<PathBuf> {
    let mut cursor = path.parent()?;
    loop {
        if roots.iter().any(|r| r == cursor) {
            return None;
        }
        if cursor.join("manifest.toml").is_file() {
            return Some(cursor.to_path_buf());
        }
        cursor = cursor.parent()?;
    }
}

#[cfg(test)]
mod tests;
