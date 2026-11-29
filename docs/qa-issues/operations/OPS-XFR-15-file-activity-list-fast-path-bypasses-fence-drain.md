---
id: OPS-XFR-15
title: "file_activity::list() fast path bypasses read registration and Fence::drained() wait"
status: fixed
severity: P1
area: operations
source_pass: pass1
category: "Rune Bug"
feature_nodes: [operations/filesystem-compatibility/open-files]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# OPS-XFR-15: `file_activity::list()` fast path bypasses read registration and `Fence::drained()` wait

## Summary

`file_activity::list(folder)` in `strata-next` skips registering a `Hold` in `REGISTRY.readers` whenever `!has_active_activity()`, returning a `Listing` holding an untracked `fs::ReadDir` file descriptor. When a subsequent Delete, Move, Rename, or Unmount erects a `Fence`, `Fence::stop_reads()` and `Fence::drained().await` observe zero registered readers and return immediately while directory descriptors remain open — risking `EBUSY` on unmount or `EACCES` / `.nfs…` / `.fuse_hidden…` leftovers.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified in `crates/strata-core/src/file_activity.rs:264-328` (`list()` returns `hold: None` when `!has_active_activity()`; `ensure_unfenced()` checks only `ACTIVE_FENCES` and runs only on the next `Iterator::next()` call) vs `crates/strata-fs/src/adapters/local_operations/release.rs:76-108` (`fence.stop_reads()` + `fence.drained().await`).

## Reproduction Steps

1. In a unit test (e.g., `crates/strata-fs/src/services/file_activity_tests.rs`), call `let listing = file_activity::list(&dir)?;` while no `Activity` or `Fence` is active.
2. Hold `listing` open without advancing its iterator (simulating a worker thread blocked inside NFS/SMB/FUSE `readdir` or parked between batches).
3. Start an operation or unmount fence covering `dir`: call `fence.stop_reads()` and await `fence.drained().await`.
4. Observe that `fence.drained().await` returns immediately even though `listing` still holds an open `fs::ReadDir` descriptor on `dir`.

## Expected vs Actual

- **Expected**: In `main` (`crates/strata-core/src/file_activity.rs:257-290`), `file_activity::list(folder)` unconditionally calls `hold_real(folder)?` before `fs::read_dir(folder)?`, so every active `Listing` (directory fills, change monitors, search walkers, media-folder scans) is registered in `REGISTRY.readers` and `Fence::stop_reads()` + `Fence::drained().await` waits up to 2 s for all open `ReadDir` descriptors under the affected path to drop before mutating, deleting, or unmounting.
- **Actual**:
  1. **Drain bypass race**: Any `Listing` opened while `!has_active_activity()` is absent from `REGISTRY.readers`, so `Fence::drained().await` sees zero readers and proceeds immediately.
  2. **Blocked/parked `ReadDir` FD stays open**: `Listing::ensure_unfenced()` (`file_activity.rs:294-314`) only checks `ACTIVE_FENCES` (not `ACTIVE_OPERATIONS`) and only executes on the next `Iterator::next()` call; a blocked `readdir` or paused worker retains the open directory FD across `rmdir`/`rename`/`unmount`.

## Root Cause

- `crates/strata-core/src/file_activity.rs:271-279`:
  ```rust
  if !has_active_activity() {
      return Ok(Listing {
          entries: Some(fs::read_dir(folder)?),
          hold: None,
          folder: Some(folder.to_path_buf()),
          stopped: false,
      });
  }
  ```
- Because `hold` is `None`, the open `fs::ReadDir` is invisible to `REGISTRY.readers`, breaking the contract depended on by `crates/strata-fs/src/adapters/local_operations/release.rs:76-108` and affecting callers in `local_files.rs:724`, `local_files/fill.rs:630`, `local_files/monitor_changes.rs:334`, `services/search/directory.rs:24`, and `preview/media/{details,audio_details}.rs`.

## Proposed Fix

- Register every `file_activity::list(folder)` call with a `Hold` in `REGISTRY.readers` before opening `fs::read_dir(folder)` (restoring `main`'s invariant; if lock contention was the motivation for the fast path, optimize the reader registry with sharded/atomic tracking rather than omitting registration).
- Add a concurrency regression test in `crates/strata-fs/src/services/file_activity_tests.rs` opening a `Listing` before any `Activity`/`Fence`, holding it across `fence.stop_reads()` + `fence.drained()`, and asserting `drained()` waits until `listing` is dropped.

## Resolution

Removed the untracked `!has_active_activity()` fast path from `file_activity::list()` in `crates/strata-core/src/file_activity.rs` so every `Listing` unconditionally acquires a `Hold` via `hold_real(folder)?` before opening `fs::read_dir(folder)` and keeps `entries` before `hold` so the directory descriptor closes before releasing the reader registration. Added regression tests in `crates/strata-core/src/file_activity/tests.rs` and updated `crates/strata-fs/src/services/file_activity_tests.rs` to verify that idle and symlinked listings mark `stopped()` on `Fence::stop_reads()` and block `Fence::drained()` until dropped.
