// SPDX-License-Identifier: MIT

use std::{
    ffi::CString,
    fs::{File, OpenOptions},
    os::fd::AsRawFd,
    sync::{Arc, atomic::AtomicBool, mpsc},
    time::{Duration, Instant},
};

use super::{NAMES, Watched, describe, watch};

fn call(name: &str, args: &[u64]) -> String {
    let num = NAMES
        .iter()
        .find_map(|(n, k)| (*k == name).then_some(*n))
        .expect("ok");
    let mut line = num.to_string();
    for i in 0..6 {
        line.push_str(&format!(" {:#x}", args.get(i).copied().unwrap_or(0)));
    }
    line + " 0x7ffc0000 0x7f0000000"
}

#[test]
fn blocked_ui_thread_reports_stall_and_recovery() {
    let folder = tempfile::tempdir().expect("ok");
    let fifo = folder.path().join("fifo");
    let mode = rustix::fs::Mode::from_raw_mode(0o600);
    rustix::fs::mknodat(rustix::fs::CWD, &fifo, rustix::fs::FileType::Fifo, mode, 0).expect("ok");
    let _serial = strata_test_support::ASYNC_MAIN_CONTEXT_DEFAULT
        .lock()
        .expect("ok");
    let context = glib::MainContext::default();
    let stopped = Arc::new(AtomicBool::new(false));
    let (lines, reported) = mpsc::channel();
    let limit = Duration::from_millis(500);
    let watched = Watched {
        context: context.clone(),
        thread: rustix::thread::gettid().as_raw_nonzero().get(),
        limit,
    };
    watch(watched, stopped.clone(), move |line| {
        let _ = lines.send(line);
    })
    .expect("ok");

    let until = Instant::now() + limit * 2;
    while Instant::now() < until {
        context.iteration(false);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(reported.try_recv().ok(), None);

    let fifo_w = fifo.clone();
    let writer = std::thread::spawn(move || {
        let stall = reported.recv_timeout(Duration::from_secs(10));
        let _w = OpenOptions::new().write(true).open(&fifo_w).expect("ok");
        (stall, reported)
    });
    let _reader = File::open(&fifo).expect("ok");
    let (stall, reported) = writer.join().expect("ok");
    let stall = stall.expect("ok");
    assert!(stall.starts_with("UI thread stalled "), "{stall}");
    assert!(
        stall.contains(&format!("ms in openat({fifo:?}) wchan=")),
        "{stall}"
    );

    let deadline = Instant::now() + Duration::from_secs(10);
    let mut ran_again = false;
    while Instant::now() <= deadline {
        context.iteration(false);
        if reported
            .recv_timeout(Duration::from_millis(10))
            .is_ok_and(|l| l.starts_with("UI thread ran again after "))
        {
            ran_again = true;
            break;
        }
    }
    stopped.store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(ran_again);
}

#[test]
fn describe_resolves_fd_and_dirfd_paths() {
    let folder = tempfile::tempdir().expect("ok");
    let opened = File::open(folder.path()).expect("ok");
    let fp = folder.path().join("file");
    let file = File::create(&fp).expect("ok");
    let (child, empty) = (
        CString::new("child").expect("ok"),
        CString::new("").expect("ok"),
    );
    let mut polled = [0_u8; 8];
    polled[..4].copy_from_slice(&file.as_raw_fd().to_ne_bytes());
    let (dfd, ffd) = (opened.as_raw_fd() as u64, file.as_raw_fd() as u64);

    for (line, expected) in [
        (
            call("openat", &[dfd, child.as_ptr() as u64]),
            format!("in openat({:?})", folder.path().join("child")),
        ),
        (
            call("statx", &[ffd, empty.as_ptr() as u64, 0x1000]),
            format!("in statx({fp:?})"),
        ),
        (call("fsync", &[ffd]), format!("in fsync({fp:?})")),
        (
            call("ppoll", &[polled.as_ptr() as u64, 1]),
            format!("in ppoll({fp:?})"),
        ),
        ("running".into(), "while running code".into()),
    ] {
        assert_eq!(describe(&line), expected, "{line}");
    }
}
