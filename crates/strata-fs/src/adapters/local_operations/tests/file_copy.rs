// SPDX-License-Identifier: MIT

use std::{
    io::Write,
    os::unix::fs::{FileExt, MetadataExt},
    sync::{Mutex, OnceLock, atomic::Ordering},
};

use rustix::io::Errno;

use super::copy::{
    copy_new as copy, copy_new_with as copy_with, dirs, fq_at, gf, paste_item, paste_req, q_after,
    q_before, q_fail, q_mt, qd, set_mode,
};
use super::fs_quirks::{Call, NameOpens, Op, Racer, Support, TmpfileLink, evict};
use super::*;
use crate::adapters::volume::{XattrNamespace, mount_capabilities};
use crate::test_support::PrivateContext;

struct Mounts {
    _root: tempfile::TempDir,
    sources: PathBuf,
    destination: PathBuf,
    source_scope: FsQuirks,
    destination_scope: FsQuirks,
}

fn mounts(src: Quirks, dst: impl FnOnce(&Path) -> Quirks) -> Result<Mounts, Box<dyn Error>> {
    let (root, sources, destination) = dirs()?;
    Ok(Mounts {
        source_scope: fq_at(&sources, src),
        destination_scope: fq_at(&destination, dst(&destination)),
        _root: root,
        sources,
        destination,
    })
}

impl Mounts {
    fn source(&self, data: &[u8]) -> io::Result<PathBuf> {
        let p = self.sources.join("source.bin");
        fs::write(&p, data)?;
        Ok(p)
    }

    fn target(&self) -> PathBuf {
        self.destination.join("target.bin")
    }
}

fn no_tmpfile() -> Quirks {
    Quirks {
        tmpfile: Support::Rejected(Errno::OPNOTSUPP),
        ..Quirks::ext4()
    }
}

fn no_reflink(mut q: Quirks) -> Quirks {
    q.reflink = Support::Rejected(Errno::OPNOTSUPP);
    q
}

fn patterned(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i % 251) as u8).collect()
}

fn paste_items(id: u64, dest: &Path, srcs: &[PathBuf]) -> Vec<OperationEvent> {
    let items = srcs
        .iter()
        .map(|s| paste_item(s, TransferConflict::FailIfExists))
        .collect();
    run_paste(paste_req(id, dest, items, false))
}

fn counted_bytes(events: &[OperationEvent]) -> Option<u64> {
    events.iter().rev().find_map(|e| match e {
        OperationEvent::TransferProgress {
            completed_items: 0,
            transferred_bytes,
            ..
        } => Some(*transferred_bytes),
        _ => None,
    })
}

#[test]
fn staging_visibility_tmpfile_learning_concurrency_and_races() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    // 1. Invisibility while copying (tmpfile, tmpfile refused, NFS).
    for (base, emulated) in [
        (qd(), None),
        (no_tmpfile(), Some((1, Some(false)))),
        (Quirks::nfs42(), Some((0, None))),
    ] {
        let seen = Arc::new(Mutex::new(None));
        let m = mounts(qd(), |dst| {
            let (d, s) = (dst.to_path_buf(), seen.clone());
            q_before(base, Op::Write, "*", 0, move || {
                *s.lock().expect("ok") = Some(names(&d).expect("ok"))
            })
        })?;
        let data = patterned(2 * 1024 * 1024);
        copy(&m.source(&data)?, &m.target())?;
        let seen = seen.lock().expect("ok").take().ok_or("no write")?;
        let learned = mount_capabilities(m.destination_scope.key()).tmpfile;
        let opened = m.destination_scope.count(Op::OpenTmpfile);
        if let Some(exp) = emulated {
            assert_eq!((opened, learned), exp);
        } else if learned == Some(true) {
            assert_eq!(opened, 1);
        }
        assert!(if learned == Some(true) {
            seen.is_empty()
        } else {
            matches!(seen.as_slice(), [s] if s.starts_with(".strata-copy-"))
        });
        assert!(names(&m.destination)? == ["target.bin"] && fs::read(m.target())? == data);
    }

    // 2. File swapped at published name right after unlink stays.
    let elsewhere = tempfile::tempdir()?;
    let saved = elsewhere.path().join("saved.bin");
    fs::write(&saved, b"saved by another")?;
    let m = mounts(qd(), |dst| {
        let over = dst.join("target.bin");
        q_after(Quirks::nfs3(), Op::Unlink, ".strata-copy-*", 0, move || {
            fs::rename(&saved, &over).expect("ok")
        })
    })?;
    copy(&m.source(b"ours")?, &m.target())?;
    assert!(
        fs::read(m.target())? == b"saved by another" && names(&m.destination)? == ["target.bin"]
    );

    // 3. Tmpfile link fallbacks + per-mount capability learning isolation (without re-reading source).
    if base_offers(&UNNAMED_FILES)? {
        let cases = [
            (
                Quirks {
                    tmpfile_link: TmpfileLink::ProcOnly,
                    ..qd()
                },
                false,
                [(Op::OpenTmpfile, 1), (Op::LinkFd, 1)],
            ),
            (
                Quirks {
                    tmpfile_link: TmpfileLink::Unavailable,
                    ..qd()
                },
                true,
                [(Op::OpenTmpfile, 0), (Op::LinkFd, 0)],
            ),
            (
                q_fail(qd(), Op::CopyRange, "*", 0, Errno::NOSYS),
                false,
                [(Op::CopyRange, 0), (Op::LinkFd, 1)],
            ),
        ];
        for (dst_q, staged, learned) in cases {
            let m = mounts(q_fail(qd(), Op::Read, "source.bin", 2, Errno::IO), |_| {
                no_reflink(dst_q)
            })?;
            let bystander = tempfile::tempdir()?;
            let b = fq_at(bystander.path(), no_reflink(qd()));
            fs::write(bystander.path().join("src.bin"), b"contents")?;
            let src = m.source(b"contents")?;
            let src2 = m.sources.join("src2.bin");
            fs::write(&src2, b"contents")?;
            copy(&src, &m.target())?;
            assert!(
                m.destination_scope.used_name(".strata-copy-*") == staged
                    && fs::read(m.target())? == b"contents"
            );
            copy(
                &bystander.path().join("src.bin"),
                &bystander.path().join("1.bin"),
            )?;
            m.destination_scope.clear_calls();
            copy(&src2, &m.destination.join("second.bin"))?;
            for (op, count) in learned {
                assert_eq!(m.destination_scope.count(op), count);
            }
            assert!(
                b.count(Op::OpenTmpfile) == 1
                    && b.count(Op::LinkFd) == 1
                    && b.count(Op::CopyRange) > 0
                    && !b.used_name(".strata-copy-*")
            );
        }

        // Races before LinkFd (taken name & removed parent folder) + concurrent tmpfile opens.
        let root = tempfile::tempdir()?;
        let (src, target) = (root.path().join("src.txt"), root.path().join("dst.txt"));
        fs::write(&src, b"ours")?;
        let taken = target.clone();
        let scope = fq_at(
            root.path(),
            q_before(qd(), Op::LinkFd, "*", 0, move || {
                fs::write(&taken, b"theirs").expect("ok")
            }),
        );
        assert!(
            copy(&src, &target)
                .expect_err("err")
                .matches(gio::IOErrorEnum::Exists)
                && fs::read(&target)? == b"theirs"
        );
        drop(scope);

        let removed = root.path().join("removed");
        fs::create_dir(&removed)?;
        let dir = removed.clone();
        let scope = fq_at(
            root.path(),
            q_before(qd(), Op::LinkFd, "*", 0, move || {
                fs::remove_dir(&dir).expect("ok")
            }),
        );
        assert!(copy(&src, &removed.join("dst.txt")).is_err());
        scope.clear_calls();
        copy(&src, &root.path().join("ok.txt"))?;
        assert!(scope.count(Op::OpenTmpfile) == 1 && !scope.used_name(".strata-copy-*"));
        drop(scope);

        let dir = tempfile::tempdir()?;
        let src = dir.path().join("src.bin");
        fs::write(&src, b"contents")?;
        let alongside = |name: &str| -> Racer {
            let (s, t) = (src.clone(), dir.path().join(name));
            Box::new(move || {
                PrivateContext::new()
                    .block_on(copy_new_recursively(
                        gf(&s),
                        gf(&t),
                        gio::Cancellable::new(),
                    ))
                    .expect("ok");
            })
        };
        let q = Quirks {
            tmpfile_link: TmpfileLink::Unavailable,
            before: vec![
                (Op::OpenTmpfile, "*", 0, alongside("first.bin")),
                (Op::LinkFd, "second.bin", 0, alongside("third.bin")),
            ],
            ..qd()
        };
        let scope = fq_at(dir.path(), q);
        copy(&src, &dir.path().join("second.bin"))?;
        assert_eq!(scope.count(Op::OpenTmpfile), 2);
        for n in ["first.bin", "second.bin", "third.bin"] {
            assert_eq!(fs::read(dir.path().join(n))?, b"contents");
        }
    }

    // 4. Stage only a held fd distinguishes stays held until published (sshfs).
    let evicted = Arc::new(Mutex::new(None));
    let out = evicted.clone();
    let m = mounts(qd(), move |dst| {
        let dir = dst.to_path_buf();
        let base = Quirks {
            tmpfile: Support::Rejected(Errno::OPNOTSUPP),
            ..Quirks::sshfs()
        };
        q_before(base, Op::Rename, ".strata-copy-*", 0, move || {
            let st = names(&dir)
                .expect("ok")
                .into_iter()
                .find(|n| n.starts_with(".strata-copy-"))
                .expect("ok");
            *out.lock().expect("ok") = Some(evict(&dir.join(st)));
        })
    })?;
    let data = patterned(64 * 1024);
    copy(&m.source(&data)?, &m.target())?;
    assert!(
        *evicted.lock().expect("ok") == Some(false)
            && names(&m.destination)? == ["target.bin"]
            && fs::read(m.target())? == data
    );
    Ok(())
}

#[test]
fn io_errors_short_io_copy_range_and_virtual_sizes() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    // 1. ENOSPC & close EIO fail cleanly across unnamed and named stages.
    for base in [qd(), no_tmpfile()] {
        let m = mounts(qd(), |_| q_fail(base, Op::Write, "*", 1, Errno::NOSPC))?;
        let err = copy(&m.source(&patterned(3 * 1024 * 1024))?, &m.target()).expect_err("err");
        assert!(err.matches(gio::IOErrorEnum::NoSpace) && names(&m.destination)?.is_empty());
    }
    for (closed, base, needs_tmp) in [
        (".strata-copy-*", Quirks::nfs3(), false),
        ("#*", qd(), true),
    ] {
        if needs_tmp && !base_offers(&UNNAMED_FILES)? {
            continue;
        }
        let m = mounts(qd(), |_| q_fail(base, Op::Close, closed, 0, Errno::IO))?;
        assert!(
            copy(&m.source(b"contents")?, &m.target()).is_err()
                && m.destination_scope.used_name(closed)
                && names(&m.destination)?.is_empty()
        );
    }

    // 2. Xattr connection loss, symlink set_times EIO, and clone EIO (not retried).
    for op in [Op::XattrNames, Op::GetXattr, Op::SetXattr] {
        let root = tempfile::tempdir()?;
        let src = root.path().join("src.txt");
        fs::write(&src, b"contents")?;
        let q = Quirks {
            extra_xattrs: vec![("user.tag", b"v")],
            ..q_fail(qd(), op, "*", 0, Errno::NOTCONN)
        };
        let _s = fq_at(root.path(), q);
        assert!(
            copy(&src, &root.path().join("dst.txt")).is_err() && names(root.path())? == ["src.txt"]
        );
    }
    let root = tempfile::tempdir()?;
    std::os::unix::fs::symlink("elsewhere", root.path().join("link"))?;
    let _s = fq_at(
        root.path(),
        q_fail(qd(), Op::SetLinkTimes, "*", 0, Errno::IO),
    );
    assert!(
        copy(&root.path().join("link"), &root.path().join("dst")).is_err()
            && names(root.path())? == ["link"]
    );
    drop(_s);

    let src = root.path().join("src.txt");
    fs::write(&src, b"contents")?;
    let scope = fq_at(root.path(), q_fail(qd(), Op::Clone, "*", 0, Errno::IO));
    assert!(
        copy(&src, &root.path().join("dst.txt")).is_err()
            && scope.count(Op::Clone) == 1
            && scope.count(Op::CopyRange) + scope.count(Op::Write) == 0
    );

    // 3. Short I/O, early CopyRange EOF, cross-mount fallback, virtual zero-size files.
    let short = || Quirks {
        short_io: Some(4096),
        ..qd()
    };
    let m = mounts(short(), |_| short())?;
    let data = patterned(100 * 1024);
    copy(&m.source(&data)?, &m.target())?;
    assert!(
        fs::read(m.target())? == data && m.destination_scope.count(Op::Write) >= data.len() / 4096
    );

    let root = tempfile::tempdir()?;
    let (s, t) = (root.path().join("s.bin"), root.path().join("t.bin"));
    let data = patterned(2 * 1024 * 1024);
    fs::write(&s, &data)?;
    let scope = fq_at(
        root.path(),
        Quirks {
            copy_range_end: Some(1024 * 1024),
            ..no_reflink(qd())
        },
    );
    copy(&s, &t)?;
    assert!(scope.count(Op::CopyRange) > 0 && fs::read(&t)? == data);

    let m = mounts(qd(), |_| qd())?;
    let data = patterned(3 * 1024 * 1024);
    copy(&m.source(&data)?, &m.target())?;
    let calls: Vec<_> = m.destination_scope.calls().iter().map(|c| c.op).collect();
    let idx = calls
        .iter()
        .position(|op| *op == Op::CopyRange)
        .ok_or("no copy_range")?;
    assert!(calls[idx..].contains(&Op::Write) && fs::read(m.target())? == data);

    let root = tempfile::tempdir()?;
    let (s, t) = (root.path().join("cpuinfo"), root.path().join("copy"));
    fs::write(&s, b"processor : 0\n")?;
    let _s = fq_at(
        root.path(),
        Quirks {
            virtual_sizes: true,
            ..q_mt("fuse.lxcfs", "rw")
        },
    );
    copy(&s, &t)?;
    assert_eq!(fs::read(&t)?, b"processor : 0\n");
    Ok(())
}

#[test]
fn sparse_files_hole_preservation_fallbacks_and_growth_accounting() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let write_sparse = |path: &Path, trailing_hole: bool| -> io::Result<u64> {
        let run = patterned(64 * 1024);
        let second = run.len() as u64 + 16 * 1024 * 1024;
        let f = fs::File::create(path)?;
        f.write_all_at(&run, 0)?;
        f.write_all_at(&run, second)?;
        if trailing_hole {
            f.set_len(second + run.len() as u64 + 1024 * 1024)?;
        }
        Ok(fs::metadata(path)?.len())
    };
    let append = |p: &Path| -> Racer {
        let p = p.to_path_buf();
        Box::new(move || {
            fs::OpenOptions::new()
                .append(true)
                .open(&p)
                .expect("ok")
                .write_all(&[7; 64 * 1024])
                .expect("ok")
        })
    };
    let shrink = |p: &Path| -> Racer {
        let p = p.to_path_buf();
        Box::new(move || {
            fs::OpenOptions::new()
                .write(true)
                .open(&p)
                .expect("ok")
                .set_len(64 * 1024)
                .expect("ok")
        })
    };
    type SparseHook = (Op, &'static str, fn(&Path) -> Racer);
    let run_case = |src_q: Quirks,
                    dst_q: Option<Quirks>,
                    hook: Option<SparseHook>,
                    kept: bool|
     -> Result<(), Box<dyn Error>> {
        let (root, sources, dst) = dirs()?;
        let src = sources.join("source.img");
        let size = write_sparse(&src, true)?;
        let mut q = no_reflink(src_q);
        if let Some((op, pat, f)) = hook {
            q.before.push((op, pat, 0, f(&src)));
        }
        let across = dst_q.is_some();
        let _scopes = match dst_q {
            None => vec![fq_at(root.path(), q)],
            Some(dq) => vec![fq_at(&sources, q), fq_at(&dst, dq)],
        };
        let ev = paste_items(1, &dst, std::slice::from_ref(&src));
        let copied = dst.join("source.img");
        assert!(fs::read(&copied)? == fs::read(&src)?);
        let alloc = fs::metadata(&copied)?.blocks() * 512;
        if kept {
            assert!(alloc <= 2 * fs::metadata(&src)?.blocks() * 512);
        } else if across {
            assert!(alloc >= size);
        }
        assert_eq!(
            counted_bytes(&ev),
            Some(size.max(fs::metadata(&src)?.len()))
        );
        Ok(())
    };

    let e = Quirks::ext4;
    let no_data = || q_fail(e(), Op::SeekData, "*", 0, Errno::OPNOTSUPP);
    let h = |f: fn(&Path) -> Racer| Some((Op::SeekHole, "source.img", f));
    run_case(e(), None, None, true)?;
    run_case(e(), Some(e()), h(append), true)?;
    run_case(e(), Some(e()), h(shrink), true)?;
    run_case(e(), Some(Quirks::vfat()), None, false)?;
    run_case(no_data(), None, Some((Op::CopyRange, "*", append)), false)?;

    // Sparse source growing past a gap or extending last run is counted once.
    for at_end in [false, true] {
        let (_r, sources, dst) = dirs()?;
        let src = sources.join("source.img");
        let size = write_sparse(&src, !at_end)?;
        let grown = src.clone();
        let q = q_before(
            no_reflink(e()),
            Op::SeekHole,
            "source.img",
            usize::from(at_end),
            move || {
                let off = if at_end { size } else { size + 1024 * 1024 };
                fs::OpenOptions::new()
                    .write(true)
                    .open(&grown)
                    .expect("ok")
                    .write_all_at(&[7; 64 * 1024], off)
                    .expect("ok");
            },
        );
        let _s = [fq_at(&sources, q), fq_at(&dst, e())];
        let ev = paste_items(1, &dst, std::slice::from_ref(&src));
        let new_len = fs::metadata(&src)?.len();
        assert!(
            fs::read(dst.join("source.img"))? == fs::read(&src)?
                && new_len > size
                && counted_bytes(&ev) == Some(new_len)
        );
    }
    Ok(())
}

#[test]
fn metadata_times_special_bits_xattrs_and_acls() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let modified = SystemTime::UNIX_EPOCH + Duration::from_secs(1_600_000_000);
    // 1. Times survive NFSv4.2, NFSv3, and FUSE writeback; owner-unreadable keeps times on NFSv4.
    let reset_sshfs = Quirks {
        times_reset_at_close: true,
        ..Quirks::sshfs()
    };
    for (dst_q, before, after) in [
        (Quirks::nfs42(), false, true),
        (Quirks::nfs3(), true, false),
        (reset_sshfs, true, true),
    ] {
        let m = mounts(qd(), |_| dst_q)?;
        let src = m.source(b"contents")?;
        fs::File::open(&src)?.set_modified(modified)?;
        copy(&src, &m.target())?;
        let calls: Vec<_> = m.destination_scope.calls().iter().map(|c| c.op).collect();
        let closed = calls
            .iter()
            .position(|op| *op == Op::Close)
            .ok_or("no close")?;
        assert!(
            (
                calls[..closed].contains(&Op::SetTimes),
                calls[closed..].contains(&Op::SetTimes)
            ) == (before, after)
        );
        assert_eq!(fs::metadata(m.target())?.modified()?, modified);
    }
    let m = mounts(
        Quirks {
            reported_mode: Some(("source.bin", 0o044)),
            ..qd()
        },
        |_| Quirks::nfs42(),
    )?;
    let src = m.source(b"contents")?;
    fs::File::open(&src)?.set_modified(modified)?;
    copy(&src, &m.target())?;
    let meta = fs::metadata(m.target())?;
    assert_eq!((meta.mode() & 0o777, meta.modified()?), (0o044, modified));

    // 2. Special bits dropped when owner/group cannot be kept; setgid destination skips chown.
    for (mode, shared) in [(0o4755, false), (0o2755, true)] {
        let m = mounts(
            Quirks {
                foreign_group: true,
                ..qd()
            },
            |_| Quirks {
                chown: Support::Rejected(Errno::PERM),
                ..qd()
            },
        )?;
        if shared {
            set_mode(&m.destination, 0o2775)?;
        }
        let src = m.source(b"#!/bin/sh\n")?;
        set_mode(&src, mode)?;
        copy(&src, &m.target())?;
        let meta = fs::metadata(m.target())?;
        assert!(
            meta.mode() & 0o7777 == 0o755
                && m.destination_scope.count(Op::ChownFd) == usize::from(!shared)
                && meta.gid() == fs::metadata(&m.destination)?.gid()
        );
    }

    // 3. Xattr namespaces learned separately; skipped system xattrs ignored; ACL-first keeps user xattrs.
    let root = tempfile::tempdir()?;
    let (first, second, target) = (
        root.path().join("1.txt"),
        root.path().join("2.txt"),
        root.path().join("copies"),
    );
    fs::write(&first, b"1")?;
    fs::write(&second, b"2")?;
    fs::create_dir(&target)?;
    let set_names = |calls: &[Call]| -> Vec<OsString> {
        calls
            .iter()
            .filter(|c| c.op == Op::SetXattr)
            .filter_map(|c| c.names.last().cloned())
            .collect()
    };
    let scope = fq_at(
        root.path(),
        Quirks {
            xattrs_refused: vec![("user.", Errno::OPNOTSUPP)],
            extra_xattrs: vec![("user.tag", b"1"), ("security.label", b"2")],
            ..qd()
        },
    );
    copy(&first, &target.join("1.txt"))?;
    scope.clear_calls();
    copy(&second, &target.join("2.txt"))?;
    let refused = mount_capabilities(scope.key()).refused_xattrs;
    assert!(
        set_names(&scope.calls()) == [OsString::from("security.label")]
            && refused.contains(XattrNamespace::User)
            && !refused.contains(XattrNamespace::Security)
    );
    drop(scope);

    let scope = fq_at(
        root.path(),
        Quirks {
            extra_xattrs: vec![
                ("security.evm", b"s"),
                ("$LXMOD", b"\0\0"),
                ("user.tag", b"k"),
            ],
            ..qd()
        },
    );
    copy(&first, &target.join("3.txt"))?;
    assert_eq!(set_names(&scope.calls()), [OsString::from("user.tag")]);
    drop(scope);

    use rustix::fs::{XattrFlags, getxattr, setxattr};
    let (acl_src, acl_dst) = (
        root.path().join("acl.txt"),
        root.path().join("acl-copy.txt"),
    );
    fs::write(&acl_src, b"contents")?;
    setxattr(&acl_src, "user.strata-test", b"meta", XattrFlags::empty())?;
    let ent =
        |t: u16, id: u32| [&t.to_le_bytes()[..], &4u16.to_le_bytes(), &id.to_le_bytes()].concat();
    let acl = [
        2u32.to_le_bytes().to_vec(),
        ent(1, u32::MAX),
        ent(2, 4321),
        ent(4, u32::MAX),
        ent(16, u32::MAX),
        ent(32, u32::MAX),
    ]
    .concat();
    setxattr(
        &acl_src,
        "system.posix_acl_access",
        &acl,
        XattrFlags::empty(),
    )?;
    let _s = fq_at(
        root.path(),
        Quirks {
            acls_listed_first: true,
            ..qd()
        },
    );
    copy(&acl_src, &acl_dst)?;
    let mut buf = [0u8; 64];
    let n = getxattr(&acl_dst, "user.strata-test", &mut buf)?;
    assert_eq!(&buf[..n], b"meta");
    let n = getxattr(&acl_dst, "system.posix_acl_access", &mut buf)?;
    assert_eq!(&buf[..n], acl);
    Ok(())
}

#[test]
fn smb_linked_files_swap_detection_and_deferred_close_retries() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    // 1. Linked names on SMB opened one at a time in parallel bulk copy.
    if thread::available_parallelism().map_or(1, usize::from) >= 2 {
        type Reader = Box<dyn Fn() -> Vec<Call> + Send + Sync>;
        let reader: Arc<OnceLock<Reader>> = Arc::default();
        let (read, timed_out) = (reader.clone(), Arc::new(AtomicBool::new(false)));
        let timer = timed_out.clone();
        let base = Quirks {
            name_opens: NameOpens::OneAtATime,
            short_io: Some(4096),
            single_link_count: true,
            ..q_mt("cifs", "rw")
        };
        let src_q = q_after(base, Op::OpenSource, "linked-*", 0, move || {
            let start = Instant::now();
            while !read.get().is_some_and(|calls| {
                let c = calls();
                ["linked-a", "linked-b"]
                    .iter()
                    .all(|n| c.iter().any(|x| x.op == Op::Stat && x.names == [*n]))
            }) {
                if start.elapsed() > Duration::from_secs(5) {
                    timer.store(true, Ordering::Relaxed);
                    return;
                }
                thread::sleep(Duration::from_millis(5));
            }
        });
        let m = mounts(src_q, |_| Quirks {
            rotational: Some(false),
            ..qd()
        })?;
        let _ = reader.set(Box::new(m.source_scope.reader()));
        fs::write(m.sources.join("linked-a"), patterned(1 << 20))?;
        fs::hard_link(m.sources.join("linked-a"), m.sources.join("linked-b"))?;
        let mut list = vec![m.sources.join("linked-a"), m.sources.join("linked-b")];
        for i in 0..8 {
            let p = m.sources.join(format!("file-{i}"));
            fs::write(&p, format!("file-{i}"))?;
            list.push(p);
        }
        paste_items(98, &m.destination, &list);
        assert!(!timed_out.load(Ordering::Relaxed));
        for s in &list {
            assert_eq!(
                fs::read(m.destination.join(s.file_name().expect("ok")))?,
                fs::read(s)?
            );
        }
    }

    // 2. Swapped linked file on SMB is refused with localized message.
    let swapped: Arc<OnceLock<PathBuf>> = Arc::default();
    let at = swapped.clone();
    let src_q = q_before(
        Quirks {
            name_opens: NameOpens::OneAtATime,
            ..q_mt("cifs", "rw")
        },
        Op::OpenSource,
        "linked-b",
        0,
        move || {
            let name = at.get().expect("ok");
            let other = name.with_file_name("other");
            fs::write(&other, b"another").expect("ok");
            fs::rename(&other, name).expect("ok");
        },
    );
    let m = mounts(src_q, |_| qd())?;
    let linked = m.sources.join("linked-b");
    fs::write(m.sources.join("linked-a"), b"linked")?;
    fs::hard_link(m.sources.join("linked-a"), &linked)?;
    let _ = swapped.set(linked.clone());
    let err = copy(&linked, &m.target()).expect_err("err");
    assert_eq!(
        err.message(),
        rust_i18n::t!(
            "%{name} changed while it was being copied",
            name = "linked-b"
        )
    );
    assert!(!m.target().exists());

    // 3. Deferred-close retries on SMB (file & bulk), timeout bounds, and cancellation.
    const T0: Duration = Duration::from_secs(1_800_000_000);
    let refused_for = |mount: (&'static str, &'static str),
                       dur: Duration,
                       more: Quirks|
     -> Result<(ClockGuard, Mounts, PathBuf), Box<dyn Error>> {
        let clock = ClockGuard::set(SystemTime::UNIX_EPOCH + T0);
        let q = Quirks {
            mount_type: Some(mount),
            deferred_close: Some(("b", SystemTime::UNIX_EPOCH + T0 + dur)),
            ..more
        };
        let m = mounts(q, |_| qd())?;
        let folder = m.sources.join("folder");
        fs::create_dir(&folder)?;
        fs::write(folder.join("b"), b"just written")?;
        Ok((clock, m, folder))
    };
    let opens_of_b = |m: &Mounts| {
        m.source_scope
            .calls()
            .iter()
            .filter(|c| c.op == Op::OpenSource && c.names == ["b"])
            .count()
    };
    let waited =
        || super::super::copy_engine::clock_for_test().duration_since(SystemTime::UNIX_EPOCH + T0);

    for bulk in [false, true] {
        let (_clk, m, folder) = refused_for(("cifs", "rw"), Duration::from_millis(1200), qd())?;
        let copied = if !bulk {
            copy(&folder.join("b"), &m.target())?;
            m.target()
        } else {
            let mut items = vec![folder.join("b")];
            for i in 0..super::super::MAX_LOCAL_IO_WORKERS {
                let f = m.sources.join(format!("file-{i}"));
                fs::write(&f, b"other")?;
                items.push(f);
            }
            paste_items(97, &m.destination, &items);
            m.destination.join("b")
        };
        assert!(fs::read(copied)? == b"just written" && opens_of_b(&m) > 1);
    }

    let (sec, ms, z) = (
        Duration::from_secs(1),
        Duration::from_millis,
        Duration::ZERO,
    );
    let (inv, acc) = (Errno::INVAL, Errno::ACCESS);
    for (mount, errno, dur, expected_wait) in [
        (("smb3", "rw,closetimeo=5"), inv, 4 * sec, None),
        (("cifs", "rw"), inv, 60 * sec, Some(ms(1500))),
        (("cifs", "rw,closetimeo=60"), inv, 120 * sec, Some(10 * sec)),
        (("ext4", "rw"), inv, sec, Some(z)),
        (("cifs", "rw"), acc, z, Some(z)),
    ] {
        let more = if errno == Errno::INVAL {
            qd()
        } else {
            q_fail(qd(), Op::OpenSource, "b", 0, errno)
        };
        let (_clk, m, folder) = refused_for(mount, dur, more)?;
        let res = copy(&folder.join("b"), &m.target());
        let Some(exp_wait) = expected_wait else {
            res?;
            assert_eq!(fs::read(m.target())?, b"just written");
            continue;
        };
        assert_eq!(
            res.expect_err("err").message(),
            rust_i18n::t!(
                "Could not copy %{name}: %{error}",
                name = "b",
                error = crate::services::io_error_detail(&io::Error::from(errno))
            )
        );
        assert!(
            waited()? == exp_wait
                && (!exp_wait.is_zero() || opens_of_b(&m) == 1)
                && !m.target().exists()
        );
    }

    let c = gio::Cancellable::new();
    let c2 = c.clone();
    let (_clk, m, folder) = refused_for(
        ("cifs", "rw"),
        Duration::from_secs(60),
        q_before(qd(), Op::OpenSource, "b", 1, move || c2.cancel()),
    )?;
    assert!(
        copy_with(&folder.join("b"), &m.target(), c)
            .expect_err("err")
            .matches(gio::IOErrorEnum::Cancelled)
    );
    assert!(opens_of_b(&m) == 2 && waited()? < Duration::from_millis(100) && !m.target().exists());
    Ok(())
}
