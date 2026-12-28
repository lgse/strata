// SPDX-License-Identifier: MIT

use std::os::unix::fs::{PermissionsExt, symlink};

use rustix::io::Errno;

use super::super::{
    StageContent, StagedSibling,
    copy_engine::{Destination, Options, copy_local},
    publish_staged_without_replace,
};
use super::fs_quirks::{Op, Support};
use super::*;
use crate::adapters::volume::learn_mount_capability;

mod names_and_links;
mod recursive_and_staged;

pub(super) fn dirs() -> io::Result<(tempfile::TempDir, PathBuf, PathBuf)> {
    let root = tempfile::tempdir()?;
    let (src, dst) = (root.path().join("source"), root.path().join("destination"));
    fs::create_dir(&src)?;
    fs::create_dir(&dst)?;
    Ok((root, src, dst))
}

pub(super) fn write_files(root: &Path, files: &[(&str, &str)]) -> io::Result<()> {
    for (p, data) in files {
        let p = root.join(p);
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(p, data)?;
    }
    Ok(())
}

pub(super) fn qd() -> Quirks {
    Quirks::default()
}

pub(super) fn fq_at(p: &Path, q: Quirks) -> FsQuirks {
    FsQuirks::install(p, q)
}

pub(super) fn fq_pair(s: &Path, sq: Quirks, d: &Path, dq: Quirks) -> (FsQuirks, FsQuirks) {
    (FsQuirks::install(s, sq), FsQuirks::install(d, dq))
}

pub(super) fn gf(p: impl AsRef<Path>) -> gio::File {
    gio::File::for_path(p)
}

pub(super) fn block_on<F: Future>(f: F) -> F::Output {
    glib::MainContext::default().block_on(f)
}

pub(super) fn q_before(
    mut q: Quirks,
    op: Op,
    pat: &'static str,
    at: usize,
    f: impl FnMut() + Send + 'static,
) -> Quirks {
    q.before.push((op, pat, at, Box::new(f)));
    q
}

pub(super) fn q_after(
    mut q: Quirks,
    op: Op,
    pat: &'static str,
    at: usize,
    f: impl FnMut() + Send + 'static,
) -> Quirks {
    q.after.push((op, pat, at, Box::new(f)));
    q
}

pub(super) fn q_fail(mut q: Quirks, op: Op, pat: &'static str, at: usize, e: Errno) -> Quirks {
    q.fail.push((op, pat, at, e));
    q
}

pub(super) fn q_mt(fs: &'static str, opts: &'static str) -> Quirks {
    Quirks {
        mount_type: Some((fs, opts)),
        ..Quirks::default()
    }
}

pub(super) fn copy_new(src: &Path, dst: &Path) -> Result<(), glib::Error> {
    copy_new_with(src, dst, gio::Cancellable::new())
}

pub(super) fn copy_new_with(
    src: &Path,
    dst: &Path,
    c: gio::Cancellable,
) -> Result<(), glib::Error> {
    block_on(copy_new_recursively(gf(src), gf(dst), c))
}

pub(super) fn copy_rec(src: &Path, dst: &Path, merge: bool) -> Result<(), glib::Error> {
    copy_rec_with(src, dst, merge, gio::Cancellable::new())
}

pub(super) fn copy_rec_with(
    src: &Path,
    dst: &Path,
    merge: bool,
    c: gio::Cancellable,
) -> Result<(), glib::Error> {
    block_on(copy_recursively(gf(src), gf(dst), merge, c))
}

pub(super) fn make_fifo(path: &Path, mode: u32) -> io::Result<()> {
    rustix::fs::mknodat(
        rustix::fs::CWD,
        path,
        rustix::fs::FileType::Fifo,
        rustix::fs::Mode::from_raw_mode(mode),
        0,
    )?;
    Ok(())
}

pub(super) fn set_mode(path: &Path, mode: u32) -> io::Result<()> {
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
}

pub(super) fn learn_in_place(scope: &FsQuirks) {
    learn_mount_capability(scope.key(), |cap| {
        cap.no_replace = Some(false);
        cap.hard_links = Some(true);
        cap.rename_over_empty_directory = Some(false);
    });
}

pub(super) fn paste_item(src: impl AsRef<Path>, conflict: TransferConflict) -> PasteItem {
    PasteItem {
        source: Location::local(src.as_ref()),
        conflict,
        target_name: None,
    }
}

pub(super) fn paste_req(id: u64, dst: &Path, items: Vec<PasteItem>, moving: bool) -> PasteRequest {
    PasteRequest {
        id: OperationRequestId(id),
        destination: Location::local(dst),
        items,
        move_sources: moving,
        link_sources: false,
    }
}

pub(super) fn paste_into(dst: &Path, items: &[PathBuf]) -> Vec<OperationEvent> {
    run_paste(paste_req(
        1590,
        dst,
        items
            .iter()
            .map(|s| paste_item(s, TransferConflict::FailIfExists))
            .collect(),
        false,
    ))
}

pub(super) fn assert_files<C: AsRef<[u8]>>(
    root: &Path,
    files: &[(&str, C)],
    ctx: &str,
) -> io::Result<()> {
    for (p, data) in files {
        assert_eq!(fs::read(root.join(p))?, data.as_ref(), "{ctx}: {p}");
    }
    Ok(())
}

fn stage(root: &Path, dir: bool) -> Result<StagedSibling, Box<dyn Error>> {
    if dir {
        staged(root, StageContent::Directory)
    } else {
        file_stage(root)
    }
}

fn only_entry(dir: &Path, prefix: &str) -> PathBuf {
    fs::read_dir(dir)
        .expect("ok")
        .filter_map(Result::ok)
        .map(|e| e.path())
        .find(|p| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with(prefix))
        })
        .expect("stage entry")
}

#[test]
fn gvfs_bridge_backends_isolate_naming_rules_and_learned_refusals() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let gvfs = || q_mt("fuse.gvfsd-fuse", "rw,user_id=1000,group_id=1000");
    // 1. Moving within one backend keeps names; copying between backends fixes them.
    let root = tempfile::tempdir()?;
    let bridge = root.path().join("bridge");
    let (srv, phone) = (
        bridge.join("sftp:host=example.org"),
        bridge.join("mtp:host=Google_Pixel_8"),
    );
    for d in [
        srv.join("dir"),
        phone.join("Music"),
        phone.join("Ringtones"),
    ] {
        fs::create_dir_all(d)?;
    }
    for n in ["dir/a:b", "c:d"] {
        fs::write(srv.join(n), n)?;
    }
    fs::write(phone.join("Music/con.mp3"), b"song")?;
    let _b = fq_at(&bridge, gvfs());
    paste_into(&phone, &[srv.join("dir"), srv.join("c:d")]);
    run_paste(paste_req(
        1590,
        &phone.join("Ringtones"),
        vec![paste_item(
            phone.join("Music/con.mp3"),
            TransferConflict::FailIfExists,
        )],
        true,
    ));
    assert!(
        names(&phone)? == ["Music", "Ringtones", "c_d", "dir"]
            && names(&phone.join("dir"))? == ["a_b"]
            && names(&phone.join("Ringtones"))? == ["con.mp3"]
    );

    // 2. Refusals learned on one GVfs backend do not leak to another.
    let (_r, src, bridge) = dirs()?;
    let (refusing, other) = (
        bridge.join("sftp:host=windows.example.org"),
        bridge.join("sftp:host=linux.example.org"),
    );
    for d in [
        src.join("one"),
        src.join("two"),
        src.join("links"),
        refusing.clone(),
        other.clone(),
    ] {
        fs::create_dir_all(d)?;
    }
    for n in ["one/a:b", "two/c:d", "links/target"] {
        fs::write(src.join(n), n)?;
    }
    std::os::unix::fs::symlink("target", src.join("links/link"))?;
    let mut q = q_fail(gvfs(), Op::Symlink, "link", 0, Errno::NOSYS);
    q.invalid_name = Some(|n| (n == "a:b").then_some(Errno::INVAL));
    let scope = fq_at(&bridge, q);
    paste_into(&refusing, &[src.join("one"), src.join("links")]);
    paste_into(&refusing, &[src.join("two")]);
    scope.clear_calls();
    paste_into(&other, &[src.join("two"), src.join("links")]);
    assert!(
        names(&refusing.join("one"))? == ["a_b"]
            && names(&refusing.join("links"))? == ["target"]
            && names(&refusing.join("two"))? == ["c_d"]
    );
    assert!(
        names(&other.join("two"))? == ["c:d"]
            && names(&other.join("links"))? == ["link", "target"]
            && scope.count(Op::Symlink) == 1
    );
    Ok(())
}
