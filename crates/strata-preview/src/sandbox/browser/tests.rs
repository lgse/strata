// SPDX-License-Identifier: MIT

use std::{
    io::{Read, Write},
    os::fd::AsFd,
};

use super::*;

fn key(i: u64) -> FileKey {
    FileKey {
        path: PathBuf::from(format!("/f/{i}")),
        device: 0,
        inode: i,
        size: 1,
        modified: (0, 0),
        changed: (0, 0),
    }
}

fn test_pool(limit: usize, idle: &[Instant], idle_timeout: Duration) -> Pool {
    let idle: Vec<_> = idle
        .iter()
        .map(|&since| IdleWorker {
            worker: Worker::OneShot,
            since,
        })
        .collect();
    Pool {
        state: Mutex::new(PoolState {
            count: idle.len(),
            idle,
            ..Default::default()
        }),
        changed: Condvar::new(),
        limit: AtomicUsize::new(limit),
        idle_timeout,
        cache: Mutex::default(),
    }
}

fn wait_until(cancel: &Cancellation, cond: impl Fn() -> bool) {
    let dl = Instant::now() + Duration::from_secs(5);
    while !cond() {
        if Instant::now() >= dl {
            cancel.cancel();
            panic!("timeout");
        }
        std::thread::yield_now();
    }
}

fn pipe() -> (File, File) {
    let (r, w) = rustix::pipe::pipe_with(rustix::pipe::PipeFlags::CLOEXEC).expect("pipe");
    (File::from(r), File::from(w))
}

#[test]
fn handshake_failures_separate_a_blocked_sandbox_from_a_dead_worker() {
    let eof = io::Error::from(io::ErrorKind::UnexpectedEof);
    for (script, expected, reported) in [
        (
            "echo 'bwrap: broken' >&2",
            super::super::sandbox_could_not_start(),
            "bwrap: broken",
        ),
        (
            "printf '{\"child-pid\": %s, \"net-namespace\": 1}\\n' \"$$\" >&2",
            super::super::sandbox_worker_exited(),
            "child-pid",
        ),
    ] {
        let mut command = std::process::Command::new("sh");
        let mut child = super::super::spawn_renderer(command.args(["-c", script])).expect("spawn");
        assert_eq!(handshake_failure(&mut child, &eof), expected);
        assert!(child.info_report().contains(reported));
    }
}

#[test]
fn wire_transport_deadlines_admission_and_readiness() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("in");
    std::fs::write(&path, b"orig").expect("w");
    let input = File::open(&path).expect("o");
    let (p, c) = UnixStream::pair().expect("sock");
    let (r, w) = rustix::pipe::pipe_with(rustix::pipe::PipeFlags::CLOEXEC).expect("pipe");
    wire::send(&p, &input, &w, Operation::Image).expect("send");
    drop(w);
    std::fs::remove_file(&path).expect("rm");
    std::fs::write(&path, b"new").expect("w");

    let (op, fd, out) = wire::receive(&c).expect("rx").expect("req");
    assert_eq!(op, Operation::Image);
    assert!(
        rustix::io::fcntl_getfd(fd.as_fd())
            .expect("f")
            .contains(rustix::io::FdFlags::CLOEXEC)
    );
    let mut s = String::new();
    File::from(fd).read_to_string(&mut s).expect("r");
    assert_eq!(s, "orig");
    assert_eq!(
        rustix::io::read(&out, &mut [0]),
        Err(rustix::io::Errno::BADF)
    );
    File::from(out).write_all(b"ok").expect("w");
    s.clear();
    File::from(r).read_to_string(&mut s).expect("r");
    assert_eq!(s, "ok");
    drop(p);
    assert!(wire::receive(&c).expect("eof").is_none());

    let (mut bp, bc) = UnixStream::pair().expect("s");
    bp.write_all(&[255]).expect("w");
    assert!(wire::receive(&bc).is_err() && Operation::parse(0).is_err());

    let mut bytes = Vec::new();
    Response {
        png: b"p".to_vec(),
        metadata: b"m".to_vec(),
    }
    .write(&mut bytes)
    .expect("enc");
    assert!(Response::read(&mut &bytes[..3]).is_err());
    assert!(Response::read(&mut [255; 8].as_slice()).is_err());
    let dec = Response::read(&mut bytes.as_slice()).expect("dec");
    assert!(dec.png == b"p" && dec.metadata == b"m");

    let (mut r, mut w) = pipe();
    let cancel = Cancellation::default();
    let mut dr = DeadlineReader {
        reader: &mut r,
        deadline: Instant::now() + Duration::from_millis(5),
        cancellation: &cancel,
    };
    assert_eq!(
        dr.read(&mut [0]).expect_err("to").kind(),
        io::ErrorKind::TimedOut
    );
    w.write_all(b"x").expect("w");
    assert_eq!(
        dr.read(&mut [0]).expect_err("exp").kind(),
        io::ErrorKind::TimedOut
    );

    let (mut r2, _w2) = pipe();
    let flag = cancel.clone();
    let t = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(20));
        flag.cancel();
    });
    let mut dr = DeadlineReader {
        reader: &mut r2,
        deadline: Instant::now() + Duration::from_secs(60),
        cancellation: &cancel,
    };
    assert_eq!(
        dr.read(&mut [0]).expect_err("c").to_string(),
        "Browser request cancelled"
    );
    t.join().expect("j");

    let fifo = dir.path().join("fifo");
    rustix::fs::mknodat(
        rustix::fs::CWD,
        &fifo,
        rustix::fs::FileType::Fifo,
        rustix::fs::Mode::RUSR,
        0,
    )
    .expect("fifo");
    assert!(open_source(&fifo).is_err() && open_source(dir.path()).is_err());
    assert!(open_source(Path::new("/dev/null")).is_err());
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(&path, &link).expect("sym");
    s.clear();
    open_source(&link)
        .expect("sym")
        .read_to_string(&mut s)
        .expect("r");
    assert_eq!(s, "new");

    assert_eq!(
        worker::probe_status(&Err(io::Error::from_raw_os_error(libc::EPERM))),
        worker::PROBE_RESTRICTED
    );
    assert_eq!(
        read_readiness(&mut &[wire::NAMESPACES_RESTRICTED][..]).ok(),
        Some(Readiness::NamespacesRestricted)
    );
    assert!(
        check_input_size(
            Operation::AppImage,
            super::super::MAX_RASTER_INPUT_BYTES + 1,
            false
        )
        .is_ok()
    );

    let b = std::sync::Barrier::new(2);
    std::thread::scope(|sc| {
        sc.spawn(|| {
            b.wait();
            b.wait();
        });
        b.wait();
        let res = process::fork();
        b.wait();
        assert!(res.is_err());
    });
}

#[test]
fn cache_pool_fairness_expiry_and_fencing() {
    let dir = tempfile::tempdir().expect("dir");
    let f = dir.path().join("f");
    std::fs::write(&f, b"1").expect("1");
    let thumbs = Mutex::new(Cache::default());
    let k1 = FileKey::read(&f, &File::open(&f).expect("o")).expect("k1");
    let g1 = cache_entry(&thumbs, k1, Operation::Image);
    std::fs::rename(&f, dir.path().join("old")).expect("mv");
    std::fs::write(&f, b"2").expect("2");
    let k2 = FileKey::read(&f, &File::open(&f).expect("o")).expect("k2");
    let g2 = cache_entry(&thumbs, k2.clone(), Operation::Image);
    assert!(!Arc::ptr_eq(&g1, &g2));
    assert!(!Arc::ptr_eq(
        &cache_entry(&thumbs, k2, Operation::PreviewImage),
        &g2
    ));

    let now = Instant::now();
    let mut c = Cache::new(100);
    for (id, sz) in [(1, 60), (2, 60), (3, 150)] {
        let e = c.acquire_entry((key(id), Operation::PreviewImage), now);
        c.record_usage(&e, sz, now);
    }
    assert!(c.entries.len() == 1 && c.byte_count == 60 && c.entries[0].key.0 == key(2));
    let _fresh = c.acquire_entry((key(11), Operation::PreviewImage), now + CACHE_TTL);
    assert!(c.entries.len() == 1 && c.byte_count == 0);

    let active = acquire_cache_entry(&preview_pool().cache, key(21), Operation::PreviewImage).0;
    let idle = acquire_cache_entry(&preview_pool().cache, key(20), Operation::PreviewImage).0;
    drop(idle);
    clear_preview_cache();
    {
        let g = preview_pool().cache.lock().expect("c");
        assert!(g.entries.iter().all(|s| s.key.0 != key(20)));
        assert!(g.entries.iter().any(|s| Arc::ptr_eq(&s.entry, &active)));
    }
    drop(active);
    clear_preview_cache();

    let cancelled = Cancellation::default();
    cancelled.cancel();
    let empty = test_pool(2, &[], DEFAULT_WORKER_IDLE_TIMEOUT);
    assert!(empty.acquire(Operation::Image, &cancelled).is_err());
    assert_eq!(empty.state.lock().expect("p").count, 0);

    let pool = test_pool(3, &[now, now, now], DEFAULT_WORKER_IDLE_TIMEOUT);
    let cancel = Cancellation::default();
    let l1 = pool.acquire(Operation::Image, &cancel).expect("l1");
    let l2 = pool.acquire(Operation::Image, &cancel).expect("l2");
    pool.set_limit(1);
    assert_eq!(pool.retire_idle(now), 1);
    drop(l1);
    std::thread::scope(|s| {
        let (tx, rx) = std::sync::mpsc::channel();
        let (p, c) = (&pool, &cancel);
        s.spawn(move || {
            if let Ok(l) = p.acquire(Operation::Image, c) {
                let _ = tx.send(());
                drop(l);
            }
        });
        wait_until(&cancel, || {
            pool.state.lock().expect("p").thumbnail_waiters == 1
        });
        assert!(rx.try_recv().is_err());
        pool.set_limit(2);
        let res = rx.recv_timeout(Duration::from_secs(5));
        cancel.cancel();
        res.expect("admitted");
    });
    pool.set_limit(1);
    drop(l2);
    assert_eq!(pool.retire_idle(now), 1);

    let fair = test_pool(1, &[now], DEFAULT_WORKER_IDLE_TIMEOUT);
    let cancel = Cancellation::default();
    let hold = fair.acquire(Operation::Image, &cancel).expect("h");
    std::thread::scope(|s| {
        let (tx, rx) = std::sync::mpsc::channel();
        let (fp, fc) = (&fair, &cancel);
        for op in [Operation::Image; 6]
            .into_iter()
            .chain([Operation::MediaMetadata; 2])
        {
            let tx = tx.clone();
            s.spawn(move || {
                if let Ok(l) = fp.acquire(op, fc) {
                    tx.send(op).expect("tx");
                    drop(l);
                }
            });
        }
        wait_until(&cancel, || {
            let st = fair.state.lock().expect("p");
            st.thumbnail_waiters == 6 && st.metadata_waiters == 2
        });
        drop(hold);
        let ord: Vec<_> = (0..8)
            .map(|_| rx.recv_timeout(Duration::from_secs(5)).expect("rx"))
            .collect();
        assert_eq!(
            &ord[..4],
            &[
                Operation::Image,
                Operation::Image,
                Operation::Image,
                Operation::MediaMetadata
            ]
        );
    });

    let to = configured_idle_timeout(Some("10"));
    let exp = test_pool(2, &[now, now + Duration::from_secs(5)], to);
    assert_eq!(exp.next_expiration(now), Some(to));
    assert_eq!(exp.retire_idle(now + Duration::from_secs(9)), 0);
    assert_eq!(exp.retire_idle(now + to), 1);
    assert_eq!(exp.retire_idle(now + Duration::from_secs(15)), 1);

    use crate::services::file_activity;
    let clip = dir.path().join("clip.mp4");
    std::fs::write(&clip, b"c").expect("w");
    let fpool = test_pool(1, &[], DEFAULT_WORKER_IDLE_TIMEOUT);
    let ck = FileKey::read(&clip, &File::open(&clip).expect("o")).expect("k");
    let gate = cache_entry(&fpool.cache, ck, Operation::MediaMetadata);
    let act = file_activity::begin(file_activity::OperationScope::default());
    for (stopped, exp) in [
        (true, file_activity::HELD_FOR_OPERATION),
        (false, "Browser request cancelled"),
    ] {
        let guard = gate.lock().expect("l");
        let c = Cancellation::default();
        let err = std::thread::scope(|s| {
            let w = s.spawn(|| request(&fpool, &clip, Operation::MediaMetadata, &c));
            while Arc::strong_count(&gate) < 3 && !w.is_finished() {
                std::thread::sleep(Duration::from_millis(1));
            }
            if stopped {
                act.fence([clip.clone()]).stop_reads();
            } else {
                c.cancel();
            }
            w.join().expect("j").err()
        });
        drop(guard);
        assert_eq!(err.as_deref(), Some(exp));
    }
}

#[test]
fn decoder_cannot_reopen_or_mutate_a_read_only_source_descriptor() {
    const CHILD: &str = "STRATA_BROWSER_PROTECTION_TEST";
    const SOURCE: &str = "P3\n2 2\n255\n0 255 0 0 255 0 0 255 0 0 255 0\n";
    if std::env::var_os(CHILD).is_some() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = std::env::temp_dir();
        worker::restrict_mutations().expect("seccomp");
        worker::protect_input(&[tmp.to_str().expect("tmp"), "/dev/null"]).expect("landlock");
        let file = File::from(rustix::io::dup(std::io::stdin()).expect("fd"));
        assert_eq!(
            rustix::fs::ioctl_getflags(&file),
            Err(rustix::io::Errno::NOSYS)
        );
        assert!(
            file.set_permissions(std::fs::Permissions::from_mode(0o777))
                .is_err()
        );
        // SAFETY: stdin is open and the empty path is NUL-terminated.
        #[expect(unsafe_code, reason = "No safe wrapper exposes fchmodat2 directly")]
        let res = unsafe {
            libc::syscall(
                worker::SYS_FCHMODAT2,
                libc::STDIN_FILENO,
                c"".as_ptr(),
                0o777 as libc::mode_t,
                libc::AT_EMPTY_PATH,
            )
        };
        assert_eq!(res, -1);
        assert_eq!(
            std::io::Error::last_os_error().raw_os_error(),
            Some(libc::ENOSYS)
        );
        assert!(
            file.set_modified(std::time::SystemTime::UNIX_EPOCH)
                .is_err()
        );
        for trunc in [false, true] {
            assert!(
                std::fs::OpenOptions::new()
                    .write(true)
                    .truncate(trunc)
                    .open("/proc/self/fd/0")
                    .is_err()
            );
        }
        let src = std::fs::read_link("/proc/self/fd/0").expect("src");
        assert!(std::fs::remove_file(&src).is_err());
        assert!(std::os::unix::fs::symlink(&src, src.with_extension("esc")).is_err());
        let mut content = String::new();
        (&file).read_to_string(&mut content).expect("r");
        assert_eq!(content, SOURCE);
        std::fs::write(tmp.join("out"), b"ok").expect("w");

        let tid = std::fs::read_link("/proc/thread-self").expect("tid");
        let input = PathBuf::from("/proc").join(tid).join("fd/0");
        let resp = crate::sandbox_helper::browser_render(&input, Operation::Image);
        assert!(super::super::valid_output(
            ParseOperation::ThumbnailImage,
            &resp.png
        ));
        return;
    }
    if !worker::supported() {
        assert!(matches!(Worker::spawn().expect("legacy"), Worker::OneShot));
        return;
    }
    let src = tempfile::NamedTempFile::new().expect("src");
    let scratch = tempfile::tempdir().expect("scratch");
    std::fs::write(src.path(), SOURCE).expect("w");
    let before = src.as_file().metadata().expect("m");
    let mut cmd = std::process::Command::new(std::env::current_exe().expect("exe"));
    cmd.args([
        "--exact",
        "sandbox::browser::tests::decoder_cannot_reopen_or_mutate_a_read_only_source_descriptor",
        "--nocapture",
    ])
    .envs([(CHILD, "1"), ("PATH", "/usr/bin"), ("HOME", "/nonexistent")])
    .env("TMPDIR", scratch.path())
    .env("XDG_CACHE_HOME", scratch.path().join("cache"))
    .stdin(Stdio::from(File::open(src.path()).expect("o")));
    for k in [
        "DISPLAY",
        "WAYLAND_DISPLAY",
        "DBUS_SESSION_BUS_ADDRESS",
        "XDG_RUNTIME_DIR",
    ] {
        cmd.env_remove(k);
    }
    let out = cmd.output().expect("child");
    assert!(
        out.status.success(),
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let after = src.as_file().metadata().expect("m");
    assert!(before.mode() == after.mode() && before.mtime() == after.mtime());
    assert_eq!(std::fs::read(src.path()).expect("r"), SOURCE.as_bytes());
}
