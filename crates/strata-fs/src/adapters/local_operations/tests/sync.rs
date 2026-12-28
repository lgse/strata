// SPDX-License-Identifier: MIT

use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
};

use rustix::io::Errno;

use super::super::{
    MountFlushHint, SyncDestination, owed::Limits, removable_sync_roots, sync_filesystem,
};
use super::fs_quirks::{Call, Op, Racer, Support, Trash};
use super::*;
use crate::services::{KeptCause, KeptItem};

mod barriers;
mod batches;
mod flush;

type Before = (Op, &'static str, usize, Racer);
type Seen = (Vec<String>, Vec<String>, bool, usize);

fn seen(deleted: &[&str], copied: &[&str], flushing: bool, counted: usize) -> Seen {
    (
        deleted.iter().map(|s| (*s).into()).collect(),
        copied.iter().map(|s| (*s).into()).collect(),
        flushing,
        counted,
    )
}

fn make_dirs(root: &Path) -> io::Result<(PathBuf, PathBuf)> {
    let (s, d) = (root.join("s"), root.join("d"));
    fs::create_dir(&s)?;
    fs::create_dir(&d)?;
    Ok((s, d))
}

#[derive(Default)]
struct Barriers {
    seen: Arc<std::sync::Mutex<Vec<Seen>>>,
    flushing: Arc<AtomicBool>,
    counted: Arc<AtomicUsize>,
}

impl Barriers {
    fn racers(&self, src: &Path, dst: &Path, names: &[String]) -> Vec<Before> {
        (0..names.len())
            .map(|_| {
                let (seen, fl, cnt) = (
                    self.seen.clone(),
                    self.flushing.clone(),
                    self.counted.clone(),
                );
                let (src, dst, ns) = (src.to_path_buf(), dst.to_path_buf(), names.to_vec());
                (
                    Op::SyncFs,
                    "*",
                    0,
                    Box::new(move || {
                        let del = ns
                            .iter()
                            .filter(|n| !src.join(n).exists())
                            .cloned()
                            .collect();
                        let cop = ns
                            .iter()
                            .filter(|n| dst.join(n).exists())
                            .cloned()
                            .collect();
                        seen.lock().expect("ok").push((
                            del,
                            cop,
                            fl.load(Ordering::SeqCst),
                            cnt.load(Ordering::SeqCst),
                        ));
                    }) as Racer,
                )
            })
            .collect()
    }
    fn seen(&self) -> Vec<Seen> {
        std::mem::take(&mut *self.seen.lock().expect("ok"))
    }
}

fn paste_moves(
    id: u64,
    dest: &Path,
    sources: &[PathBuf],
    cancel_at: Option<usize>,
    b: &Barriers,
) -> (Vec<OperationEvent>, Vec<Location>) {
    let (ev, early, handle) = (
        Rc::new(RefCell::new(Vec::new())),
        Rc::new(RefCell::new(Vec::new())),
        Rc::new(RefCell::new(None)),
    );
    let (em, re, slot, fl, cnt) = (
        ev.clone(),
        early.clone(),
        handle.clone(),
        b.flushing.clone(),
        b.counted.clone(),
    );
    let items = sources
        .iter()
        .map(|s| item(s, TransferConflict::FailIfExists))
        .collect();
    let op = LocalOperationProvider.paste(
        request(id, dest, items, true),
        Rc::new(move |e| {
            match &e {
                OperationEvent::FlushingToDevice { .. } => fl.store(true, Ordering::SeqCst),
                OperationEvent::ItemMoved { from, .. }
                    if from.native_path().is_some_and(Path::exists) =>
                {
                    re.borrow_mut().push(from.clone())
                }
                OperationEvent::TransferProgress {
                    completed_items, ..
                } => {
                    cnt.store(*completed_items, Ordering::SeqCst);
                    if Some(*completed_items) == cancel_at {
                        slot.borrow_mut().take();
                    }
                }
                _ => {}
            }
            em.borrow_mut().push(e);
        }),
    );
    *handle.borrow_mut() = Some(op);
    pump_until_transfer(&ev);
    (ev.take(), early.take())
}

fn item(source: &Path, conflict: TransferConflict) -> PasteItem {
    PasteItem {
        source: Location::local(source),
        conflict,
        target_name: None,
    }
}

fn request(id: u64, dest: &Path, items: Vec<PasteItem>, move_sources: bool) -> PasteRequest {
    PasteRequest {
        id: OperationRequestId(id),
        destination: Location::local(dest),
        items,
        move_sources,
        link_sources: false,
    }
}

fn paste_pumped(req: PasteRequest) -> (LoadHandle, Vec<OperationEvent>) {
    let ev = Rc::new(RefCell::new(Vec::new()));
    let em = ev.clone();
    let op = LocalOperationProvider.paste(req, Rc::new(move |e| em.borrow_mut().push(e)));
    pump_until_transfer(&ev);
    (op, ev.take())
}

fn assert_pasted(ev: &[OperationEvent], row: &str) {
    assert!(
        matches!(terminal_transfer(ev), Some(OperationEvent::Pasted { .. })),
        "{row}: {ev:?}"
    );
}

fn kept_items(ev: &[OperationEvent]) -> Vec<KeptItem> {
    ev.iter()
        .filter_map(|e| match e {
            OperationEvent::ItemsReported { report, .. } => Some(report.kept.clone()),
            _ => None,
        })
        .flatten()
        .collect()
}

fn calls_at_first_unlink(
    sources: &Path,
    read: impl Fn() -> Vec<Call> + Send + Sync + 'static,
) -> (FsQuirks, Arc<std::sync::Mutex<Option<Vec<Call>>>>) {
    let rec = Arc::new(std::sync::Mutex::new(None));
    let r = rec.clone();
    let q = FsQuirks::install(
        sources,
        Quirks {
            before: vec![(
                Op::Unlink,
                "*",
                0,
                Box::new(move || *r.lock().expect("ok") = Some(read())),
            )],
            ..Quirks::default()
        },
    );
    (q, rec)
}

pub(super) struct LimitsGuard;
impl LimitsGuard {
    pub(super) fn set(l: Limits) -> Self {
        super::super::owed::set_batch_limits_for_test(Some(l));
        Self
    }
}
impl Drop for LimitsGuard {
    fn drop(&mut self) {
        super::super::owed::set_batch_limits_for_test(None);
    }
}

const NO_LIMITS: Limits = Limits {
    items: usize::MAX,
    bytes: u64::MAX,
    age: Duration::MAX,
};

#[test]
fn removable_copy_roots_are_synced_once_and_local_sync_succeeds() {
    let h = |r: &str, rem| MountFlushHint {
        root: PathBuf::from(r),
        removable: rem,
    };
    let hints = [h("/media/usb", true), h("/home", false), h("/", false)];
    assert_eq!(
        removable_sync_roots(
            &[
                SyncDestination::Local(Path::new("/media/usb/a.jpg")),
                SyncDestination::Local(Path::new("/media/usb/nested/b.jpg"))
            ],
            &hints
        ),
        [PathBuf::from("/media/usb")]
    );
    assert!(
        removable_sync_roots(
            &[
                SyncDestination::Local(Path::new("/home/u/a.jpg")),
                SyncDestination::NonLocal
            ],
            &hints
        )
        .is_empty()
    );
    assert!(
        removable_sync_roots(
            &[SyncDestination::Local(Path::new("/var/tmp/f"))],
            &[h("/media/usb", true)]
        )
        .is_empty()
    );
    sync_filesystem(tempfile::tempdir().expect("ok").path()).expect("syncfs");
}
