// SPDX-License-Identifier: MIT

//! Document templates added in Settings, stored as copies for the "New Document" menu.

use std::{
    cell::{Cell, OnceCell, RefCell},
    cmp::Ordering,
    fs, io,
    path::{Path, PathBuf},
    rc::{Rc, Weak},
    sync::atomic::{AtomicU64, Ordering as AtomicOrdering},
    time::Duration,
};

use gio::prelude::*;
use strata_fs::app::compare_display_names;

#[cfg(test)]
mod tests;

/// Monitor events closer together than this cause one rescan.
const RESCAN_DELAY: Duration = Duration::from_millis(200);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Template {
    /// The stored copy.
    pub path: PathBuf,
    /// Its file name, which is the template's name.
    pub label: String,
}

/// Why a file could not become a template.
#[derive(Debug)]
pub enum AddError {
    /// The path is missing, or is not a regular file.
    NotAFile,
    /// Reading the file or writing its copy failed.
    Io(io::Error),
}

/// Where Strata keeps its copies of the templates (`~/.local/share/strata/templates`).
pub fn templates_dir() -> PathBuf {
    glib::user_data_dir().join("strata/templates")
}

/// Lists the templates stored in `dir`, sorted by name (empty when there are none).
pub fn discover(dir: &Path) -> Vec<Template> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut templates: Vec<_> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| template(entry.path()))
        .collect();
    templates.sort_by(compare_templates);
    templates
}

fn template(path: PathBuf) -> Option<Template> {
    let label = path.file_name()?.to_string_lossy().into_owned();
    // Partial copies are written under a hidden name, then renamed into place.
    if label.starts_with('.') || !fs::metadata(&path).ok()?.is_file() {
        return None;
    }
    Some(Template { path, label })
}

/// By the name before the extension first, so `Report (1).docx` follows `Report.docx`.
fn compare_templates(left: &Template, right: &Template) -> Ordering {
    let stem = |template: &Template| {
        template
            .path
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    compare_display_names(&stem(left), &stem(right))
        .then_with(|| compare_display_names(&left.label, &right.label))
        .then_with(|| left.label.cmp(&right.label))
}

/// Copies `source` into `dir` under its own file name, numbered `name (n).ext` when that
/// name is taken, and returns the copy's path. Blocking: call it off the main thread.
pub fn add_template(dir: &Path, source: &Path) -> Result<PathBuf, AddError> {
    let name = source.file_name().ok_or(AddError::NotAFile)?;
    if !fs::metadata(source).is_ok_and(|metadata| metadata.is_file()) {
        return Err(AddError::NotAFile);
    }
    fs::create_dir_all(dir).map_err(AddError::Io)?;
    static STAGED: AtomicU64 = AtomicU64::new(0);
    let serial = STAGED.fetch_add(1, AtomicOrdering::Relaxed);
    let staged = dir.join(format!(".adding-{}-{serial}", std::process::id()));
    let copied = fs::copy(source, &staged)
        .map_err(AddError::Io)
        .and_then(|_| place(dir, Path::new(name), &staged));
    if copied.is_err() {
        let _ = fs::remove_file(&staged);
    }
    copied
}

/// Moves the staged copy to the first free name, never replacing a stored template.
fn place(dir: &Path, name: &Path, staged: &Path) -> Result<PathBuf, AddError> {
    for number in 0u32.. {
        let target = dir.join(numbered(name, number));
        match fs::hard_link(staged, &target) {
            Ok(()) => {
                fs::remove_file(staged).map_err(AddError::Io)?;
                return Ok(target);
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(AddError::Io(error)),
        }
    }
    unreachable!("a free template name exists below u32::MAX")
}

fn numbered(name: &Path, number: u32) -> PathBuf {
    if number == 0 {
        return name.to_path_buf();
    }
    let stem = name
        .file_stem()
        .unwrap_or(name.as_os_str())
        .to_string_lossy();
    match name.extension() {
        Some(extension) => format!("{stem} ({number}).{}", extension.to_string_lossy()),
        None => format!("{stem} ({number})"),
    }
    .into()
}

/// Deletes a stored template; refuses anything outside `dir`.
pub fn remove_template(dir: &Path, template: &Path) -> io::Result<()> {
    if template.parent() != Some(dir) {
        return Err(io::Error::from(io::ErrorKind::InvalidInput));
    }
    fs::remove_file(template)
}

/// Keeps the stored templates current while the app runs, in every window.
pub struct TemplateCatalog {
    dir: Option<PathBuf>,
    templates: RefCell<Rc<[Template]>>,
    monitor: RefCell<Option<gio::FileMonitor>>,
    pending: RefCell<Option<glib::SourceId>>,
    /// Bumped whenever a rescan starts; a finished scan with an older number is stale.
    generation: Cell<u64>,
    listeners: RefCell<Vec<Listener>>,
}

type Listener = Box<dyn Fn() -> glib::ControlFlow>;

impl TemplateCatalog {
    /// Lists `dir` once synchronously, then watches it with a GIO monitor (even before it
    /// exists) and rescans after changes.
    pub fn new(dir: Option<PathBuf>) -> Rc<Self> {
        let initial = dir.as_deref().map(discover).unwrap_or_default();
        let catalog = Rc::new(Self {
            dir,
            templates: RefCell::new(Rc::from(initial)),
            monitor: RefCell::new(None),
            pending: RefCell::new(None),
            generation: Cell::new(0),
            listeners: RefCell::new(Vec::new()),
        });
        catalog.watch();
        catalog
    }

    /// The latest scan.
    pub fn templates(&self) -> Rc<[Template]> {
        self.templates.borrow().clone()
    }

    /// The folder the templates are stored in, when there is one.
    pub fn dir(&self) -> Option<&Path> {
        self.dir.as_deref()
    }

    /// Calls `listener` on the main thread after each rescan that changes the list, until it
    /// returns [`glib::ControlFlow::Break`].
    pub fn connect_changed(&self, listener: impl Fn() -> glib::ControlFlow + 'static) {
        self.listeners.borrow_mut().push(Box::new(listener));
    }

    /// Rescans now, for a change this process just made, without waiting for the monitor.
    pub fn refresh(self: &Rc<Self>) {
        self.rescan();
    }

    fn notify(&self) {
        let listeners = self.listeners.take();
        let mut kept: Vec<_> = listeners
            .into_iter()
            .filter(|listener| listener().is_continue())
            .collect();
        let mut current = self.listeners.borrow_mut();
        kept.append(&mut current);
        *current = kept;
    }

    fn watch(self: &Rc<Self>) {
        let Some(dir) = self.dir.as_deref() else {
            return;
        };
        let monitor = gio::File::for_path(dir)
            .monitor_directory(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE)
            .inspect_err(|error| tracing::debug!(?dir, %error, "cannot watch templates"))
            .ok();
        if let Some(monitor) = &monitor {
            let catalog = Rc::downgrade(self);
            monitor.connect_changed(move |_, _, _, _| {
                if let Some(catalog) = catalog.upgrade() {
                    catalog.schedule_rescan();
                }
            });
        }
        *self.monitor.borrow_mut() = monitor;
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
            let Ok(result) = gio::spawn_blocking(move || discover(&dir)).await else {
                return;
            };
            finish_rescan(&catalog, generation, result);
        });
    }
}

fn finish_rescan(catalog: &Weak<TemplateCatalog>, generation: u64, result: Vec<Template>) {
    let Some(catalog) = catalog.upgrade() else {
        return;
    };
    if catalog.generation.get() != generation || **catalog.templates.borrow() == *result {
        return;
    }
    *catalog.templates.borrow_mut() = Rc::from(result);
    catalog.notify();
}

impl Drop for TemplateCatalog {
    fn drop(&mut self) {
        if let Some(source) = self.pending.get_mut().take() {
            source.remove();
        }
        if let Some(monitor) = self.monitor.get_mut().take() {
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
        cell.get_or_init(|| TemplateCatalog::new(Some(templates_dir())))
            .clone()
    })
}
