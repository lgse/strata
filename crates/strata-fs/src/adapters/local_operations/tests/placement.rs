// SPDX-License-Identifier: MIT

use std::os::unix::fs::MetadataExt;

use rustix::io::Errno;

use super::super::{
    LocalFileIdentity,
    fs_ops::{Entry, fs},
    mount_profile::known_mount,
    placement::{
        Feasibility, PlaceError, Placed, Probed, RenameFailure, Renamed, can_set_aside, links_hold,
        place, probe, rename_in_place, set_aside,
    },
};
use super::fs_quirks::{Op, OverEmptyDirectory, Preset, Racer, Support, hold};
use super::*;
use crate::{
    adapters::volume::{MountCapabilities, mount_capabilities},
    services::{Holder, InodeNumbers},
};

mod case_renames;
mod ladder;
mod placeholders;
mod probe;
mod reserved_names;
mod smb;

fn without_flags(error: Errno) -> Quirks {
    Quirks {
        rename_flags: Support::Rejected(error),
        ..Quirks::default()
    }
}

fn identity(path: &Path) -> LocalFileIdentity {
    LocalFileIdentity::from_stat(&rustix::fs::lstat(path).expect("exists"))
}

fn place_in(
    dir: &Path,
    from: &str,
    to: &str,
    exp: Option<LocalFileIdentity>,
) -> Result<Placed, PlaceError> {
    let p = open_local_parent_directory(dir).expect("parent");
    place(
        fs(),
        Entry::new(&p, OsStr::new(from)),
        Entry::new(&p, OsStr::new(to)),
        exp,
    )
}

fn rename_in(dir: &Path, from: &str, to: &str) -> Result<Renamed, RenameFailure> {
    let p = open_local_parent_directory(dir).expect("parent");
    rename_in_place(
        fs(),
        Entry::new(&p, OsStr::new(from)),
        Entry::new(&p, OsStr::new(to)),
    )
}

fn assert_only(root: &Path, name: &str, orig: LocalFileIdentity) {
    assert_eq!(names(root).expect("ok"), [name]);
    assert_eq!(identity(&root.join(name)), orig);
}

fn ci(q: Quirks) -> Quirks {
    Quirks {
        case_insensitive: true,
        ..q
    }
}

fn make(path: &Path, folder: bool) {
    if folder {
        fs::create_dir(path).expect("ok");
        fs::write(path.join("inside.txt"), b"inside").expect("ok");
    } else {
        fs::write(path, b"data").expect("ok");
    }
}

fn run_place(
    q: Quirks,
    folder: bool,
    to: &str,
    with_id: bool,
) -> (
    tempfile::TempDir,
    FsQuirks,
    LocalFileIdentity,
    Result<Placed, PlaceError>,
) {
    let root = tempfile::tempdir().expect("ok");
    let s = FsQuirks::install(root.path(), q);
    let src = root.path().join("source");
    make(&src, folder);
    let orig = identity(&src);
    let res = place_in(root.path(), "source", to, with_id.then_some(orig));
    (root, s, orig, res)
}

fn links_refused() -> Quirks {
    q_fail(
        Quirks::without_rename_flags(),
        Op::Link,
        "target",
        0,
        Errno::PERM,
    )
}

fn q_fail(mut q: Quirks, op: Op, n: &'static str, sk: usize, e: Errno) -> Quirks {
    q.fail.push((op, n, sk, e));
    q
}

fn q_lost(mut q: Quirks, op: Op, n: &'static str, e: Errno) -> Quirks {
    q.lost_reply.push((op, n, e));
    q
}

fn q_before(mut q: Quirks, op: Op, n: &'static str, sk: usize, r: Racer) -> Quirks {
    q.before.push((op, n, sk, r));
    q
}

fn q_after(mut q: Quirks, op: Op, n: &'static str, sk: usize, r: Racer) -> Quirks {
    q.after.push((op, n, sk, r));
    q
}

fn swap_in_theirs(dir: &Path, target: &'static str) -> Racer {
    let dir = dir.to_path_buf();
    Box::new(move || {
        fs::write(dir.join("theirs"), b"theirs").expect("ok");
        fs::rename(dir.join("theirs"), dir.join(target)).expect("ok");
    })
}
