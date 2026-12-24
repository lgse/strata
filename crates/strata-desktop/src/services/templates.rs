// SPDX-License-Identifier: MIT

//! The user's document templates (`~/Templates`), for the "New Document" menu.

use std::{
    cell::{Cell, OnceCell, RefCell},
    cmp::Ordering,
    fs,
    path::{Path, PathBuf},
    rc::{Rc, Weak},
    time::Duration,
};

use gio::prelude::*;
use strata_fs::app::compare_display_names;

#[cfg(test)]
mod tests;

/// Folders nested deeper than this below the templates folder are not scanned.
const MAX_DEPTH: usize = 5;
/// The scan stops after this many template files so a huge folder cannot flood the menu.
const MAX_TEMPLATES: usize = 100;
/// Monitor events closer together than this cause one rescan.
const RESCAN_DELAY: Duration = Duration::from_millis(200);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TemplateNode {
    /// A template file; `label` is its file name without the extension.
    File { path: PathBuf, label: String },
    /// A subfolder holding at least one template, shown as a nested submenu.
    Folder {
        label: String,
        children: Vec<TemplateNode>,
    },
}

/// The XDG Templates folder, or None when it is unset, not a directory, or is `$HOME`
/// itself (Nautilus refuses a home-directory templates folder so the whole home folder
/// never becomes a menu).
pub fn templates_dir() -> Option<PathBuf> {
    templates_dir_in(
        glib::user_special_dir(glib::UserDirectory::Templates),
        &glib::home_dir(),
    )
}

/// Testable core of [`templates_dir`].
pub fn templates_dir_in(special: Option<PathBuf>, home: &Path) -> Option<PathBuf> {
    let dir = special?;
    if !dir.is_dir() || same_dir(&dir, home) {
        return None;
    }
    Some(dir)
}

fn same_dir(left: &Path, right: &Path) -> bool {
    match (fs::canonicalize(left), fs::canonicalize(right)) {
        (Ok(left), Ok(right)) => left == right,
        _ => left == right,
    }
}

/// Scans `dir` synchronously and returns the tree to show (empty when nothing qualifies).
pub fn discover(dir: &Path) -> Vec<TemplateNode> {
    scan(dir).templates
}

struct Scan {
    templates: Vec<TemplateNode>,
    /// Every folder that was listed, so it can be watched for new templates.
    folders: Vec<PathBuf>,
}

fn scan(dir: &Path) -> Scan {
    let mut walk = Walk {
        remaining: MAX_TEMPLATES,
        folders: Vec::new(),
    };
    let templates = walk.list(dir, 0);
    Scan {
        templates,
        folders: walk.folders,
    }
}

struct Walk {
    remaining: usize,
    folders: Vec<PathBuf>,
}

enum Candidate {
    File(PathBuf),
    Folder(PathBuf),
}

impl Walk {
    fn list(&mut self, dir: &Path, depth: usize) -> Vec<TemplateNode> {
        let Ok(entries) = fs::read_dir(dir) else {
            return Vec::new();
        };
        self.folders.push(dir.to_path_buf());
        let mut candidates: Vec<(String, Candidate)> = entries
            .filter_map(Result::ok)
            .filter_map(|entry| candidate(entry.path(), depth))
            .collect();
        candidates.sort_by(|(left, _), (right, _)| compare_labels(left, right));
        let mut nodes = Vec::new();
        for (label, candidate) in candidates {
            if self.remaining == 0 {
                break;
            }
            match candidate {
                Candidate::File(path) => {
                    self.remaining -= 1;
                    nodes.push(TemplateNode::File { path, label });
                }
                Candidate::Folder(path) => {
                    let children = self.list(&path, depth + 1);
                    if !children.is_empty() {
                        nodes.push(TemplateNode::Folder { label, children });
                    }
                }
            }
        }
        nodes
    }
}

/// Classifies one directory entry, following symlinks, with the label it would show.
fn candidate(path: PathBuf, depth: usize) -> Option<(String, Candidate)> {
    let name = path.file_name()?.to_string_lossy().into_owned();
    if name.starts_with('.') || name.ends_with('~') {
        return None;
    }
    let metadata = fs::metadata(&path).ok()?;
    if metadata.is_file() {
        let label = path.file_stem()?.to_string_lossy().into_owned();
        Some((label, Candidate::File(path)))
    } else if metadata.is_dir() && depth < MAX_DEPTH {
        Some((name, Candidate::Folder(path)))
    } else {
        None
    }
}

fn compare_labels(left: &str, right: &str) -> Ordering {
    compare_display_names(left, right).then_with(|| left.cmp(right))
}

/// Keeps the discovered templates current while the app runs.
pub struct TemplateCatalog {
    dir: Option<PathBuf>,
    templates: RefCell<Rc<[TemplateNode]>>,
    monitors: RefCell<Vec<gio::FileMonitor>>,
    pending: RefCell<Option<glib::SourceId>>,
    /// Bumped whenever a rescan starts; a finished scan with an older number is stale.
    generation: Cell<u64>,
}

impl TemplateCatalog {
    /// Scans `dir` once synchronously, then watches it (and its discovered subfolders)
    /// with GIO directory monitors and rescans after changes.
    pub fn new(dir: Option<PathBuf>) -> Rc<Self> {
        let initial = dir.as_deref().map(scan);
        let catalog = Rc::new(Self {
            dir,
            templates: RefCell::new(Rc::from(Vec::new())),
            monitors: RefCell::new(Vec::new()),
            pending: RefCell::new(None),
            generation: Cell::new(0),
        });
        if let Some(initial) = initial {
            catalog.apply(initial);
        }
        catalog
    }

    /// The latest scan.
    pub fn templates(&self) -> Rc<[TemplateNode]> {
        self.templates.borrow().clone()
    }

    fn apply(self: &Rc<Self>, scan: Scan) {
        *self.templates.borrow_mut() = Rc::from(scan.templates);
        self.watch(scan.folders);
    }

    /// Replaces the monitors with ones on the templates folder and `folders`. The
    /// templates folder is always watched, even before it exists, so creating it is seen.
    fn watch(self: &Rc<Self>, folders: Vec<PathBuf>) {
        let Some(root) = self.dir.as_deref() else {
            return;
        };
        let mut paths = vec![root.to_path_buf()];
        paths.extend(folders.into_iter().filter(|folder| folder != root));
        let monitors: Vec<_> = paths.iter().filter_map(|path| self.monitor(path)).collect();
        for old in self.monitors.replace(monitors) {
            old.cancel();
        }
    }

    fn monitor(self: &Rc<Self>, path: &Path) -> Option<gio::FileMonitor> {
        let monitor = gio::File::for_path(path)
            .monitor_directory(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE)
            .inspect_err(|error| tracing::debug!(?path, %error, "cannot watch templates"))
            .ok()?;
        let catalog = Rc::downgrade(self);
        monitor.connect_changed(move |_, _, _, _| {
            if let Some(catalog) = catalog.upgrade() {
                catalog.schedule_rescan();
            }
        });
        Some(monitor)
    }

    fn schedule_rescan(self: &Rc<Self>) {
        if self.pending.borrow().is_some() {
            return;
        }
        let catalog = Rc::downgrade(self);
        let source = glib::timeout_add_local_once(RESCAN_DELAY, move || {
            if let Some(catalog) = catalog.upgrade() {
                catalog.pending.borrow_mut().take();
                catalog.rescan();
            }
        });
        *self.pending.borrow_mut() = Some(source);
    }

    fn rescan(self: &Rc<Self>) {
        let Some(dir) = self.dir.clone() else {
            return;
        };
        let generation = self.generation.get() + 1;
        self.generation.set(generation);
        let catalog = Rc::downgrade(self);
        glib::MainContext::default().spawn_local(async move {
            let Ok(result) = gio::spawn_blocking(move || scan(&dir)).await else {
                return;
            };
            finish_rescan(&catalog, generation, result);
        });
    }
}

fn finish_rescan(catalog: &Weak<TemplateCatalog>, generation: u64, result: Scan) {
    if let Some(catalog) = catalog.upgrade()
        && catalog.generation.get() == generation
    {
        catalog.apply(result);
    }
}

impl Drop for TemplateCatalog {
    fn drop(&mut self) {
        if let Some(source) = self.pending.get_mut().take() {
            source.remove();
        }
        for monitor in self.monitors.get_mut().drain(..) {
            monitor.cancel();
        }
    }
}

thread_local! {
    static SHARED: OnceCell<Rc<TemplateCatalog>> = const { OnceCell::new() };
}

/// The process's catalog for [`templates_dir`], created lazily (thread-local; call it on
/// the GLib main thread).
pub fn shared() -> Rc<TemplateCatalog> {
    SHARED.with(|cell| {
        cell.get_or_init(|| TemplateCatalog::new(templates_dir()))
            .clone()
    })
}
