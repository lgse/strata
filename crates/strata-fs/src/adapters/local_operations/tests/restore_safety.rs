// SPDX-License-Identifier: MIT

mod cancellation;
mod copies;
mod placement;
mod trash_entries;

use super::super::move_restore_path;
use super::fs_quirks::{Op, OverEmptyDirectory, Racer, Support};
use super::*;
use crate::services::{KeptCause, KeptItem, SpecialKind, TransferReport};
use rustix::io::Errno;
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt, symlink};

fn restore_path(src: &Path, dst: &Path, allowed: &Path) -> Result<TransferReport, glib::Error> {
    let f = move_restore_path(
        src.to_path_buf(),
        dst.to_path_buf(),
        allowed.to_path_buf(),
        Arc::default(),
        gio::Cancellable::new(),
    );
    glib::MainContext::default().block_on(f).map(|(r, _)| r)
}

fn with_before(mut q: Quirks, op: Op, name: &'static str, r: Racer) -> Quirks {
    q.before.push((op, name, 0, r));
    q
}

fn with_fail(mut q: Quirks, op: Op, name: &'static str, err: Errno) -> Quirks {
    q.fail.push((op, name, 0, err));
    q
}

struct RestoreFixture {
    root: tempfile::TempDir,
    source: PathBuf,
    destination: PathBuf,
}

impl RestoreFixture {
    fn new(dir: bool) -> io::Result<Self> {
        let root = tempfile::tempdir()?;
        let (source, destination) = (root.path().join("source"), root.path().join("destination"));
        if dir {
            fs::create_dir(&source)?;
            fs::write(source.join("contents"), b"original")?;
        } else {
            fs::write(&source, b"original")?;
        }
        Ok(Self {
            root,
            source,
            destination,
        })
    }
    fn restore(&self) -> Result<TransferReport, glib::Error> {
        restore_path(&self.source, &self.destination, self.root.path())
    }
    fn restore_cancel(&self, cancel: gio::Cancellable) -> Result<(), glib::Error> {
        let f = move_restore_path(
            self.source.clone(),
            self.destination.clone(),
            self.root.path().to_path_buf(),
            Arc::default(),
            cancel,
        );
        glib::MainContext::default().block_on(f).map(drop)
    }
}

fn writes(path: &Path, data: &'static [u8]) -> Racer {
    let p = path.to_path_buf();
    Box::new(move || fs::write(&p, data).expect("write"))
}

fn replaces_source(source: &Path, retained: &Path) -> Racer {
    let (s, r) = (source.to_path_buf(), retained.to_path_buf());
    Box::new(move || {
        fs::rename(&s, &r).expect("retain");
        fs::write(&s, b"replacement").expect("replace");
    })
}

struct VolumeTrash(PathBuf);

impl VolumeTrash {
    fn create(root: &Path) -> io::Result<Self> {
        Self::at(root.join(format!(".Trash-{}", rustix::process::getuid().as_raw())))
    }
    fn at(trash: PathBuf) -> io::Result<Self> {
        fs::create_dir_all(trash.join("files"))?;
        fs::create_dir_all(trash.join("info"))?;
        Ok(Self(trash))
    }
    fn file(&self, n: &str) -> PathBuf {
        self.0.join("files").join(n)
    }
    fn info(&self, n: &str) -> PathBuf {
        self.0.join("info").join(format!("{n}.trashinfo"))
    }
    fn add_info(&self, n: &str, orig: &str) -> io::Result<()> {
        self.add_info_at(n, orig, "2026-01-01T00:00:00")
    }
    fn add_info_at(&self, n: &str, orig: &str, deletion_date: &str) -> io::Result<()> {
        fs::write(
            self.info(n),
            format!("[Trash Info]\nPath={orig}\nDeletionDate={deletion_date}\n"),
        )
    }
}

fn trashed(s: &Path, d: &Path, dir: bool) -> RestoreTrashItem {
    RestoreTrashItem {
        entry: if dir {
            directory_entry(s)
        } else {
            file_entry(s)
        },
        destination: d.to_path_buf(),
    }
}

type Recorded = Rc<RefCell<Vec<OperationEvent>>>;

fn recording() -> (Recorded, Rc<dyn Fn(OperationEvent)>) {
    let ev = Rc::new(RefCell::new(Vec::new()));
    let em = ev.clone();
    (ev, Rc::new(move |e| em.borrow_mut().push(e)))
}

fn restore_entries(id: u64, items: Vec<RestoreTrashItem>) -> Vec<OperationEvent> {
    let (ev, emit) = recording();
    let req = RestoreRequest {
        id: OperationRequestId(id),
        source: RestoreSource::TrashEntries(items),
    };
    let _op = LocalOperationProvider.restore(req, emit);
    wait_for_restore(&ev);
    ev.take()
}

fn cancelled_outcome(events: &[OperationEvent]) -> (Vec<Location>, Vec<Location>, Vec<Location>) {
    let Some(OperationEvent::Cancelled { result, .. }) = events.last() else {
        panic!("{events:?}");
    };
    (
        result.completed.clone(),
        result.failed.clone(),
        result.not_attempted.clone(),
    )
}
