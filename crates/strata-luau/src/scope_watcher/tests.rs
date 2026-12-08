// SPDX-License-Identifier: MIT

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use super::{ScopeWatchSpec, ScopeWatcher};

fn wait_for_ready(watcher: &mut ScopeWatcher, timeout: Duration) -> Vec<PathBuf> {
    let deadline = Instant::now() + timeout;
    loop {
        let ready = watcher.drain_ready();
        if !ready.is_empty() {
            return ready;
        }
        if Instant::now() >= deadline {
            return Vec::new();
        }
        let sleep = watcher
            .next_debounce_wait()
            .map_or(Duration::from_millis(15), |d| {
                d.clamp(Duration::from_millis(5), Duration::from_millis(25))
            });
        thread::sleep(sleep);
    }
}

#[test]
fn watches_atomic_renames_ignores_lock_files_and_catches_nested_recursive_dirs() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path().join("repo");
    let meta_dir = root.join("meta");
    let refs_dir = meta_dir.join("refs/heads");
    fs::create_dir_all(&refs_dir).expect("create dirs");
    fs::write(meta_dir.join("index"), b"v1").expect("seed index");

    let wake_hits = Arc::new(AtomicUsize::new(0));
    let wake_cb = Arc::clone(&wake_hits);
    let mut watcher = ScopeWatcher::with_config(
        Duration::from_millis(40),
        4,
        Some(Arc::new(move || {
            wake_cb.fetch_add(1, Ordering::Relaxed);
        })),
    )
    .expect("create watcher");

    watcher.watch_scope(ScopeWatchSpec {
        scope_root: root.clone(),
        non_recursive_dirs: vec![meta_dir.clone()],
        recursive_dirs: vec![refs_dir.clone()],
        match_paths: vec![meta_dir.join("index"), refs_dir.clone()],
        max_recursive_dirs: 32,
    });
    assert_eq!(watcher.active_scope_count(), 1);
    assert!(!watcher.is_degraded());

    // Writing a transient .lock file alone should NOT trigger invalidation.
    let lock_file = meta_dir.join("index.lock");
    fs::write(&lock_file, b"tmp").expect("write lock");
    thread::sleep(Duration::from_millis(90));
    assert!(
        watcher.drain_ready().is_empty(),
        "transient .lock file must not invalidate"
    );

    // Atomic rename from index.lock -> index MUST trigger invalidation.
    fs::rename(&lock_file, meta_dir.join("index")).expect("atomic rename");
    let ready = wait_for_ready(&mut watcher, Duration::from_secs(2));
    assert_eq!(ready, vec![root.clone()]);
    assert!(wake_hits.load(Ordering::Relaxed) >= 1);

    // Creating a nested subdirectory (e.g., slash-named branch) and updating inside it triggers invalidation.
    let nested = refs_dir.join("feat");
    fs::create_dir_all(&nested).expect("nested dir");
    fs::write(nested.join("my-branch"), b"abc123").expect("write branch");
    let ready2 = wait_for_ready(&mut watcher, Duration::from_secs(2));
    assert_eq!(ready2, vec![root.clone()]);

    // Subsequent writes inside the newly created nested subdir are also watched dynamically.
    thread::sleep(Duration::from_millis(60));
    let _ = watcher.drain_ready();
    fs::write(nested.join("my-branch"), b"def456").expect("update branch");
    let ready3 = wait_for_ready(&mut watcher, Duration::from_secs(2));
    assert_eq!(ready3, vec![root]);
}

#[test]
fn enforces_lru_root_cap_recursive_dir_cap_and_shared_dir_refcounting() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let shared_dir = tmp.path().join("shared");
    fs::create_dir_all(&shared_dir).expect("shared");
    let r1 = tmp.path().join("r1");
    let r2 = tmp.path().join("r2");
    let r3 = tmp.path().join("r3");
    for d in [&r1, &r2, &r3] {
        fs::create_dir_all(d).expect("root");
    }

    let mut watcher =
        ScopeWatcher::with_config(Duration::from_millis(30), 2, None).expect("watcher");
    watcher.watch_scope(ScopeWatchSpec {
        scope_root: r1.clone(),
        non_recursive_dirs: vec![shared_dir.clone()],
        recursive_dirs: Vec::new(),
        match_paths: vec![shared_dir.join("HEAD")],
        max_recursive_dirs: 8,
    });
    watcher.watch_scope(ScopeWatchSpec {
        scope_root: r2.clone(),
        non_recursive_dirs: vec![shared_dir.clone()],
        recursive_dirs: Vec::new(),
        match_paths: vec![shared_dir.join("HEAD")],
        max_recursive_dirs: 8,
    });
    assert_eq!(watcher.active_scope_count(), 2);

    // Adding r3 evicts LRU r1 (while keeping shared_dir watched for r2).
    watcher.watch_scope(ScopeWatchSpec {
        scope_root: r3.clone(),
        non_recursive_dirs: vec![r3.clone()],
        recursive_dirs: Vec::new(),
        match_paths: vec![r3.join("flag")],
        max_recursive_dirs: 8,
    });
    assert_eq!(watcher.active_scope_count(), 2);
    assert!(!watcher.is_watching(&r1));
    assert!(watcher.is_watching(&r2));
    assert!(watcher.is_watching(&r3));
    assert!(watcher.is_degraded());

    // shared_dir is still watched via r2 even after r1 was evicted.
    fs::write(shared_dir.join("HEAD"), b"ref: refs/heads/main").expect("write head");
    let ready = wait_for_ready(&mut watcher, Duration::from_secs(2));
    assert_eq!(ready, vec![r2.clone()]);

    // Recursive directory cap marks degraded without erroring.
    let deep_root = tmp.path().join("deep");
    let tree = deep_root.join("tree");
    for name in ["a", "b", "c", "d"] {
        fs::create_dir_all(tree.join(name)).expect("subdir");
    }
    let mut capped =
        ScopeWatcher::with_config(Duration::from_millis(30), 4, None).expect("capped watcher");
    capped.watch_scope(ScopeWatchSpec {
        scope_root: deep_root.clone(),
        non_recursive_dirs: Vec::new(),
        recursive_dirs: vec![tree],
        match_paths: vec![deep_root.join("tree")],
        max_recursive_dirs: 2,
    });
    assert!(capped.is_watching(&deep_root));
    assert!(capped.is_degraded());

    // sync_scopes removes stale scopes immediately.
    capped.sync_scopes(Vec::new());
    assert_eq!(capped.active_scope_count(), 0);
}

#[test]
fn duplicate_non_recursive_dirs_do_not_leak_watch_refcounts() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path().join("repo");
    let meta_dir = root.join("meta");
    fs::create_dir_all(&meta_dir).expect("create dirs");

    let mut watcher =
        ScopeWatcher::with_config(Duration::from_millis(30), 4, None).expect("watcher");
    watcher.watch_scope(ScopeWatchSpec {
        scope_root: root.clone(),
        non_recursive_dirs: vec![meta_dir.clone(), meta_dir.clone()],
        recursive_dirs: Vec::new(),
        match_paths: vec![meta_dir.join("HEAD")],
        max_recursive_dirs: 8,
    });
    assert_eq!(watcher.dir_refcounts.get(&meta_dir), Some(&1));

    watcher.unwatch_scope(&root);
    assert!(
        watcher.dir_refcounts.is_empty(),
        "unwatch_scope must release all refcounts without leaking duplicates"
    );
}

#[test]
fn explicit_lock_match_path_triggers_while_prefix_sibling_lock_files_stay_ignored() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path().join("repo");
    let watched_dir = root.join("watched");
    let exact_lock = root.join("Cargo.lock");
    fs::create_dir_all(&watched_dir).expect("create watched dir");

    let mut watcher =
        ScopeWatcher::with_config(Duration::from_millis(40), 4, None).expect("watcher");
    watcher.watch_scope(ScopeWatchSpec {
        scope_root: root.clone(),
        non_recursive_dirs: vec![root.clone(), watched_dir.clone()],
        recursive_dirs: Vec::new(),
        match_paths: vec![exact_lock.clone(), watched_dir.clone()],
        max_recursive_dirs: 8,
    });

    // Transient sibling .lock file matched only via directory prefix must be ignored.
    fs::write(watched_dir.join("temp.lock"), b"tmp").expect("write transient lock");
    thread::sleep(Duration::from_millis(90));
    assert!(
        watcher.drain_ready().is_empty(),
        "prefix-matched transient .lock file must remain ignored"
    );

    // Explicit exact .lock path in match_paths must trigger on direct write.
    fs::write(&exact_lock, b"version = 4\n").expect("write Cargo.lock");
    let ready = wait_for_ready(&mut watcher, Duration::from_secs(2));
    assert_eq!(ready, vec![root]);
}
