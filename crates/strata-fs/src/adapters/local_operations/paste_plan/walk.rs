// SPDX-License-Identifier: MIT

use std::{ops::ControlFlow, os::fd::OwnedFd, sync::Mutex};

use rustix::fs::FileType;

use super::*;
use crate::adapters::local_operations::work_queue::{self, Group, Job, WorkQueue};

/// How many entries one job states.
const BATCH: usize = 32;

/// A native item to size, and whether a folder's contents count too.
pub(super) struct Item {
    pub(super) path: PathBuf,
    pub(super) reads_contents: bool,
}

type Estimates = Vec<Option<TransferEstimate>>;

/// Sizes native items on worker threads, following no symlink. An item that cannot be read in
/// full has no estimate.
pub(super) async fn native_estimates(
    items: Vec<Item>,
    cancellable: &gio::Cancellable,
    max_file_size: Option<u64>,
) -> Result<Estimates, glib::Error> {
    if items.is_empty() {
        return Ok(Vec::new());
    }
    run_cancellable(cancellable, move |cancelled| {
        walk(&items, max_file_size, cancelled)
    })
    .await
    .map_err(|_| SizeJob::panicked())?
}

fn walk(
    items: &[Item],
    max_file_size: Option<u64>,
    cancelled: Arc<AtomicBool>,
) -> Result<Estimates, glib::Error> {
    let walk = Arc::new(Walk {
        max_file_size,
        tallies: items.iter().map(|_| Mutex::default()).collect(),
        reads_contents: items.iter().map(|item| item.reads_contents).collect(),
    });
    let queue = Arc::new(WorkQueue::new(cancelled));
    let mut selected = selected_jobs(&walk, items).into_iter();
    let first = selected.next();
    for job in selected {
        queue.enqueue(job);
    }
    // Most selections fit in one job, which needs no other thread.
    if let Some(first) = first {
        first.run(&queue);
    }
    if queue.has_jobs() {
        let available = thread::available_parallelism()
            .map(usize::from)
            .unwrap_or(1);
        let workers = bounded_local_worker_count(available, false);
        work_queue::run_workers(&queue, workers, None, |work| {
            thread::Builder::new().spawn(work)
        });
    }
    queue.result()?;
    Ok(walk
        .tallies
        .iter()
        .map(|tally| lock(tally).estimate())
        .collect())
}

fn selected_jobs(walk: &Arc<Walk>, items: &[Item]) -> Vec<SizeJob> {
    let mut folders = HashMap::<&Path, Vec<(usize, OsString)>>::new();
    for (index, item) in items.iter().enumerate() {
        match (item.path.parent(), item.path.file_name()) {
            (Some(parent), Some(name)) => folders
                .entry(parent)
                .or_default()
                .push((index, name.to_os_string())),
            _ => walk.fail(index),
        }
    }
    let mut jobs = Vec::new();
    for (parent, entries) in folders {
        for batch in entries.chunks(BATCH) {
            jobs.push(SizeJob::Selected {
                walk: walk.clone(),
                parent: parent.to_path_buf(),
                entries: batch.to_vec(),
            });
        }
    }
    jobs
}

struct Walk {
    max_file_size: Option<u64>,
    tallies: Vec<Mutex<Tally>>,
    reads_contents: Vec<bool>,
}

/// What one selected item adds up to so far.
struct Tally {
    kind: Option<FileType>,
    bytes: Option<u64>,
    files: usize,
    unreadable: bool,
}

impl Default for Tally {
    fn default() -> Self {
        Self {
            kind: None,
            bytes: Some(0),
            files: 0,
            unreadable: false,
        }
    }
}

impl Tally {
    fn add(&mut self, bytes: Option<u64>, files: usize) {
        self.bytes = self
            .bytes
            .and_then(|total| bytes.and_then(|bytes| total.checked_add(bytes)));
        self.files = self.files.saturating_add(files);
    }

    fn estimate(&self) -> Option<TransferEstimate> {
        if self.unreadable {
            return None;
        }
        Some(TransferEstimate {
            bytes: self.bytes,
            files: self.files,
            kind: gio_kind(self.kind?),
            filesystem: None,
        })
    }
}

fn gio_kind(kind: FileType) -> gio::FileType {
    match kind {
        FileType::RegularFile => gio::FileType::Regular,
        FileType::Directory => gio::FileType::Directory,
        FileType::Symlink => gio::FileType::SymbolicLink,
        FileType::Unknown => gio::FileType::Unknown,
        _ => gio::FileType::Special,
    }
}

fn lock(tally: &Mutex<Tally>) -> std::sync::MutexGuard<'_, Tally> {
    tally.lock().unwrap_or_else(|poison| poison.into_inner())
}

impl Walk {
    fn fail(&self, index: usize) {
        lock(&self.tallies[index]).unreadable = true;
    }

    /// An item without an estimate is read on only to find a file too large for the destination.
    fn is_done(&self, index: usize) -> bool {
        self.max_file_size.is_none() && lock(&self.tallies[index]).unreadable
    }
}

type Queue = WorkQueue<SizeJob>;

enum SizeJob {
    Selected {
        walk: Arc<Walk>,
        parent: PathBuf,
        entries: Vec<(usize, OsString)>,
    },
    Folder {
        walk: Arc<Walk>,
        index: usize,
        parent: Arc<OwnedFd>,
        name: OsString,
    },
    Files {
        walk: Arc<Walk>,
        index: usize,
        folder: Arc<OwnedFd>,
        names: Vec<OsString>,
    },
}

impl Job for SizeJob {
    type Error = glib::Error;

    fn run(self, queue: &Queue) {
        match self {
            Self::Selected {
                walk,
                parent,
                entries,
            } => size_selected(&walk, &parent, entries, queue),
            Self::Folder {
                walk,
                index,
                parent,
                name,
            } => {
                if !walk.is_done(index)
                    && list_folder(&walk, index, (&parent, &name), queue).is_none()
                {
                    walk.fail(index);
                }
            }
            Self::Files {
                walk,
                index,
                folder,
                names,
            } => {
                if !walk.is_done(index) {
                    size_files(&walk, index, (&folder, names), queue);
                }
            }
        }
    }

    fn cancelled() -> glib::Error {
        cancelled_local_operation()
    }

    fn panicked() -> glib::Error {
        io_error("Transfer-size worker failed")
    }

    fn not_started(error: io::Error) -> glib::Error {
        io_error(error)
    }

    fn into_completion(self) -> Option<Arc<Group<Self>>> {
        None
    }
}

fn size_selected(walk: &Arc<Walk>, parent: &Path, entries: Vec<(usize, OsString)>, queue: &Queue) {
    let Ok(parent) = open_local_parent_directory(parent).map(Arc::new) else {
        entries.iter().for_each(|(index, _)| walk.fail(*index));
        return;
    };
    for (index, name) in entries {
        if queue.is_stopped() {
            return;
        }
        let Some((kind, bytes)) = sized(walk, (&parent, &name), queue) else {
            walk.fail(index);
            continue;
        };
        let is_folder = kind == FileType::Directory;
        {
            let mut tally = lock(&walk.tallies[index]);
            tally.kind = Some(kind);
            if !is_folder {
                tally.add(Some(bytes), 1);
            }
        }
        if is_folder && walk.reads_contents[index] {
            queue.enqueue(SizeJob::Folder {
                walk: walk.clone(),
                index,
                parent: parent.clone(),
                name,
            });
        }
    }
}

/// Stops the walk at a regular file the destination cannot hold.
fn sized(
    walk: &Walk,
    (folder, name): (&Arc<OwnedFd>, &OsStr),
    queue: &Queue,
) -> Option<(FileType, u64)> {
    let (kind, bytes) = fs().size(Entry::new(&**folder, name)).ok()?;
    if kind == FileType::RegularFile && walk.max_file_size.is_some_and(|limit| bytes > limit) {
        queue.fail(fat32_file_too_large(&name.to_string_lossy()));
    }
    Some((kind, bytes))
}

fn list_folder(
    walk: &Arc<Walk>,
    index: usize,
    (parent, name): (&Arc<OwnedFd>, &OsStr),
    queue: &Queue,
) -> Option<()> {
    let folder = Arc::new(open_local_child_directory(&**parent, name).ok()?);
    fs().list_chunks(folder.as_fd(), &mut |listed| {
        let (folders, files): (Vec<_>, Vec<_>) = listed
            .into_iter()
            .partition(|(_, kind)| *kind == FileType::Directory);
        for (name, _) in folders {
            queue.enqueue(SizeJob::Folder {
                walk: walk.clone(),
                index,
                parent: folder.clone(),
                name,
            });
        }
        for batch in files.chunks(BATCH) {
            queue.enqueue(SizeJob::Files {
                walk: walk.clone(),
                index,
                folder: folder.clone(),
                names: batch.iter().map(|(name, _)| name.clone()).collect(),
            });
        }
        if queue.is_stopped() {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    })
    .ok()
}

fn size_files(
    walk: &Arc<Walk>,
    index: usize,
    (folder, names): (&Arc<OwnedFd>, Vec<OsString>),
    queue: &Queue,
) {
    let mut batch = Tally::default();
    for name in names {
        if queue.is_stopped() {
            return;
        }
        match sized(walk, (folder, &name), queue) {
            None => walk.fail(index),
            Some((FileType::Directory, _)) => queue.enqueue(SizeJob::Folder {
                walk: walk.clone(),
                index,
                parent: folder.clone(),
                name,
            }),
            Some((_, bytes)) => batch.add(Some(bytes), 1),
        }
    }
    lock(&walk.tallies[index]).add(batch.bytes, batch.files);
}
