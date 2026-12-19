// SPDX-License-Identifier: MIT

mod aside;
mod moves;
mod staging;
mod substitution;

use std::os::unix::fs::MetadataExt;

use rustix::{fs::FsWord, io::Errno};

use super::super::{Copying, StageContent, publish_staged_replacement};
use super::fs_quirks::{Births, Exchange, Op, Racer, Support, Trash};
use super::*;
use crate::{adapters::volume::mount_capabilities, services::ReplacedOriginal};

const NFS_SUPER_MAGIC: FsWord = 0x6969;
const FUSE_SUPER_MAGIC: FsWord = 0x6573_5546;
const TMPFS_MAGIC: FsWord = 0x0102_1994;

fn without_trash(fs_type: FsWord, quirks: Quirks) -> Quirks {
    Quirks {
        trash: Trash::Unsupported,
        fs_type: Some(fs_type),
        ..quirks
    }
}

fn with_fail(mut q: Quirks, op: Op, name: &'static str, skip: usize, err: Errno) -> Quirks {
    q.fail.push((op, name, skip, err));
    q
}

fn with_before(mut q: Quirks, op: Op, name: &'static str, skip: usize, r: Racer) -> Quirks {
    q.before.push((op, name, skip, r));
    q
}

fn inode(path: &Path) -> io::Result<u64> {
    Ok(fs::symlink_metadata(path)?.ino())
}

fn replace_cancel(
    src: &Path,
    tgt: &Path,
    mv: bool,
    cancel: gio::Cancellable,
) -> Result<(), glib::Error> {
    glib::MainContext::default().block_on(replace_local(
        gio::File::for_path(src),
        gio::File::for_path(tgt),
        mv,
        cancel,
        None,
    ))
}

fn replace(src: &Path, tgt: &Path, mv: bool) -> Result<(), glib::Error> {
    replace_cancel(src, tgt, mv, gio::Cancellable::new())
}

pub(super) fn guarded_progress(src: &Path) -> Rc<TransferProgressTracker> {
    let location = Location::local(src);
    let mut answers = glib::MainContext::default().block_on(super::super::probes::sources(
        std::slice::from_ref(&location),
        &gio::Cancellable::new(),
    ));
    let source = answers.pop().expect("one answer").expect("capture source");
    TransferProgressTracker::for_request(
        OperationRequestId(1),
        (None, None),
        Rc::new(|_| {}),
        Some(Arc::new(HashMap::from([(location, source.expected)]))),
    )
}

fn replace_reporting(
    src: &Path,
    tgt: &Path,
    mv: bool,
) -> (Result<(), glib::Error>, Vec<ReplacedOriginal>) {
    let rep = RefCell::new(Vec::new());
    let record = |orig, _| rep.borrow_mut().push(orig);
    let f = replace_local_with(
        gio::File::for_path(src),
        gio::File::for_path(tgt),
        mv,
        gio::Cancellable::new(),
        None,
        Copying::default(),
        &record,
    );
    (glib::MainContext::default().block_on(f), rep.into_inner())
}

fn replace_collecting<T: Clone + 'static>(
    src: &Path,
    tgt: &Path,
    mv: bool,
    collect: fn(crate::services::TransferReport) -> Vec<T>,
) -> (Result<(), glib::Error>, Vec<T>) {
    let out = Rc::new(RefCell::new(Vec::new()));
    let rep = out.clone();
    let progress = TransferProgressTracker::new(
        OperationRequestId(1),
        None,
        None,
        Rc::new(move |e| {
            if let OperationEvent::ItemsReported { report, .. } = e {
                rep.borrow_mut().extend(collect(report));
            }
        }),
    );
    let c = Copying {
        progress: Some(progress),
        names: NamePolicy::default(),
        ..Default::default()
    };
    let f = replace_local_with(
        gio::File::for_path(src),
        gio::File::for_path(tgt),
        mv,
        gio::Cancellable::new(),
        None,
        c,
        &|_, _| {},
    );
    (
        glib::MainContext::default().block_on(f),
        out.borrow().clone(),
    )
}

fn originals_folder(folder: &Path) -> io::Result<Option<String>> {
    Ok(names(folder)?
        .into_iter()
        .find(|n| n.starts_with(".strata-originals-")))
}

fn write_item(path: &Path, dir: bool, contents: &[u8]) -> io::Result<()> {
    if dir {
        fs::create_dir(path)?;
        fs::write(path.join("item"), contents)
    } else {
        fs::write(path, contents)
    }
}

fn read_item(path: &Path, dir: bool) -> io::Result<Vec<u8>> {
    fs::read(if dir {
        path.join("item")
    } else {
        path.to_path_buf()
    })
}

fn setup_pair(root: &Path, dir: bool) -> io::Result<(PathBuf, PathBuf)> {
    let (s, t) = (root.join("source"), root.join("target"));
    write_item(&s, dir, b"new")?;
    write_item(&t, dir, b"old")?;
    Ok((s, t))
}

fn cancelling(c: &gio::Cancellable) -> Racer {
    let c = c.clone();
    Box::new(move || c.cancel())
}

fn substitute(path: &Path, kept: &Path) -> Racer {
    let (p, k) = (path.to_path_buf(), kept.to_path_buf());
    Box::new(move || {
        fs::rename(&p, &k).expect("ok");
        fs::write(&p, b"new arrival").expect("ok");
    })
}

fn expect_left(target: &Path, dir: bool, contents: &[u8], listed: &[&str]) {
    assert_eq!(read_item(target, dir).expect("ok"), contents);
    assert_eq!(names(target.parent().expect("ok")).expect("ok"), listed);
}
