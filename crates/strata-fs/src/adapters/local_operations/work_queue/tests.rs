// SPDX-License-Identifier: MIT

use super::*;

/// A final job that completes its parent's group, as copy and delete folders do.
struct Level(Option<Arc<Group<Level>>>);

impl Job for Level {
    type Error = ();

    fn run(self, _queue: &WorkQueue<Self>) {}
    fn cancelled() -> Self::Error {}
    fn panicked() -> Self::Error {}
    fn not_started(_error: io::Error) -> Self::Error {}

    fn into_completion(self) -> Option<Arc<Group<Self>>> {
        self.0
    }
}

/// A cancelled job drops the deepest group of a single-child tree, which holds every level
/// above it. A stack overflow aborts the test binary instead of failing.
#[test]
fn dropping_a_deep_chain_of_groups_does_not_overflow_a_worker_stack() {
    const DEPTH: usize = 200_000;
    let worker = thread::Builder::new()
        .stack_size(2 << 20)
        .spawn(|| {
            let mut deepest = None;
            for _ in 0..DEPTH {
                deepest = Some(Group::new(1, Level(deepest.take())));
            }
            drop(deepest);
        })
        .expect("spawn worker");
    assert!(worker.join().is_ok());
}
