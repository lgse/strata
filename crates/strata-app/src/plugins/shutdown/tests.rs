// SPDX-License-Identifier: MIT

use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use super::join_within;

const PATIENCE: Duration = Duration::from_secs(20);

fn returns_in_time(workers: Vec<thread::JoinHandle<()>>, grace: Duration) -> bool {
    let (returned, wait) = mpsc::channel();
    thread::spawn(move || {
        join_within(workers, grace);
        let _ = returned.send(());
    });
    wait.recv_timeout(PATIENCE).is_ok()
}

#[test]
fn quitting_waits_for_the_grace_period_at_most_and_not_at_all_for_finished_workers() {
    let (release, stalled) = mpsc::channel::<()>();
    let stuck = thread::spawn(move || {
        let _ = stalled.recv();
    });
    assert!(
        returns_in_time(vec![stuck, thread::spawn(|| {})], Duration::from_millis(20)),
        "a worker that never returns held up quitting"
    );
    drop(release);

    assert!(
        returns_in_time(vec![thread::spawn(|| {})], PATIENCE * 10),
        "finished workers were waited on for the whole grace period"
    );
}
