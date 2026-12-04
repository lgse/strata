// SPDX-License-Identifier: MIT

use std::os::unix::fs::MetadataExt;
use std::sync::atomic::Ordering;

use rustix::io::Errno;

use super::super::copy_engine::{Destination, Options};
use super::copy::{
    copy_new as copy, copy_new_with, copy_rec_with, dirs, fq_at, learn_in_place, make_fifo,
    q_after, q_before, q_fail, q_mt, qd, set_mode,
};
use super::fs_quirks::{Op, OverEmptyDirectory, Racer, evict, hold};
use super::*;
use crate::{adapters::volume::learn_mount_capability, model::hidden_names::foreign_leftover};

struct Mounts {
    _root: tempfile::TempDir,
    sources: PathBuf,
    destination: PathBuf,
    source_scope: FsQuirks,
    destination_scope: FsQuirks,
}

fn mounts(destination: Quirks) -> Result<Mounts, Box<dyn Error>> {
    mounts_both(qd(), destination)
}

fn mounts_both(src: Quirks, dst: Quirks) -> Result<Mounts, Box<dyn Error>> {
    let (root, sources, target) = dirs()?;
    Ok(Mounts {
        source_scope: fq_at(&sources, src),
        destination_scope: fq_at(&target, dst),
        _root: root,
        sources,
        destination: target,
    })
}

fn copy_with(
    source: &Path,
    target: &Path,
    merge: bool,
    c: gio::Cancellable,
) -> Result<(), glib::Error> {
    if merge {
        copy_rec_with(source, target, true, c)
    } else {
        copy_new_with(source, target, c)
    }
}

fn unlock(root: &Path) -> io::Result<()> {
    if !fs::symlink_metadata(root)?.is_dir() {
        return Ok(());
    }
    set_mode(root, 0o755)?;
    for entry in fs::read_dir(root)? {
        unlock(&entry?.path())?;
    }
    Ok(())
}

fn first_entry(dir: &Path) -> PathBuf {
    fs::read_dir(dir)
        .expect("ok")
        .next()
        .expect("ok")
        .expect("ok")
        .path()
}

const DESCRIPTOR_LIMIT: &str = "STRATA_TEST_DESCRIPTOR_LIMIT";

#[test]
fn copying_many_read_only_folders_needs_no_descriptor_per_folder() -> Result<(), Box<dyn Error>> {
    let inner = "adapters::local_operations::tests::folder_copy::read_only_folders_under_a_descriptor_limit";
    let out = std::process::Command::new(std::env::current_exe()?)
        .args([inner, "--exact", "--ignored", "--test-threads=1"])
        .env(DESCRIPTOR_LIMIT, "256")
        .output()?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success() && stdout.contains("1 passed"),
        "{stdout}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(())
}

#[test]
#[ignore = "run by copying_many_read_only_folders_needs_no_descriptor_per_folder"]
fn read_only_folders_under_a_descriptor_limit() -> Result<(), Box<dyn Error>> {
    let Some(limit) = std::env::var(DESCRIPTOR_LIMIT)
        .ok()
        .and_then(|v| v.parse().ok())
    else {
        return Ok(());
    };
    let _serial = serial()?;
    let root = tempfile::tempdir()?;
    let (src, target) = (root.path().join("source"), root.path().join("target"));
    for g in 0..40 {
        for f in 0..50 {
            fs::create_dir_all(src.join(format!("{g}/{f}")))?;
        }
    }
    for g in 0..40 {
        for f in 0..50 {
            set_mode(&src.join(format!("{g}/{f}")), 0o555)?;
        }
        set_mode(&src.join(g.to_string()), 0o555)?;
    }
    rustix::process::setrlimit(
        rustix::process::Resource::Nofile,
        rustix::process::Rlimit {
            current: Some(limit),
            maximum: Some(limit),
        },
    )?;
    let copied = copy(&src, &target);
    let modes: io::Result<HashSet<_>> = (0..40)
        .flat_map(|g| (0..50).map(move |f| format!("{g}/{f}")))
        .chain((0..40).map(|g| g.to_string()))
        .map(|rel| Ok(fs::symlink_metadata(target.join(rel))?.mode() & 0o7777))
        .collect();
    unlock(&src)?;
    if target.exists() {
        unlock(&target)?;
    }
    copied?;
    assert_eq!(modes?, HashSet::from([0o555]));
    Ok(())
}

#[test]
fn folder_permissions_times_xattrs_and_setgid_inheritance() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    // 1. Folder permissions, atime/mtime, and xattrs survive copy.
    let root = tempfile::tempdir()?;
    let (src, target) = (root.path().join("source"), root.path().join("target"));
    fs::create_dir_all(src.join("private"))?;
    fs::write(src.join("private/file.txt"), b"contents")?;
    let folders = [
        ("private", 0o700, 1_000_000_000),
        ("", 0o750, 1_100_000_000),
    ];
    for (rel, mode, sec) in folders {
        let p = src.join(rel);
        rustix::fs::setxattr(
            &p,
            "user.strata-test",
            rel.as_bytes(),
            rustix::fs::XattrFlags::empty(),
        )?;
        set_mode(&p, mode)?;
        let ts = rustix::fs::Timestamps {
            last_access: rustix::fs::Timespec {
                tv_sec: sec - 1_000,
                tv_nsec: 0,
            },
            last_modification: rustix::fs::Timespec {
                tv_sec: sec,
                tv_nsec: 0,
            },
        };
        rustix::fs::utimensat(rustix::fs::CWD, &p, &ts, rustix::fs::AtFlags::empty())?;
    }
    copy(&src, &target)?;
    for (rel, mode, sec) in folders {
        let p = target.join(rel);
        let meta = fs::symlink_metadata(&p)?;
        let mut buf = [0u8; 32];
        let n = rustix::fs::getxattr(&p, "user.strata-test", &mut buf)?;
        assert!(
            (meta.mode() & 0o7777, meta.mtime(), meta.atime()) == (mode, sec, sec - 1_000)
                && &buf[..n] == rel.as_bytes()
        );
    }
    assert_eq!(fs::read(target.join("private/file.txt"))?, b"contents");

    // 2. Copying into a setgid folder preserves setgid & destination group without chown.
    let m = mounts_both(
        Quirks {
            foreign_group: true,
            ..qd()
        },
        qd(),
    )?;
    fs::create_dir_all(m.sources.join("project/sub"))?;
    fs::write(m.sources.join("project/file.txt"), b"contents")?;
    set_mode(&m.sources.join("project/file.txt"), 0o644)?;
    set_mode(&m.sources.join("project/sub"), 0o750)?;
    set_mode(&m.sources.join("project"), 0o755)?;
    set_mode(&m.destination, 0o2775)?;
    copy(&m.sources.join("project"), &m.destination.join("project"))?;
    let gid = fs::metadata(&m.destination)?.gid();
    for (rel, exp) in [
        ("project", 0o2755),
        ("project/sub", 0o2750),
        ("project/file.txt", 0o644),
    ] {
        let meta = fs::symlink_metadata(m.destination.join(rel))?;
        assert!((meta.mode() & 0o7777, meta.gid()) == (exp, gid));
    }
    assert_eq!(m.destination_scope.count(Op::ChownFd), 0);
    Ok(())
}

#[test]
fn claiming_lost_replies_evictions_and_pipe_swap_protection() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    // 1. Lost create replies inside a stage are adopted across Mkdir/CreateNode/Create/Symlink.
    for (op, name) in [
        (Op::Mkdir, "dir"),
        (Op::CreateNode, "file.txt"),
        (Op::Create, "other.txt"),
        (Op::Symlink, "link"),
    ] {
        let m = mounts(Quirks {
            lost_reply: vec![(op, name, Errno::EXIST)],
            ..Quirks::nfs3()
        })?;
        let src = m.sources.join("source");
        fs::create_dir_all(src.join("dir"))?;
        fs::write(src.join("dir/inner.txt"), b"inner")?;
        for f in ["File.txt", "file.txt", "other.txt"] {
            fs::write(src.join(f), f)?;
        }
        std::os::unix::fs::symlink("file.txt", src.join("link"))?;
        let target = m.destination.join("target");
        copy(&src, &target)?;
        assert!(
            names(&target)? == ["File.txt", "dir", "file.txt", "link", "other.txt"]
                && fs::read(target.join("dir/inner.txt"))? == b"inner"
        );
        assert!(fs::read_link(target.join("link"))? == Path::new("file.txt"));
        assert_eq!(
            m.destination_scope
                .calls()
                .into_iter()
                .filter(|c| c.op == op && c.names.iter().any(|n| n == name))
                .count(),
            1
        );
    }

    // 2. Only potentially colliding names are claimed; mknod fallback & SMB CreateReadonly.
    let cases: &[(&[&str], &[&str])] = &[
        (
            &[
                "Makefile",
                "makefile",
                "caf\u{e9}",
                "cafe\u{301}",
                "notes.txt",
            ],
            &["Makefile", "cafe\u{301}", "caf\u{e9}", "makefile"],
        ),
        (
            &["PROGRA~1", "Program Files"],
            &["PROGRA~1", "Program Files"],
        ),
        (&["Report v2~1 (draft).pdf", "data.bin"], &[]),
    ];
    for &(files, claimed) in cases {
        let m = mounts(Quirks::nfs3())?;
        let src = m.sources.join("source");
        fs::create_dir(&src)?;
        for &f in files {
            fs::write(src.join(f), f)?;
        }
        copy(&src, &m.destination.join("target"))?;
        let mut made: Vec<_> = m
            .destination_scope
            .calls()
            .into_iter()
            .filter(|c| c.op == Op::CreateNode)
            .flat_map(|c| c.names)
            .collect();
        made.sort();
        assert_eq!(made, claimed);
    }
    let no_mknod = Quirks {
        node_create: fs_quirks::Support::Rejected(Errno::NOSYS),
        ..q_mt("fuse.example", "rw")
    };
    for (quirks, nodes) in [(no_mknod, 1), (q_mt("cifs", "rw"), 0)] {
        let m = mounts(quirks)?;
        let src = m.sources.join("source");
        fs::create_dir(&src)?;
        for f in ["a.txt", "b.txt", "PROGRA~1.TXT"] {
            fs::write(src.join(f), f)?;
        }
        copy(&src, &m.destination.join("target"))?;
        assert!(
            (
                m.destination_scope.count(Op::CreateNode),
                m.destination_scope.count(Op::CreateReadonly)
            ) == (nodes, 3)
        );
    }

    // 3. Claimed name swapped for a FIFO fails without blocking.
    let (_r, sources, dst) = dirs()?;
    fs::create_dir(sources.join("source"))?;
    for f in ["File.bin", "file.bin"] {
        fs::write(sources.join("source").join(f), b"contents")?;
    }
    let pipe = Arc::new(std::sync::Mutex::new(None));
    let (d2, p2) = (dst.clone(), pipe.clone());
    let _s = fq_at(&sources, qd());
    let _d = fq_at(
        &dst,
        q_before(Quirks::nfs3(), Op::OpenWrite, "file.bin", 0, move || {
            let claimed = first_entry(&d2).join("file.bin");
            fs::remove_file(&claimed).expect("ok");
            make_fifo(&claimed, 0o600).expect("ok");
            *p2.lock().expect("ok") = Some(claimed);
        }),
    );
    let (done, finished) = std::sync::mpsc::channel::<()>();
    let rescue = thread::spawn(move || {
        if finished.recv_timeout(Duration::from_secs(5)).is_ok() {
            return false;
        }
        if let Some(p) = pipe.lock().expect("ok").clone() {
            let _ = rustix::fs::open(
                &p,
                rustix::fs::OFlags::RDONLY | rustix::fs::OFlags::NONBLOCK,
                rustix::fs::Mode::empty(),
            );
        }
        true
    });
    let res = copy(&sources.join("source"), &dst.join("target"));
    let _ = done.send(());
    assert!(!rescue.join().expect("ok") && res.is_err() && names(&dst)?.is_empty());

    // 4. Evicted claimed file (vfat) & evicted source folder (sshfs) still copy cleanly.
    let (_r, src, dst) = dirs()?;
    for f in ["PROGRA~1", "Program Files"] {
        fs::write(src.join(f), f)?;
    }
    let ev = Arc::new(AtomicBool::new(false));
    let (d2, e2) = (dst.clone(), ev.clone());
    let _d = fq_at(
        &dst,
        q_before(Quirks::vfat(), Op::OpenWrite, "PROGRA~1", 0, move || {
            e2.store(evict(&first_entry(&d2).join("PROGRA~1")), Ordering::SeqCst);
        }),
    );
    copy(&src, &dst.join("target"))?;
    assert!(ev.load(Ordering::SeqCst) && fs::read(dst.join("target/PROGRA~1"))? == b"PROGRA~1");

    let (_r, sources, dst) = dirs()?;
    let folder = sources.join("folder");
    fs::create_dir_all(folder.join("sub"))?;
    fs::write(folder.join("sub/a.txt"), b"a")?;
    let ev = Arc::new(AtomicBool::new(false));
    let (f2, e2) = (folder.clone(), ev.clone());
    let _s = fq_at(
        &sources,
        q_before(Quirks::sshfs(), Op::OpenDir, "folder", 0, move || {
            e2.store(evict(&f2), Ordering::SeqCst);
        }),
    );
    let _d = fq_at(&dst, qd());
    copy(&folder, &dst.join("copy"))?;
    assert!(ev.load(Ordering::SeqCst) && fs::read(dst.join("copy/sub/a.txt"))? == b"a");
    Ok(())
}

fn assert_only_complete(live: &Path, src: &Path, rel: &Path, existing: &[&str]) -> io::Result<()> {
    for name in names(&live.join(rel))? {
        assert!(!name.starts_with(".strata-"), "{name} left in {rel:?}");
        let p = rel.join(&name);
        let is_old = existing.iter().any(|e| p == Path::new(e));
        if fs::symlink_metadata(live.join(&p))?.is_dir() {
            if !is_old {
                assert_eq!(names(&live.join(&p))?, names(&src.join(&p))?);
            }
            assert_only_complete(live, src, &p, existing)?;
        } else if !is_old {
            assert_eq!(fs::read(live.join(&p))?, fs::read(src.join(&p))?);
        }
    }
    Ok(())
}

#[test]
fn cancellation_in_place_fallback_cleanup_and_read_only_stage_removal() -> Result<(), Box<dyn Error>>
{
    let _serial = serial()?;
    // 1. Cancelled NFS folder copy leaves no stage; stopped merge (staged & in-place, cancel & I/O) leaves nothing partial.
    let c = gio::Cancellable::new();
    let c2 = c.clone();
    let m = mounts(q_before(Quirks::nfs3(), Op::Write, "*", 0, move || {
        c2.cancel()
    }))?;
    let src = m.sources.join("source");
    fs::create_dir_all(src.join("nested"))?;
    for i in 0..4 {
        fs::write(src.join(format!("{i}.bin")), vec![0x5a; 128 * 1024])?;
        fs::write(src.join(format!("nested/{i}.bin")), vec![0xa5; 128 * 1024])?;
    }
    assert!(
        copy_with(&src, &m.destination.join("target"), false, c)
            .expect_err("err")
            .matches(gio::IOErrorEnum::Cancelled)
            && names(&m.destination)?.is_empty()
    );

    for cancelled in [true, false] {
        let c = gio::Cancellable::new();
        let c2 = c.clone();
        let base = Quirks::without_folder_placement();
        let q = if cancelled {
            q_before(base, Op::Write, "*", 0, move || c2.cancel())
        } else {
            q_fail(base, Op::Write, "*", 0, Errno::IO)
        };
        let m = mounts(q)?;
        learn_in_place(&m.destination_scope);
        let (src, live) = (m.sources.join("source"), m.destination.join("live"));
        for d in ["new/deeper", "sub/newer"] {
            fs::create_dir_all(src.join(d))?;
        }
        for (d, cnt) in [
            ("", 4),
            ("new", 4),
            ("new/deeper", 2),
            ("sub", 2),
            ("sub/newer", 2),
        ] {
            for i in 0..cnt {
                fs::write(
                    src.join(d).join(format!("{i}.bin")),
                    vec![i as u8; 128 * 1024],
                )?;
            }
        }
        fs::create_dir_all(live.join("sub"))?;
        fs::write(live.join("stays.txt"), b"keep")?;
        fs::write(live.join("sub/old.txt"), b"old")?;
        let res = copy_with(&src, &live, true, c);
        assert!(res.is_err_and(|e| e.matches(gio::IOErrorEnum::Cancelled) == cancelled));
        assert!(
            fs::read(live.join("stays.txt"))? == b"keep"
                && fs::read(live.join("sub/old.txt"))? == b"old"
        );
        assert_only_complete(
            &live,
            &src,
            Path::new(""),
            &["stays.txt", "sub", "sub/old.txt"],
        )?;
    }

    // 2. In-place folder copy & merge on unplaceable mounts.
    let m = mounts(Quirks::without_folder_placement())?;
    learn_in_place(&m.destination_scope);
    let (src, merged, target) = (
        m.sources.join("src"),
        m.sources.join("merged"),
        m.destination.join("target"),
    );
    fs::create_dir_all(src.join("nested"))?;
    fs::write(src.join("nested/file.txt"), b"contents")?;
    fs::create_dir_all(merged.join("added"))?;
    fs::write(merged.join("added/new.txt"), b"new")?;
    copy(&src, &target)?;
    copy_with(&merged, &target, true, gio::Cancellable::new())?;
    assert!(
        names(&m.destination)? == ["target"]
            && fs::read(target.join("nested/file.txt"))? == b"contents"
            && fs::read(target.join("added/new.txt"))? == b"new"
            && !m.destination_scope.used_name(".strata-*")
    );

    // 3. Failed in-place copy removes only what it created (user file, held nested file, cancel, swapped target, replaced hardlink).
    #[derive(Clone, Copy, PartialEq)]
    enum Stop {
        Close,
        Cancel,
        Swapped,
    }
    for (files, held_file, stop) in [
        (&["a.txt", "nested/b.txt"][..], None, Stop::Close),
        (&["nested/b.txt"], Some("nested/b.txt"), Stop::Close),
        (&["a.txt"], Some("a.txt"), Stop::Cancel),
        (&["a.txt"], Some("a.txt"), Stop::Swapped),
    ] {
        let (_r, src, dst) = dirs()?;
        fs::create_dir_all(src.join("nested"))?;
        for &f in files {
            fs::write(src.join(f), b"copied")?;
        }
        std::os::unix::fs::symlink("a.txt", src.join("link"))?;
        let (target, swapped) = (dst.join("target"), dst.join("target.moved"));
        let c = gio::Cancellable::new();
        let (live, c2) = (target.clone(), c.clone());
        let holds = Arc::new(std::sync::Mutex::new(Vec::new()));
        let h2 = holds.clone();
        let closed = held_file.and_then(|f| f.rsplit('/').next()).unwrap_or("*");
        let (live2, aside) = (target.clone(), swapped.clone());
        let mut q = Quirks {
            rename_over_empty_dir: OverEmptyDirectory::NotEmpty,
            ..Quirks::nfs3()
        };
        q = q_before(q, Op::Close, closed, 0, move || {
            match held_file {
                Some(f) => h2.lock().expect("ok").push(hold(&live.join(f))),
                None => fs::write(live.join("user.txt"), b"user").expect("ok"),
            }
            if stop == Stop::Cancel {
                c2.cancel();
            }
        });
        q = if stop == Stop::Swapped {
            q_after(q, Op::Unlink, "target", 0, move || {
                fs::rename(&live2, &aside).expect("ok");
                fs::create_dir(&live2).expect("ok");
            })
        } else {
            q_after(q, Op::Names, "*", 0, move || {
                holds.lock().expect("ok").clear()
            })
        };
        if stop != Stop::Cancel {
            q = q_fail(q, Op::Close, "*", 0, Errno::IO);
        }
        let scope = fq_at(&dst, q);
        learn_in_place(&scope);
        let res = copy_with(&src, &target, false, c);
        assert!(res.is_err());
        if held_file.is_none() {
            assert!(
                names(&target)? == ["user.txt"] && fs::read(target.join("user.txt"))? == b"user"
            );
        } else if stop == Stop::Swapped {
            let left = names(&swapped)?;
            assert!(
                target.is_dir()
                    && names(&target)?.is_empty()
                    && left.len() == 1
                    && foreign_leftover(OsStr::new(&left[0])).is_some()
            );
        } else {
            assert!(
                (stop != Stop::Cancel
                    || res.expect_err("err").matches(gio::IOErrorEnum::Cancelled))
                    && !target.exists()
            );
        }
    }

    let (_r, src, dst) = dirs()?;
    fs::write(src.join("a"), b"linked")?;
    fs::hard_link(src.join("a"), src.join("a2"))?;
    let target = dst.join("target");
    let mk = |n: &'static str, o: &'static str| -> Racer {
        let live = target.clone();
        Box::new(move || {
            let ino = |x| fs::metadata(live.join(x)).ok().map(|m| m.ino());
            if ino(n).is_some() && ino(n) == ino(o) {
                fs::write(live.join("user"), b"user").expect("ok");
                fs::rename(live.join("user"), live.join(n)).expect("ok");
            }
        })
    };
    let scope = fq_at(
        &dst,
        Quirks {
            before: vec![
                (Op::Stat, "a", 0, mk("a", "a2")),
                (Op::Stat, "a2", 0, mk("a2", "a")),
            ],
            ..Quirks::without_folder_placement()
        },
    );
    learn_in_place(&scope);
    assert!(copy(&src, &target).is_err());
    let left = names(&target)?;
    assert!(left.len() == 1 && fs::read(target.join(&left[0]))? == b"user");

    // 4. Unpublishable stage with read-only folders is removed (default & SMB stale read-only).
    for base in [
        qd(),
        Quirks {
            stale_read_only: true,
            ..q_mt("cifs", "rw")
        },
    ] {
        let (_r, src, dst) = dirs()?;
        fs::create_dir_all(src.join("sub"))?;
        fs::write(src.join("sub/file.txt"), b"contents")?;
        set_mode(&src.join("sub"), 0o555)?;
        set_mode(&src, 0o555)?;
        let taken = dst.join("target");
        let _s = fq_at(
            &dst,
            q_before(base, Op::Rename, ".strata-copy-*", 0, move || {
                fs::create_dir(&taken).expect("ok")
            }),
        );
        let res = copy(&src, &dst.join("target"));
        unlock(&src)?;
        assert!(
            res.is_err_and(|e| e.matches(gio::IOErrorEnum::Exists))
                && names(&dst)? == ["target"]
                && names(&dst.join("target"))?.is_empty()
        );
    }
    Ok(())
}

#[test]
fn hard_links_lost_replies_emlink_and_changed_entry_diagnostics() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    // 1. Hard links preserved where supported (ext4, in-place) and copied separately on vfat.
    for (dst_q, in_place, linked) in [
        (Quirks::ext4(), false, true),
        (Quirks::without_folder_placement(), true, true),
        (Quirks::vfat(), false, false),
    ] {
        let m = mounts(dst_q)?;
        if in_place {
            learn_in_place(&m.destination_scope);
        }
        let src = m.sources.join("source");
        fs::create_dir_all(src.join("sub"))?;
        fs::write(src.join("a"), b"linked")?;
        fs::hard_link(src.join("a"), src.join("sub/b"))?;
        fs::write(src.join("c"), b"single")?;
        fs::hard_link(src.join("c"), m.sources.join("outside"))?;
        set_times(&src.join("sub"), 1_000_000_000, 0)?;
        set_times(&src, 1_100_000_000, 0)?;
        let target = m.destination.join("target");
        copy(&src, &target)?;
        let (a, b, c) = (
            fs::metadata(target.join("a"))?,
            fs::metadata(target.join("sub/b"))?,
            fs::metadata(target.join("c"))?,
        );
        let n = if linked { 2 } else { 1 };
        assert!(
            (a.ino() == b.ino()) == linked
                && a.nlink() == n
                && b.nlink() == n
                && c.nlink() == 1
                && c.ino() != a.ino()
        );
        assert!(
            fs::metadata(target.join("sub"))?.mtime() == 1_000_000_000
                && fs::metadata(&target)?.mtime() == 1_100_000_000
        );
    }

    // 2. Hard-link probe lost reply, claim unlink lost reply, and EMLINK fallback.
    let m = mounts(Quirks {
        lost_reply: vec![(Op::Link, ".strata-probe-*", Errno::EXIST)],
        ..Quirks::nfs3()
    })?;
    let src = m.sources.join("source");
    fs::create_dir(&src)?;
    fs::write(src.join("a"), b"linked")?;
    fs::hard_link(src.join("a"), src.join("b"))?;
    let target = m.destination.join("target");
    copy(&src, &target)?;
    assert!(
        names(&target)? == ["a", "b"]
            && fs::metadata(target.join("a"))?.ino() == fs::metadata(target.join("b"))?.ino()
    );

    let m = mounts(Quirks {
        lost_reply: vec![
            (Op::Unlink, "x", Errno::NOENT),
            (Op::Unlink, "y", Errno::NOENT),
        ],
        ..Quirks::nfs3()
    })?;
    learn_mount_capability(m.destination_scope.key(), |c| c.hard_links = Some(true));
    let src = m.sources.join("source");
    fs::create_dir(&src)?;
    fs::write(src.join("x"), b"linked")?;
    fs::hard_link(src.join("x"), src.join("y"))?;
    for n in ["X", "Y"] {
        fs::write(src.join(n), n)?;
    }
    let target = m.destination.join("target");
    copy(&src, &target)?;
    let (x, y) = (
        fs::metadata(target.join("x"))?,
        fs::metadata(target.join("y"))?,
    );
    assert!((x.ino(), x.nlink()) == (y.ino(), 2));

    let m = mounts(q_fail(qd(), Op::Link, "*", 0, Errno::MLINK))?;
    learn_mount_capability(m.destination_scope.key(), |c| c.hard_links = Some(true));
    let src = m.sources.join("source");
    fs::create_dir(&src)?;
    fs::write(src.join("a"), b"linked")?;
    for n in ["b", "d"] {
        fs::hard_link(src.join("a"), src.join(n))?;
    }
    let target = m.destination.join("target");
    copy(&src, &target)?;
    let inos: HashSet<_> = ["a", "b", "d"]
        .into_iter()
        .map(|n| {
            let meta = fs::metadata(target.join(n)).expect("ok");
            assert!(meta.nlink() == 1 && fs::read(target.join(n)).expect("ok") == b"linked");
            meta.ino()
        })
        .collect();
    let read: HashSet<_> = m
        .source_scope
        .calls()
        .into_iter()
        .filter(|c| c.op == Op::Read)
        .flat_map(|c| c.names)
        .collect();
    assert!((inos.len(), m.destination_scope.count(Op::Link), read.len()) == (3, 1, 1));

    // 3. "changed while being copied" vs "Could not copy" error wording across errno/op combinations.
    for (sel, merge, smb, op, name, errno, changed) in [
        (
            "folder/keys",
            false,
            false,
            Op::OpenSource,
            "keys",
            Errno::ACCESS,
            false,
        ),
        (
            "folder",
            true,
            false,
            Op::OpenDir,
            "sub",
            Errno::ACCESS,
            false,
        ),
        (
            "folder",
            false,
            true,
            Op::Stat,
            "keys",
            Errno::ACCESS,
            false,
        ),
        (
            "folder",
            false,
            false,
            Op::OpenSource,
            "keys",
            Errno::NOENT,
            true,
        ),
        (
            "folder",
            false,
            false,
            Op::OpenDir,
            "secrets",
            Errno::LOOP,
            true,
        ),
    ] {
        let base = if smb { q_mt("cifs", "rw") } else { qd() };
        let m = mounts_both(q_fail(base, op, name, 0, errno), qd())?;
        let folder = m.sources.join("folder");
        for d in [
            folder.join("secrets"),
            folder.join("sub"),
            m.destination.join("folder/sub"),
        ] {
            fs::create_dir_all(d)?;
        }
        for f in ["keys", "secrets/a", "sub/b"] {
            fs::write(folder.join(f), f)?;
        }
        let target = if merge {
            Destination::Merge(m.destination.join("folder"), None)
        } else {
            Destination::New(m.destination.join("copy"), Taken::Fail)
        };
        let (copied, _) = reporting(&m.sources.join(sel), target, Options::default());
        let detail = crate::services::io_error_detail(&io::Error::from(errno));
        let expected = if changed {
            rust_i18n::t!(
                "%{name} changed while it was being copied: %{error}",
                name = name,
                error = detail
            )
        } else {
            rust_i18n::t!(
                "Could not copy %{name}: %{error}",
                name = name,
                error = detail
            )
        };
        assert_eq!(copied.expect_err("err").message(), expected);
    }
    Ok(())
}
