// SPDX-License-Identifier: MIT

use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use super::join_within;

#[test]
fn quitting_does_not_wait_for_a_worker_that_never_returns() {
    let (release, stalled) = mpsc::channel::<()>();
    let stuck = thread::spawn(move || {
        let _ = stalled.recv();
    });
    let done = thread::spawn(|| {});

    join_within([stuck, done], Duration::from_millis(20));

    drop(release);
}
