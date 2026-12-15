// SPDX-License-Identifier: MIT

use super::*;

/// Deleting a single-child tree nests one `Group` per level, each holding its
/// parent's `DirectoryRemoval`. A cancelled worker drops the deepest pending job, which frees
/// the whole chain recursively. A stack overflow aborts the test binary instead of failing.
#[test]
fn dropping_a_deep_single_child_removal_chain_does_not_overflow_a_worker_stack() {
    const DEPTH: usize = 100_000;
    const WORKER_STACK: usize = 2 << 20;
    let root = Arc::new(OwnedFd::from(std::fs::File::open("/").expect("open /")));
    let worker = std::thread::Builder::new()
        .stack_size(WORKER_STACK)
        .spawn(move || {
            let mut ancestor = None;
            let mut completion = None;
            for _ in 0..DEPTH {
                let guard = Arc::new(LocalDeleteGuard {
                    ancestor: ancestor.take(),
                    parent: root.clone(),
                    name: OsString::from("d"),
                    handle: root.clone(),
                    relative: Arc::from(Path::new("")),
                });
                let removal = DirectoryRemoval {
                    guard: guard.clone(),
                    completion: completion.take(),
                    deadline: Deadline::default(),
                };
                completion = Some(Group::new(1, LocalDeleteJob::RemoveDirectory(removal)));
                ancestor = Some(guard);
            }
            drop(ancestor);
            drop(completion);
        })
        .expect("spawn worker");
    assert!(worker.join().is_ok());
}
