// SPDX-License-Identifier: MIT

use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

#[cfg(test)]
mod tests;

/// Long enough for a plugin's close hook, short enough to go unnoticed when quitting.
pub(super) const GRACE: Duration = Duration::from_millis(500);

const POLL: Duration = Duration::from_millis(5);

/// Waits for the workers, then leaves the stragglers to die with the process. A worker blocked in
/// a filesystem call on a stalled mount never returns: joining it would keep a windowless process
/// alive, still holding the single-instance name.
pub(super) fn join_within(workers: impl IntoIterator<Item = JoinHandle<()>>, grace: Duration) {
    let deadline = Instant::now() + grace;
    let mut running: Vec<_> = workers.into_iter().collect();
    loop {
        running.retain(|worker| !worker.is_finished());
        if running.is_empty() || Instant::now() >= deadline {
            return;
        }
        thread::sleep(POLL);
    }
}
