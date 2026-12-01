---
id: OPS-DND-19
title: "Carried-over main known gaps: Jobs Escape focus, 2 s stalled-mount blocker thread, and ungated Shift+Delete"
status: fixed
severity: P3
area: operations
source_pass: pass1
category: "Main Bug (Still Present)"
feature_nodes: [operations/progress/jobs, operations/trash/delete-errors, operations/delete]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# OPS-DND-19: Carried-over main known gaps: Jobs Escape focus, 2 s stalled-mount blocker thread, and ungated Shift+Delete

## Summary

Three tracked bugs / known gaps from `main` remain present unchanged in `strata-next`: (1) closing the Jobs dashboard with `Escape` while rows exist returns focus to the footer `"jobs"` button rather than the file listing (`lgse/strata#1826`); (2) delete-blocker verification runs a 2-second blocking `gio::spawn_blocking` probe that delays error dialogs and can leak a blocked thread on hung mounts (`lgse/strata#2837`); and (3) `Shift+Delete` opens permanent-delete confirmation without gating on `access::can-delete` (`lgse/strata#66`), while permanent deletion of already-removed `trash:///` items still counts them as failed (`lgse/strata#2093`).

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `crates/strata-components/src/progress_dock/jobs/mod.rs:404-407`:
    ```rust
    .focus_return(match (&self.fallback, rows.is_empty()) {
        (Some(f), true) => f.clone(),
        _ => key.clone(),
    })
    ```
    When `!rows.is_empty()`, closing the Jobs modal with `Escape` returns focus to the footer `jobs` toggle (`key`) instead of the file listing (`self.fallback`).
  - `crates/strata-fs/src/adapters/delete_blocker.rs:80-89`: `verify()` wraps `gio::spawn_blocking(work)` in `glib::future_with_timeout(budget, ...)` (identical to `main`).
  - `crates/strata-app/src/trash.rs:133-141,351-356` and shared `crates/strata-fs/src/adapters/local_operations/deletion/`: `DELETE_PERMANENTLY` does not check `access::can-delete`, and `trash:///` permanent deletion still records already-removed entries as failures.

## Reproduction Steps

1. **Jobs Escape focus (`lgse/strata#1826`)**: Start a custom action job, open the footer Jobs dashboard, and press `Escape` while at least one job row is present; observe focus lands on the footer `"jobs"` button rather than the active file listing.
2. **Stalled-mount blocker verification (`lgse/strata#2837`)**: Trigger a delete failure on a stalled FUSE/network mount; observe the error dialog is delayed by up to 2 s while `verify` waits on `gio::spawn_blocking`.
3. **Capability-ungated `Shift+Delete` (`lgse/strata#66`) & already-removed `trash:///` items (`lgse/strata#2093`)**: Select a read-only/non-deletable location (`access::can-delete == false`) and press `Shift+Delete` (confirmation still opens); or permanently delete a selected `trash:///` entry already removed externally (counts as failed).

## Expected vs Actual

- **Expected**:
  - Pressing `Escape` from the Jobs dashboard returns focus to the file listing when desired (`lgse/strata#1826`).
  - Delete-blocker verification avoids blocking worker thread leaks on hung mounts (`lgse/strata#2837`).
  - Permanent delete respects `access::can-delete` (`lgse/strata#66`) and treats already-gone `trash:///` entries gracefully (`lgse/strata#2093`).
- **Actual**: All three behaviors match `main` verbatim (no Rune-specific regression; tracked upstream issues remain open).

## Root Cause

- `crates/strata-components/src/progress_dock/jobs/mod.rs:404-407`: Focus return falls back to `key.clone()` whenever `!rows.is_empty()`.
- `crates/strata-fs/src/adapters/delete_blocker.rs:80-89`: Shared `strata-fs` adapter uses `glib::future_with_timeout` over non-cancellable `gio::spawn_blocking`.
- `crates/strata-app/src/trash.rs:133-141` and `crates/strata-fs/src/adapters/local_operations/deletion/`: Shared deletion capability and `trash:///` not-found handling unchanged from `main`.

## Proposed Fix

Track and resolve alongside upstream `main` issues `lgse/strata#1826`, `lgse/strata#2837`, `lgse/strata#66`, and `lgse/strata#2093`:
1. Update `progress_dock/jobs/mod.rs:404-407` to return focus to `self.fallback` (file view) on Escape per `#1826`.
2. Make delete-blocker probing non-blocking or lane-guarded so hung mounts do not leak `spawn_blocking` threads (`#2837`).
3. Gate `DELETE_PERMANENTLY` on `can_delete_at` (`#66`) and treat `NotFound` during `trash:///` permanent delete as already removed (`#2093`).

## Resolution

- **Jobs Escape focus (`#1826`)**: `JobsState` (`crates/strata-components/src/progress_dock/jobs/mod.rs`) now distinguishes programmatic opens (launching a custom action via `JobsState::open`) from footer-button toggles (`open_from_trigger`). Closing a programmatically opened Jobs dashboard with `Escape` or Minimize returns focus directly to `self.fallback` (the active file listing) even while job rows remain; activating the footer `"jobs"` button still follows APG disclosure focus return to `"jobs"` while rows exist and falls back to `self.fallback` when emptied.
- **Stalled-mount delete-blocker verification (`#2837`)**: `delete_blocker::verify()` (`crates/strata-fs/src/adapters/delete_blocker.rs`) now routes probes through `mount_lanes::run(..., Class::Interactive, ...)` and reports `openat2` progress via `progress.answered(...)`. Already-stalled mounts are refused immediately without spawning blocked worker threads or delaying error dialogs by 2 s, and `first_revealable` shares a single 2 s budget across blockers so a stalled blocker does not block subsequent healthy blockers.
- **Capability-gated `Shift+Delete` (`#66`) & already-removed `trash:///` items (`#2093`)**: `crates/strata-app/src/trash.rs` now gates permanent delete (`request` and `request_confirmed`) when the entry's open parent column reports `can_delete_at(depth) == Some(false)` (preserving top-level `trash:///` deletion and POSIX deletion of read-only files in writable directories). `crates/strata-fs/src/adapters/local_operations/deletion/run.rs` now reuses `adapters::trash::already_removed` in `delete_trash_item` so already-removed `trash:///` entries (`NotFound` or confirmed-absent generic failures) succeed without false failure counts.
