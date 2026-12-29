// SPDX-License-Identifier: MIT

use std::{
    os::unix::fs::{FileTypeExt, MetadataExt, symlink},
    sync::atomic::Ordering,
};

use rustix::io::Errno;

use super::copy::{
    assert_files, block_on, dirs, fq_at, fq_pair, gf, make_fifo as fifo, paste_item, paste_req,
    q_after, q_before, q_fail, q_mt, qd, set_mode, write_files,
};
use super::fs_quirks::{self as fq, Call, NameOpens, Op, Racer, Support, hold};
use super::*;
use crate::adapters::volume::{Family, mount_capabilities};
use crate::services::{
    Holder, KeptCause as KC, KeptItem, SpecialKind, TransferConflict as TC, TransferReport,
};

mod copied_sources;
mod hardlinks;
mod local_and_flush;
mod safety_and_ticks;

const MOVES: [TransferConflict; 3] = [
    TransferConflict::FailIfExists,
    TransferConflict::Merge,
    TransferConflict::ReplaceExisting,
];

fn make_fifo(path: &Path) -> io::Result<()> {
    fifo(path, 0o600)
}

fn paste_moves(
    id: u64,
    dest: &Path,
    sources: &[&Path],
    conflict: TransferConflict,
) -> (LoadHandle, Rc<RefCell<Vec<OperationEvent>>>) {
    let events = Rc::new(RefCell::new(Vec::new()));
    let em = events.clone();
    let items = sources.iter().map(|s| paste_item(s, conflict)).collect();
    let op = LocalOperationProvider.paste(
        paste_req(id, dest, items, true),
        Rc::new(move |e| em.borrow_mut().push(e)),
    );
    (op, events)
}

fn run_move(
    dest: &Path,
    src: &Path,
    conflict: TransferConflict,
) -> Rc<RefCell<Vec<OperationEvent>>> {
    let (_op, ev) = paste_moves(95, dest, &[src], conflict);
    pump_until_transfer(&ev);
    ev
}

fn reported(events: &RefCell<Vec<OperationEvent>>) -> TransferReport {
    let mut rep = TransferReport::default();
    for e in events.borrow().iter() {
        if let OperationEvent::ItemsReported { report, .. } = e {
            rep.extend(report.clone());
        }
    }
    rep
}

fn mk_folder() -> io::Result<(tempfile::TempDir, PathBuf)> {
    let root = tempfile::tempdir()?;
    let folder = root.path().join("source/folder");
    fs::create_dir_all(&folder)?;
    Ok((root, folder))
}

fn kept(loc: PathBuf, cause: KC) -> KeptItem {
    KeptItem {
        location: Location::local(loc),
        cause,
    }
}

fn destination_for(
    root: &Path,
    conflict: TransferConflict,
) -> Result<(PathBuf, FsQuirks), Box<dyn Error>> {
    let dst = root.join("destination");
    fs::create_dir_all(&dst)?;
    match conflict {
        TransferConflict::Merge => fs::create_dir(dst.join("folder"))?,
        TransferConflict::ReplaceExisting => {
            fs::create_dir(dst.join("folder"))?;
            fs::write(dst.join("folder/old.txt"), b"old")?;
        }
        _ => {}
    }
    let scope = fq_at(
        &dst,
        Quirks {
            trash: super::fs_quirks::Trash::Unsupported,
            ..Quirks::default()
        },
    );
    Ok((dst, scope))
}

type CrossMove = (PathBuf, TransferReport, Vec<OperationEvent>, Vec<Call>);

fn move_across(folder: &Path, quirks: Quirks) -> Result<CrossMove, Box<dyn Error>> {
    let src_dir = folder.parent().ok_or("no parent")?;
    let dst = src_dir.with_file_name("destination");
    fs::create_dir_all(&dst)?;
    let src_scope = fq_at(src_dir, quirks);
    let _dst = fq_at(&dst, Quirks::default());
    let ev = run_move(&dst, folder, TransferConflict::FailIfExists);
    assert_pasted(&ev, "move_across");
    let rep = reported(&ev);
    let name = folder.file_name().ok_or("no name")?;
    Ok((dst.join(name), rep, ev.take(), src_scope.calls()))
}

fn rewrite(path: &Path, data: &'static [u8]) -> Racer {
    let p = path.to_path_buf();
    Box::new(move || fs::write(&p, data).expect("rewrite"))
}

fn wait_later_ctime(probe: &Path, than: &fs::Metadata) {
    loop {
        fs::write(probe, b"p").expect("ok");
        let s = fs::metadata(probe).expect("ok");
        if (s.ctime(), s.ctime_nsec()) > (than.ctime(), than.ctime_nsec()) {
            break;
        }
    }
    fs::remove_file(probe).expect("ok");
}

fn assert_pasted(events: &RefCell<Vec<OperationEvent>>, ctx: &str) {
    assert!(
        matches!(
            terminal_transfer(&events.borrow()),
            Some(OperationEvent::Pasted { .. })
        ),
        "{ctx}: {:?}",
        events.borrow()
    );
}

fn an_hour_ago() -> Result<u64, Box<dyn Error>> {
    Ok(SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)?
        .as_secs()
        - 3600)
}

fn put_times_back(path: &Path, before: &fs::Metadata) -> rustix::io::Result<()> {
    let t = rustix::fs::Timespec {
        tv_sec: before.mtime(),
        tv_nsec: before.mtime_nsec(),
    };
    rustix::fs::utimensat(
        rustix::fs::CWD,
        path,
        &rustix::fs::Timestamps {
            last_access: t,
            last_modification: t,
        },
        rustix::fs::AtFlags::empty(),
    )
}

fn kept_in_order(mut items: Vec<KeptItem>) -> Vec<KeptItem> {
    items.sort_by_key(|i| i.location.native_path().map(Path::to_path_buf));
    items
}
