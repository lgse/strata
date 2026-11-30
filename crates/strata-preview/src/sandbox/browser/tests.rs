// SPDX-License-Identifier: MIT

use std::{
    io::{Read, Write},
    os::fd::AsFd,
};

use super::*;

#[test]
fn descriptor_transport_preserves_the_open_file_not_its_replacement() {
    let directory = tempfile::tempdir().expect("fixture");
    let path = directory.path().join("input");
    std::fs::write(&path, b"original").expect("input");
    let input = File::open(&path).expect("open");
    let (parent, child) = UnixStream::pair().expect("socket");
    let (read, write) =
        rustix::pipe::pipe_with(rustix::pipe::PipeFlags::CLOEXEC).expect("reply pipe");
    wire::send(&parent, &input, &write, Operation::Image).expect("send");
    drop(write);
    std::fs::remove_file(&path).expect("unlink");
    std::fs::write(&path, b"replacement").expect("replacement");
    let (operation, fd, output) = wire::receive(&child).expect("receive").expect("request");
    assert_eq!(operation, Operation::Image);
    assert!(
        rustix::io::fcntl_getfd(fd.as_fd())
            .expect("flags")
            .contains(rustix::io::FdFlags::CLOEXEC)
    );
    let mut value = String::new();
    File::from(fd).read_to_string(&mut value).expect("read");
    assert_eq!(value, "original");
    assert_eq!(
        rustix::io::read(&output, &mut [0]),
        Err(rustix::io::Errno::BADF)
    );
    File::from(output).write_all(b"reply").expect("reply");
    let mut reply = String::new();
    File::from(read)
        .read_to_string(&mut reply)
        .expect("one-way reply");
    assert_eq!(reply, "reply");
    drop(parent);
    assert!(wire::receive(&child).expect("EOF").is_none());
}

#[test]
fn descriptor_transport_rejects_missing_descriptors_and_unknown_operations() {
    for operation in [1, 255] {
        let (mut parent, child) = UnixStream::pair().expect("socket");
        parent.write_all(&[operation]).expect("send");
        assert!(wire::receive(&child).is_err());
    }
    assert!(Operation::parse(0).is_err());
}

#[test]
fn response_transport_bounds_allocations_and_rejects_truncation() {
    let response = Response {
        png: b"thumbnail".to_vec(),
        metadata: b"details".to_vec(),
    };
    let mut bytes = Vec::new();
    response.write(&mut bytes).expect("encode");
    for end in 0..bytes.len() {
        assert!(Response::read(&mut &bytes[..end]).is_err());
    }
    let decoded = Response::read(&mut bytes.as_slice()).expect("decode");
    assert_eq!(decoded.png, response.png);
    assert_eq!(decoded.metadata, response.metadata);
    assert!(Response::read(&mut [255; 8].as_slice()).is_err());
}

#[test]
fn reply_reads_obey_the_absolute_deadline_even_with_a_live_writer() {
    let (read, write) = rustix::pipe::pipe_with(rustix::pipe::PipeFlags::CLOEXEC).expect("pipe");
    let mut read = File::from(read);
    let mut write = File::from(write);
    let mut reader = DeadlineReader {
        reader: &mut read,
        deadline: Instant::now() + Duration::from_millis(5),
        cancellation: &Cancellation::default(),
    };
    assert_eq!(
        reader
            .read(&mut [0])
            .expect_err("idle writer times out")
            .kind(),
        io::ErrorKind::TimedOut
    );
    write.write_all(b"late").expect("late bytes");
    assert_eq!(
        reader
            .read(&mut [0])
            .expect_err("late data cannot renew the deadline")
            .kind(),
        io::ErrorKind::TimedOut
    );
}

#[test]
fn cancelled_reply_read_releases_the_worker_before_the_deadline() {
    let (read, _write) = rustix::pipe::pipe_with(rustix::pipe::PipeFlags::CLOEXEC).expect("pipe");
    let mut read = File::from(read);
    let cancellation = Cancellation::default();
    let flag = cancellation.clone();
    let canceller = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(50));
        flag.cancel();
    });
    let started = Instant::now();
    let mut reader = DeadlineReader {
        reader: &mut read,
        deadline: Instant::now() + Duration::from_secs(60),
        cancellation: &cancellation,
    };
    assert_eq!(
        reader
            .read(&mut [0])
            .expect_err("cancelled read")
            .to_string(),
        "Browser request cancelled"
    );
    assert!(started.elapsed() < Duration::from_secs(10));
    canceller.join().expect("canceller");
}

#[test]
fn preview_renders_do_not_evict_thumbnail_cache_entries() {
    fn key(index: u64) -> FileKey {
        FileKey {
            path: PathBuf::from(format!("/fixture/{index}")),
            device: 0,
            inode: index,
            size: 1,
            modified: (0, 0),
            changed: (0, 0),
        }
    }
    let thumbnails = Mutex::new(Cache::default());
    let previews = Mutex::new(Cache::default());
    let thumbnail = cache_entry(&thumbnails, key(0), Operation::Image);
    for index in 1..=(CACHE_ENTRIES as u64 + 1) {
        cache_entry(&previews, key(index), Operation::PreviewImage);
    }
    assert!(Arc::ptr_eq(
        &thumbnail,
        &cache_entry(&thumbnails, key(0), Operation::Image)
    ));
}

#[test]
fn worker_limit_updates_thumbnail_and_preview_pools() {
    let original = worker_limit();
    set_worker_limit(7);
    assert_eq!(pool().limit.load(Ordering::Relaxed), 7);
    assert_eq!(preview_pool().limit.load(Ordering::Relaxed), 7);
    set_worker_limit(original);
}

#[test]
fn source_admission_rejects_special_files_and_follows_regular_symlinks() {
    let directory = tempfile::tempdir().expect("fixture");
    let fifo = directory.path().join("fifo");
    rustix::fs::mknodat(
        rustix::fs::CWD,
        &fifo,
        rustix::fs::FileType::Fifo,
        rustix::fs::Mode::RUSR,
        0,
    )
    .expect("FIFO");
    assert!(open_source(&fifo).is_err());
    assert!(open_source(directory.path()).is_err());
    assert!(open_source(Path::new("/dev/null")).is_err());
    let path = directory.path().join("regular");
    std::fs::write(&path, b"source").expect("source");
    let link = directory.path().join("link");
    std::os::unix::fs::symlink(&path, &link).expect("link");
    let mut value = String::new();
    open_source(&link)
        .expect("regular symlink")
        .read_to_string(&mut value)
        .expect("read");
    assert_eq!(value, "source");
}

#[test]
fn file_versions_invalidate_cached_work_after_replacement() {
    let directory = tempfile::tempdir().expect("fixture");
    let path = directory.path().join("file");
    std::fs::write(&path, b"one").expect("source");
    let first = FileKey::read(&path, &File::open(&path).expect("open")).expect("version");
    let cache = Mutex::new(Cache::default());
    let gate = cache_entry(&cache, first.clone(), Operation::Image);
    assert!(Arc::ptr_eq(
        &gate,
        &cache_entry(&cache, first, Operation::Image)
    ));
    std::fs::rename(&path, directory.path().join("old")).expect("move");
    std::fs::write(&path, b"two").expect("replacement");
    let second = FileKey::read(&path, &File::open(&path).expect("open")).expect("version");
    assert!(!Arc::ptr_eq(
        &gate,
        &cache_entry(&cache, second.clone(), Operation::Image)
    ));
    assert!(!Arc::ptr_eq(
        &cache_entry(&cache, second.clone(), Operation::PreviewImage),
        &cache_entry(&cache, second, Operation::Image)
    ));
}

#[test]
fn cancelled_admission_never_starts_a_worker_or_strands_a_waiter() {
    let pool = Pool {
        state: Mutex::default(),
        changed: Condvar::new(),
        limit: AtomicUsize::new(2),
        idle_timeout: DEFAULT_WORKER_IDLE_TIMEOUT,
        cache: Mutex::default(),
    };
    let cancellation = Cancellation::default();
    cancellation.cancel();
    assert!(
        metadata(
            Path::new("/never-open-a-cancelled-input"),
            true,
            &cancellation
        )
        .is_err()
    );
    for operation in [Operation::Image, Operation::MediaMetadata] {
        assert!(pool.acquire(operation, &cancellation).is_err());
        let state = pool.state.lock().expect("pool");
        assert_eq!(state.count, 0);
        assert_eq!(state.thumbnail_waiters, 0);
        assert_eq!(state.metadata_waiters, 0);
        assert_eq!(state.metadata_running, 0);
        assert_eq!(state.slow_running, 0);
    }
}

#[test]
fn a_request_an_operation_stops_reports_the_operation_not_a_cancel() {
    use crate::services::file_activity;
    let directory = tempfile::tempdir().expect("fixture");
    let path = directory.path().join("clip.mp4");
    std::fs::write(&path, b"clip").expect("clip");
    let pool = Pool {
        state: Mutex::default(),
        changed: Condvar::new(),
        limit: AtomicUsize::new(1),
        idle_timeout: DEFAULT_WORKER_IDLE_TIMEOUT,
        cache: Mutex::default(),
    };
    let key = FileKey::read(&path, &File::open(&path).expect("open")).expect("version");
    let gate = cache_entry(&pool.cache, key, Operation::MediaMetadata);
    let activity = file_activity::begin(file_activity::OperationScope::default());
    for (row, stopped, error) in [
        (
            "stopped by a release",
            true,
            file_activity::HELD_FOR_OPERATION,
        ),
        (
            "cancelled by its caller",
            false,
            "Browser request cancelled",
        ),
    ] {
        let in_flight = gate.lock().expect("an in-flight duplicate");
        let cancellation = Cancellation::default();
        let outcome = std::thread::scope(|scope| {
            let waiting =
                scope.spawn(|| request(&pool, &path, Operation::MediaMetadata, &cancellation));
            while Arc::strong_count(&gate) < 3 && !waiting.is_finished() {
                std::thread::sleep(Duration::from_millis(1));
            }
            if stopped {
                activity.fence([path.clone()]).stop_reads();
            } else {
                cancellation.cancel();
            }
            waiting.join().expect("request thread").err()
        });
        drop(in_flight);
        assert_eq!(outcome.as_deref(), Some(error), "{row}");
    }
}

#[test]
fn resizing_preserves_busy_leases_and_wakes_waiters_for_new_capacity() {
    let pool = Pool {
        state: Mutex::new(PoolState {
            count: 3,
            idle: (0..3)
                .map(|_| IdleWorker {
                    worker: Worker::OneShot,
                    since: Instant::now(),
                })
                .collect(),
            ..Default::default()
        }),
        changed: Condvar::new(),
        limit: AtomicUsize::new(3),
        idle_timeout: DEFAULT_WORKER_IDLE_TIMEOUT,
        cache: Mutex::default(),
    };
    let cancellation = Cancellation::default();
    let first = pool
        .acquire(Operation::Image, &cancellation)
        .expect("first lease");
    let second = pool
        .acquire(Operation::Image, &cancellation)
        .expect("second lease");
    pool.set_limit(1);
    assert_eq!(pool.retire_idle(Instant::now()), 1);
    assert!(first.worker.is_some() && second.worker.is_some());
    drop(first);
    std::thread::scope(|scope| {
        let (tx, rx) = std::sync::mpsc::channel();
        let pool = &pool;
        let cancellation = &cancellation;
        scope.spawn(move || {
            if let Ok(lease) = pool.acquire(Operation::Image, cancellation) {
                let _ = tx.send(());
                drop(lease);
            }
        });
        let deadline = Instant::now() + Duration::from_secs(5);
        while pool.state.lock().expect("pool").thumbnail_waiters == 0 {
            if Instant::now() >= deadline {
                cancellation.cancel();
                panic!("request did not queue");
            }
            std::thread::yield_now();
        }
        assert!(matches!(
            rx.try_recv(),
            Err(std::sync::mpsc::TryRecvError::Empty)
        ));
        pool.set_limit(2);
        let result = rx.recv_timeout(Duration::from_secs(5));
        cancellation.cancel();
        result.expect("larger limit admits the waiting request");
    });
    pool.set_limit(1);
    drop(second);
    assert_eq!(pool.retire_idle(Instant::now()), 1);
    assert_eq!(pool.state.lock().expect("pool").count, 1);
}

#[test]
fn slow_work_preserves_capacity_for_visible_images_and_releases_its_permit() {
    let pool = Pool {
        state: Mutex::new(PoolState {
            count: 2,
            idle: (0..2)
                .map(|_| IdleWorker {
                    worker: Worker::OneShot,
                    since: Instant::now(),
                })
                .collect(),
            ..Default::default()
        }),
        changed: Condvar::new(),
        limit: AtomicUsize::new(2),
        idle_timeout: DEFAULT_WORKER_IDLE_TIMEOUT,
        cache: Mutex::default(),
    };
    let cancellation = Cancellation::default();
    let slow = pool
        .acquire(Operation::MediaMetadata, &cancellation)
        .expect("slow work");
    let image = pool
        .acquire(Operation::Image, &cancellation)
        .expect("image admission");
    assert_eq!(pool.state.lock().expect("pool").slow_running, 1);
    assert!(pool.state.lock().expect("pool").idle.is_empty());
    drop(image);
    drop(slow);
    assert_eq!(pool.state.lock().expect("pool").slow_running, 0);
    assert_eq!(pool.state.lock().expect("pool").idle.len(), 2);
}

#[test]
fn metadata_gets_a_bounded_turn_during_continuous_thumbnail_work() {
    let pool = Pool {
        state: Mutex::new(PoolState {
            count: 1,
            idle: vec![IdleWorker {
                worker: Worker::OneShot,
                since: Instant::now(),
            }],
            ..Default::default()
        }),
        changed: Condvar::new(),
        limit: AtomicUsize::new(1),
        idle_timeout: DEFAULT_WORKER_IDLE_TIMEOUT,
        cache: Mutex::default(),
    };
    let cancellation = Cancellation::default();
    let first = pool
        .acquire(Operation::Image, &cancellation)
        .expect("first thumbnail");
    std::thread::scope(|scope| {
        let (tx, rx) = std::sync::mpsc::channel();
        for operation in [Operation::Image; 6]
            .into_iter()
            .chain([Operation::MediaMetadata; 2])
        {
            let tx = tx.clone();
            let pool = &pool;
            let cancellation = &cancellation;
            scope.spawn(move || {
                if let Ok(lease) = pool.acquire(operation, cancellation) {
                    tx.send(operation).expect("admission receiver");
                    drop(lease);
                }
            });
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let state = pool.state.lock().expect("pool");
            if state.thumbnail_waiters == 6 && state.metadata_waiters == 2 {
                break;
            }
            if Instant::now() >= deadline {
                cancellation.cancel();
                panic!("workers did not queue");
            }
            drop(state);
            std::thread::yield_now();
        }
        drop(first);
        let mut order = Vec::new();
        for _ in 0..8 {
            match rx.recv_timeout(Duration::from_secs(5)) {
                Ok(operation) => order.push(operation),
                Err(error) => {
                    cancellation.cancel();
                    panic!("admissions stalled: {error}");
                }
            }
        }
        assert_eq!(&order[..3], &[Operation::Image; 3]);
        assert_eq!(order[3], Operation::MediaMetadata);
        assert_eq!(
            order.iter().filter(|op| **op == Operation::Image).count(),
            6
        );
        assert_eq!(
            order
                .iter()
                .filter(|op| **op == Operation::MediaMetadata)
                .count(),
            2
        );
    });
    let state = pool.state.lock().expect("pool");
    assert_eq!(state.metadata_running, 0);
    assert_eq!(state.metadata_waiters, 0);
    assert_eq!(state.thumbnail_waiters, 0);
}

#[test]
fn idle_expiry_releases_only_expired_workers_and_can_empty_the_pool() {
    let now = Instant::now();
    let timeout = configured_idle_timeout(Some("10"));
    let pool = Pool {
        state: Mutex::new(PoolState {
            count: 2,
            idle: [now, now + Duration::from_secs(5)]
                .into_iter()
                .map(|since| IdleWorker {
                    worker: Worker::OneShot,
                    since,
                })
                .collect(),
            ..Default::default()
        }),
        changed: Condvar::new(),
        limit: AtomicUsize::new(2),
        idle_timeout: timeout,
        cache: Mutex::default(),
    };
    assert_eq!(pool.next_expiration(now), Some(timeout));
    assert_eq!(pool.retire_idle(now + Duration::from_secs(9)), 0);
    assert_eq!(pool.retire_idle(now + timeout), 1);
    assert_eq!(pool.state.lock().expect("pool").count, 1);
    assert_eq!(
        pool.next_expiration(now + timeout),
        Some(Duration::from_secs(5))
    );
    assert_eq!(pool.retire_idle(now + Duration::from_secs(15)), 1);
    assert_eq!(pool.state.lock().expect("pool").count, 0);
    assert!(
        pool.next_expiration(now + Duration::from_secs(15))
            .is_none()
    );
}

#[test]
fn idle_expiry_never_interrupts_a_lease_and_returning_it_resets_the_deadline() {
    let timeout = Duration::from_secs(10);
    let now = Instant::now();
    let pool = Pool {
        state: Mutex::new(PoolState {
            count: 1,
            idle: vec![IdleWorker {
                worker: Worker::OneShot,
                since: now - timeout * 2,
            }],
            ..Default::default()
        }),
        changed: Condvar::new(),
        limit: AtomicUsize::new(1),
        idle_timeout: timeout,
        cache: Mutex::default(),
    };
    let lease = pool
        .acquire(Operation::MediaMetadata, &Cancellation::default())
        .expect("reused lease");
    assert_eq!(pool.retire_idle(now), 0);
    assert!(pool.next_expiration(now).is_none());
    assert_eq!(pool.state.lock().expect("pool").count, 1);
    assert_eq!(pool.state.lock().expect("pool").slow_running, 1);
    drop(lease);
    assert_eq!(
        pool.retire_idle(now),
        0,
        "returning a worker renews its idle lifetime"
    );
    assert_eq!(pool.state.lock().expect("pool").slow_running, 0);
    assert_eq!(pool.retire_idle(Instant::now() + timeout), 1);
    assert_eq!(pool.state.lock().expect("pool").count, 0);
}

#[test]
fn saturated_pool_wait_is_cancellable() {
    let pool = Pool {
        state: Mutex::new(PoolState {
            count: 2,
            ..Default::default()
        }),
        changed: Condvar::new(),
        limit: AtomicUsize::new(2),
        idle_timeout: DEFAULT_WORKER_IDLE_TIMEOUT,
        cache: Mutex::default(),
    };
    let cancellation = Cancellation::default();
    std::thread::scope(|scope| {
        let handle = scope.spawn(|| pool.acquire(Operation::Image, &cancellation).is_err());
        loop {
            if pool.state.lock().expect("pool").thumbnail_waiters == 1 {
                break;
            }
            std::thread::yield_now();
        }
        cancellation.cancel();
        pool.changed.notify_all();
        assert!(handle.join().expect("admission"));
    });
    assert_eq!(pool.state.lock().expect("pool").thumbnail_waiters, 0);
}

#[test]
fn decoder_cannot_reopen_or_mutate_a_read_only_source_descriptor() {
    const CHILD: &str = "STRATA_BROWSER_PROTECTION_TEST";
    const SOURCE: &str = "P3\n2 2\n255\n0 255 0 0 255 0 0 255 0 0 255 0\n";
    if std::env::var_os(CHILD).is_some() {
        use std::os::unix::fs::PermissionsExt;
        let writable = std::env::temp_dir();
        worker::restrict_mutations().expect("inherited mutation filter");
        worker::protect_input(&[writable.to_str().expect("scratch path"), "/dev/null"])
            .expect("input protections");
        let file = File::from(rustix::io::dup(std::io::stdin()).expect("source fd"));
        assert_eq!(
            rustix::fs::ioctl_getflags(&file),
            Err(rustix::io::Errno::NOSYS)
        );
        assert!(
            file.set_permissions(std::fs::Permissions::from_mode(0o777))
                .is_err()
        );
        // Exercise fchmodat2 directly: libc's chmod wrappers may use older syscalls.
        // SAFETY: stdin is an open descriptor and the empty path is NUL-terminated.
        #[expect(unsafe_code, reason = "No safe wrapper exposes fchmodat2 directly")]
        let result = unsafe {
            libc::syscall(
                worker::SYS_FCHMODAT2,
                libc::STDIN_FILENO,
                c"".as_ptr(),
                0o777 as libc::mode_t,
                libc::AT_EMPTY_PATH,
            )
        };
        assert_eq!(result, -1);
        assert_eq!(
            std::io::Error::last_os_error().raw_os_error(),
            Some(libc::ENOSYS)
        );
        assert!(
            file.set_modified(std::time::SystemTime::UNIX_EPOCH)
                .is_err()
        );
        for truncate in [false, true] {
            assert!(
                std::fs::OpenOptions::new()
                    .write(true)
                    .truncate(truncate)
                    .open("/proc/self/fd/0")
                    .is_err()
            );
        }
        let source = std::fs::read_link("/proc/self/fd/0").expect("source location");
        assert!(std::fs::remove_file(&source).is_err());
        assert!(std::os::unix::fs::symlink(&source, source.with_extension("escape")).is_err());
        let mut contents = String::new();
        (&file)
            .read_to_string(&mut contents)
            .expect("source remains readable");
        assert_eq!(contents, SOURCE);
        std::fs::write(writable.join("output"), b"decoder output")
            .expect("private writes permitted");
        let decoded = gdk_pixbuf::Pixbuf::from_file(writable.join("loader.png"))
            .expect("system image loader");
        assert_eq!((decoded.width(), decoded.height()), (3, 2));
        // libtest applies the policy on its test thread, not the process leader.
        let input = PathBuf::from("/proc")
            .join(std::fs::read_link("/proc/thread-self").expect("decoder thread"))
            .join("fd/0");
        let mut response = crate::sandbox_helper::browser_render(&input, Operation::Image);
        assert!(super::super::valid_output(
            ParseOperation::ThumbnailImage,
            &response.png
        ));
        if response.metadata.is_empty() {
            response = crate::sandbox_helper::browser_render(&input, Operation::ImageMetadata);
        }
        assert_eq!(
            MediaMetadata::from_json(&response.metadata, true)
                .expect("source details")
                .dimensions,
            Some((2, 2))
        );
        return;
    }
    if !worker::supported() {
        assert!(matches!(
            Worker::spawn().expect("legacy worker"),
            Worker::OneShot
        ));
        return;
    }
    let source = tempfile::NamedTempFile::new().expect("source");
    let scratch = tempfile::tempdir().expect("decoder scratch");
    std::fs::write(source.path(), SOURCE).expect("fixture");
    let image = gdk_pixbuf::Pixbuf::new(gdk_pixbuf::Colorspace::Rgb, false, 8, 3, 2)
        .expect("fixture pixbuf");
    image.fill(0x2860_a0ff);
    image
        .savev(scratch.path().join("loader.png"), "png", &[])
        .expect("fixture image");
    let before = source.as_file().metadata().expect("metadata");
    let output = std::process::Command::new(std::env::current_exe().expect("test binary"))
        .args(["--exact", "sandbox::browser::tests::decoder_cannot_reopen_or_mutate_a_read_only_source_descriptor", "--nocapture"])
        .env(CHILD, "1").env("TMPDIR", scratch.path()).env("PATH", "/usr/bin")
        .env("HOME", "/nonexistent").env("XDG_CACHE_HOME", scratch.path().join("cache"))
        .env_remove("DISPLAY").env_remove("WAYLAND_DISPLAY").env_remove("DBUS_SESSION_BUS_ADDRESS")
        .env_remove("XDG_RUNTIME_DIR")
        .stdin(Stdio::from(File::open(source.path()).expect("read-only input")))
        .output().expect("isolated protection test");
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let after = source.as_file().metadata().expect("metadata");
    assert_eq!(before.mode(), after.mode());
    assert_eq!(before.mtime(), after.mtime());
    assert_eq!(
        std::fs::read(source.path()).expect("source"),
        SOURCE.as_bytes()
    );
}

#[test]
fn supervisor_fork_refuses_a_multithreaded_caller() {
    let barrier = std::sync::Barrier::new(2);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            barrier.wait();
            barrier.wait();
        });
        barrier.wait();
        let result = process::fork();
        barrier.wait();
        assert!(result.is_err());
    });
}

#[test]
fn worker_configuration_is_bounded_and_invalid_values_use_the_default() {
    for (input, expected) in [
        (None, 3),
        (Some("bad"), 3),
        (Some("0"), 1),
        (Some("2"), 2),
        (Some("1000"), 16),
    ] {
        assert_eq!(configured_limit(input, 3), expected);
    }
}

#[test]
fn preview_operations_render_inside_the_decoder() {
    let directory = tempfile::tempdir().expect("fixture");
    let path = directory.path().join("icon.svg");
    std::fs::write(
        &path,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"><rect width="8" height="8" fill="#336699"/></svg>"##,
    )
    .expect("fixture");
    let cancellation = Cancellation::default();
    assert!(preview(&path, &ParseOperation::ThumbnailImage, &cancellation).is_none());
    let response = crate::sandbox_helper::browser_render(&path, Operation::PreviewImage);
    assert!(super::super::valid_output(
        ParseOperation::PreviewImage,
        &response.png
    ));
    let tex = directory.path().join("equation.tex");
    std::fs::write(&tex, "x^2").expect("fixture");
    let response = crate::sandbox_helper::browser_render(&tex, Operation::DocumentMath);
    assert!(super::super::valid_output(
        ParseOperation::DocumentMath { display: true },
        &response.png
    ));
    let mmd = directory.path().join("diagram.mmd");
    std::fs::write(&mmd, "graph TD; A-->B").expect("fixture");
    let response = crate::sandbox_helper::browser_render(&mmd, Operation::DocumentMermaid);
    assert!(super::super::valid_output(
        ParseOperation::DocumentMermaid,
        &response.png
    ));
}

#[test]
fn only_denied_namespaces_make_supervisors_report_a_restriction() {
    for (result, restricted) in [
        (Ok(()), false),
        (Err(io::Error::from_raw_os_error(libc::EPERM)), true),
        (Err(io::Error::from_raw_os_error(libc::EACCES)), true),
        (Err(io::Error::from_raw_os_error(libc::EAGAIN)), false),
        (Err(io::Error::from_raw_os_error(libc::ENOSPC)), false),
        (Err(io::Error::from_raw_os_error(libc::ENOMEM)), false),
        (Err(io::Error::other("multithreaded")), false),
    ] {
        let status = worker::probe_status(&result);
        assert_eq!(status == worker::PROBE_RESTRICTED, restricted, "{result:?}");
        assert_eq!(status == 0, result.is_ok(), "{result:?}");
    }
}

#[test]
fn only_an_explicit_restriction_byte_disables_persistent_workers() {
    for (bytes, expected) in [
        (&[wire::READY][..], Ok(Readiness::Ready)),
        (
            &[wire::NAMESPACES_RESTRICTED][..],
            Ok(Readiness::NamespacesRestricted),
        ),
        (&[][..], Err(io::ErrorKind::UnexpectedEof)),
        (&[7][..], Err(io::ErrorKind::InvalidData)),
    ] {
        assert_eq!(
            read_readiness(&mut &*bytes).map_err(|error| error.kind()),
            expected,
            "{bytes:?}"
        );
    }
}

fn synthetic_key(index: u64) -> FileKey {
    FileKey {
        path: PathBuf::from(format!("/fixture/cache-{index}.png")),
        device: 0,
        inode: index,
        size: 1,
        modified: (0, 0),
        changed: (0, 0),
    }
}

#[test]
fn browser_cache_enforces_byte_budget_and_skips_oversized_items() {
    let now = Instant::now();
    let mut cache = Cache::new(100);

    let first = cache.acquire_entry((synthetic_key(1), Operation::PreviewImage), now);
    cache.record_usage(&first, 60, now);
    drop(first);

    let second = cache.acquire_entry((synthetic_key(2), Operation::PreviewImage), now);
    cache.record_usage(&second, 60, now);
    drop(second);

    assert_eq!(
        cache.entries.len(),
        1,
        "oldest idle entry evicted for byte cap"
    );
    assert_eq!(cache.byte_count, 60);
    assert_eq!(cache.entries[0].key.0, synthetic_key(2));

    let oversized = cache.acquire_entry((synthetic_key(3), Operation::PreviewImage), now);
    cache.record_usage(&oversized, 150, now);
    drop(oversized);

    assert_eq!(
        cache.entries.len(),
        1,
        "oversized item skipped without evicting existing entry"
    );
    assert_eq!(cache.byte_count, 60);
    assert_eq!(cache.entries[0].key.0, synthetic_key(2));
}

#[test]
fn browser_cache_actively_sweeps_expired_entries_on_insert() {
    let start = Instant::now();
    let mut cache = Cache::new(1024);

    let old = cache.acquire_entry((synthetic_key(10), Operation::PreviewImage), start);
    cache.record_usage(&old, 300, start);
    drop(old);
    assert_eq!((cache.entries.len(), cache.byte_count), (1, 300));

    let after_ttl = start + CACHE_TTL;
    let fresh = cache.acquire_entry((synthetic_key(11), Operation::PreviewImage), after_ttl);
    assert_eq!(
        cache.entries.len(),
        1,
        "expired entry swept actively when inserting a different key"
    );
    assert_eq!(cache.byte_count, 0);
    cache.record_usage(&fresh, 120, after_ttl);
    drop(fresh);
    assert_eq!((cache.entries.len(), cache.byte_count), (1, 120));
    assert_eq!(cache.entries[0].key.0, synthetic_key(11));
}

#[test]
fn clear_preview_cache_drops_idle_entries_and_preserves_in_flight_gates() {
    let now = Instant::now();
    // Verify exact byte-count and emptiness invariants on an isolated cache.
    let mut local = Cache::new(1024);
    let local_idle = local.acquire_entry((synthetic_key(18), Operation::PreviewImage), now);
    local.record_usage(&local_idle, 256, now);
    drop(local_idle);
    let local_in_flight = local.acquire_entry((synthetic_key(19), Operation::PreviewImage), now);
    local.clear();
    assert_eq!(local.byte_count, 0);
    assert_eq!(local.entries.len(), 1);
    assert!(Arc::ptr_eq(&local.entries[0].entry, &local_in_flight));
    drop(local_in_flight);
    local.clear();
    assert!(local.entries.is_empty());

    // Verify clear_preview_cache() wires through to preview_pool() without asserting on
    // entries belonging to parallel tests.
    let idle = acquire_cache_entry(
        &preview_pool().cache,
        synthetic_key(20),
        Operation::PreviewImage,
    )
    .0;
    preview_pool()
        .cache
        .lock()
        .expect("preview cache")
        .record_usage(&idle, 256, now);
    drop(idle);

    let in_flight = acquire_cache_entry(
        &preview_pool().cache,
        synthetic_key(21),
        Operation::PreviewImage,
    )
    .0;

    clear_preview_cache();
    {
        let cache = preview_pool().cache.lock().expect("preview cache");
        assert!(
            cache
                .entries
                .iter()
                .all(|slot| slot.key.0 != synthetic_key(20)),
            "idle entry evicted by clear_preview_cache"
        );
        assert!(
            cache
                .entries
                .iter()
                .any(|slot| Arc::ptr_eq(&slot.entry, &in_flight)),
            "in-flight gate preserved until callers drop it"
        );
    }
    drop(in_flight);
    clear_preview_cache();
    let cache = preview_pool().cache.lock().expect("preview cache");
    assert!(
        cache
            .entries
            .iter()
            .all(|slot| slot.key.0 != synthetic_key(21)),
        "dropped gate evicted on subsequent clear_preview_cache"
    );
}

#[test]
fn appimage_thumbnails_route_through_the_browser_worker_protocol() {
    let directory = tempfile::tempdir().expect("fixture");
    let path = directory.path().join("demo.AppImage");
    std::fs::write(&path, b"placeholder").expect("fixture");

    let cancelled = Cancellation::default();
    cancelled.cancel();
    assert_eq!(
        thumbnail(&path, ParseOperation::ThumbnailAppImage, &cancelled)
            .err()
            .as_deref(),
        Some("Browser request cancelled"),
    );
    assert_eq!(
        thumbnail(&path, ParseOperation::PreviewImage, &cancelled)
            .err()
            .as_deref(),
        Some("Not a browser thumbnail operation"),
    );
    assert_eq!(
        thumbnail(
            directory.path(),
            ParseOperation::ThumbnailAppImage,
            &Cancellation::default(),
        )
        .err()
        .as_deref(),
        Some("Browser input is not a regular file"),
    );

    assert_eq!(
        Operation::parse(Operation::AppImage as u8).expect("wire operation"),
        Operation::AppImage
    );
    assert_eq!(
        parse_operation(Operation::AppImage),
        ParseOperation::ThumbnailAppImage
    );
    assert!(
        check_input_size(
            Operation::AppImage,
            super::super::MAX_RASTER_INPUT_BYTES + 1,
            false
        )
        .is_ok()
    );

    let pool = Pool {
        state: Mutex::new(PoolState {
            count: 2,
            idle: (0..2)
                .map(|_| IdleWorker {
                    worker: Worker::OneShot,
                    since: Instant::now(),
                })
                .collect(),
            ..Default::default()
        }),
        changed: Condvar::new(),
        limit: AtomicUsize::new(2),
        idle_timeout: DEFAULT_WORKER_IDLE_TIMEOUT,
        cache: Mutex::default(),
    };
    let lease = pool
        .acquire(Operation::AppImage, &Cancellation::default())
        .expect("appimage lease");
    assert_eq!(pool.state.lock().expect("pool").slow_running, 1);
    drop(lease);
    assert_eq!(pool.state.lock().expect("pool").slow_running, 0);
}

fn synthetic_appimage(path: &Path, mksquashfs: &Path, icon_bytes: &[u8]) {
    let staging = tempfile::tempdir().expect("appimage staging");
    let appdir = staging.path().join("appdir");
    std::fs::create_dir(&appdir).expect("appdir");
    std::fs::write(appdir.join(".DirIcon"), icon_bytes).expect("icon");
    let squashfs = staging.path().join("payload.sqfs");
    let status = std::process::Command::new(mksquashfs)
        .arg(&appdir)
        .arg(&squashfs)
        .args(["-noappend", "-quiet", "-no-progress"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("mksquashfs");
    assert!(status.success(), "mksquashfs failed");
    let payload = std::fs::read(&squashfs).expect("squashfs payload");

    let shoff = 0x40u64;
    let mut image = vec![0u8; shoff as usize];
    image[0..4].copy_from_slice(b"\x7fELF");
    image[4] = 2;
    image[5] = 1;
    image[0x28..0x30].copy_from_slice(&shoff.to_le_bytes());
    image[0x3a..0x3c].copy_from_slice(&64u16.to_le_bytes());
    image[0x3c..0x3e].copy_from_slice(&1u16.to_le_bytes());
    let mut section = [0u8; 64];
    section[4..8].copy_from_slice(&1u32.to_le_bytes());
    section[24..32].copy_from_slice(&0x40u64.to_le_bytes());
    section[32..40].copy_from_slice(&0x40u64.to_le_bytes());
    image.extend_from_slice(&section);
    image.extend_from_slice(&payload);
    std::fs::write(path, image).expect("write appimage");
}

fn fixture_png(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    let image = image::RgbaImage::from_pixel(width, height, image::Rgba([0x33, 0x66, 0x99, 0xff]));
    image
        .write_to(
            &mut std::io::Cursor::new(&mut bytes),
            image::ImageFormat::Png,
        )
        .expect("encode fixture PNG");
    bytes
}

#[test]
fn appimage_thumbnails_render_valid_and_reject_corrupt_inputs_in_the_decoder() {
    let directory = tempfile::tempdir().expect("fixture");
    let corrupt = directory.path().join("corrupt.AppImage");
    std::fs::write(&corrupt, b"not an ELF or SquashFS AppImage").expect("corrupt fixture");

    let corrupt_response = crate::sandbox_helper::browser_render(&corrupt, Operation::AppImage);
    assert!(corrupt_response.png.is_empty());
    assert!(corrupt_response.metadata.is_empty());

    let corrupt_output = directory.path().join("corrupt.png");
    assert!(
        crate::sandbox_helper::run(&[
            "thumbnail-appimage".into(),
            corrupt.to_string_lossy().into_owned(),
            corrupt_output.to_string_lossy().into_owned(),
            "256".into(),
            "software".into(),
        ])
        .is_err()
    );
    assert!(!corrupt_output.exists());

    let (Some(mksquashfs), Some(_unsquashfs)) = (
        super::super::sandbox_tool("mksquashfs"),
        super::super::sandbox_tool("unsquashfs"),
    ) else {
        return;
    };

    let png_icon = fixture_png(16, 16);
    let svg_icon = br##"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32"><rect width="32" height="32" fill="#336699"/></svg>"##;
    for (name, icon, expected_dims) in [
        ("png.AppImage", png_icon.as_slice(), (16, 16)),
        ("svg.AppImage", svg_icon.as_slice(), (32, 32)),
    ] {
        let appimage = directory.path().join(name);
        synthetic_appimage(&appimage, &mksquashfs, icon);

        let response = crate::sandbox_helper::browser_render(&appimage, Operation::AppImage);
        assert!(
            super::super::valid_output(ParseOperation::ThumbnailAppImage, &response.png),
            "{name}: browser_render must emit a valid bounded PNG"
        );
        let decoded = image::load_from_memory_with_format(&response.png, image::ImageFormat::Png)
            .expect("decode thumbnail PNG");
        assert_eq!((decoded.width(), decoded.height()), expected_dims, "{name}");

        let helper_output = directory.path().join(format!("{name}.png"));
        crate::sandbox_helper::run(&[
            "thumbnail-appimage".into(),
            appimage.to_string_lossy().into_owned(),
            helper_output.to_string_lossy().into_owned(),
            "256".into(),
            "software".into(),
        ])
        .expect("one-shot thumbnail-appimage helper");
        let helper_png = std::fs::read(&helper_output).expect("read helper PNG");
        assert!(super::super::valid_output(
            ParseOperation::ThumbnailAppImage,
            &helper_png
        ));
    }
}
