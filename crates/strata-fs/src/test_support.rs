// SPDX-License-Identifier: MIT

//! Test helpers for code that drives the file operations and the browser's state.

pub mod operations;

pub use strata_test_support::*;

pub fn assert_fifo_does_not_block(fifo: &std::path::Path, read: impl FnOnce() + Send + 'static) {
    rustix::fs::mknodat(
        rustix::fs::CWD,
        fifo,
        rustix::fs::FileType::Fifo,
        rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR,
        0,
    )
    .expect("make the FIFO");
    let (done, finished) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        read();
        let _ = done.send(());
    });
    let outcome = finished.recv_timeout(std::time::Duration::from_secs(5));
    if outcome.is_err() {
        // A writer lets the stuck reader finish.
        let _ = std::fs::OpenOptions::new().write(true).open(fifo);
    }
    assert!(
        outcome.is_ok(),
        "blocked reading the FIFO {}",
        fifo.display()
    );
}

pub fn isolated_test(name: &str, run: impl FnOnce()) {
    strata_test_support::isolated_test(
        name,
        std::iter::empty::<(&str, &str)>(),
        || {
            crate::adapters::mount_watch::start();
            crate::util::ui_thread::mark();
            true
        },
        run,
    );
}
