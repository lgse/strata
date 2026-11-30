---
id: BRW-VIEW-02
title: "Thumbnails stopped by HELD_FOR_OPERATION are cached as failed for 30 s and never requeued"
status: fixed
severity: P1
area: browser
source_pass: pass1
category: "Rune Bug"
feature_nodes: [browser/thumbnails]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# BRW-VIEW-02: Thumbnails stopped by `HELD_FOR_OPERATION` are cached as failed for 30 s and never requeued

## Summary

When a thumbnail render is rejected with `strata_core::file_activity::HELD_FOR_OPERATION` because an active transfer, rename, or trash operation fenced reads on that path, `strata-next` records the entry as failed for 30 seconds instead of parking it as stopped and retrying when the fence lifts. Affected items remain stuck displaying generic file-type icons for 30 seconds after the operation completes.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified in `crates/strata-app/src/thumbnails/mod.rs:476-487` at `8c235cb5c`: `made()` maps every `Err(error)` unconditionally to `Outcome::Failed.into()`, never checking `error == strata_core::file_activity::HELD_FOR_OPERATION`. Searching `crates/strata-app/src/` confirms zero calls to `ThumbnailStore::requeue_stopped()` and zero `file_activity::observe` subscriptions in `thumbnails/`, even though `crates/strata-components/src/thumbnails/store.rs:157-158, 557-565` already implements `Outcome::Stopped` and `requeue_stopped()`.

## Reproduction Steps

1. Start a file operation (e.g., copy, move, or rename) that holds a `strata_core::file_activity` fence on a folder containing image/video files whose thumbnails are not yet cached.
2. Open or scroll that folder into view while the fence is active so thumbnail requests hit `HELD_FOR_OPERATION`.
3. Wait for the file operation to complete and release the fence.
4. Observe that the affected files continue showing generic icons for 30 s instead of immediately retrying and painting their thumbnails.

## Expected vs Actual

- **Expected** (`main` `src/ui/thumbnail/jobs.rs:240-243, 292-315`): `HELD_FOR_OPERATION` does not enter the 30-second failure cache; the request is parked as stopped and automatically requeued as soon as `file_activity::Notice::Lifted(_)` fires.
- **Actual**: `made()` returns `Outcome::Failed`, caching the failure for 30 s, and `Notice::Lifted(_)` is never observed to call `ThumbnailStore::requeue_stopped()`.

## Root Cause

- `crates/strata-app/src/thumbnails/mod.rs:476-487` (`made`): treats every `Err(error)` identically as `Outcome::Failed.into()` instead of returning `Outcome::Stopped.into()` when `error == strata_core::file_activity::HELD_FOR_OPERATION`.
- `crates/strata-app/src/thumbnails/` (and window/shell setup): never subscribes to `strata_core::file_activity::observe` and never invokes `window.thumbnails_mut().requeue_stopped()` when `file_activity::Notice::Lifted(_)` arrives.
- Reference implementation in `main`: `src/ui/thumbnail/jobs.rs:240-243, 292-315` and `src/ui/thumbnail/tests.rs:250-338`.

## Proposed Fix

- In `crates/strata-app/src/thumbnails/mod.rs:made()`, return `Outcome::Stopped.into()` when `error == strata_core::file_activity::HELD_FOR_OPERATION` (avoiding the 30 s failure cache in `ThumbnailStore`).
- Subscribe to `strata_core::file_activity::observe` during window/shell initialization so that on `Notice::Lifted(_)` each affected window calls `window.thumbnails_mut().requeue_stopped()` and pumps visible thumbnail requests.
- Port `main`'s `a_thumbnail_released_by_an_operation_is_not_remembered_as_failed` unit test (`src/ui/thumbnail/tests.rs:250-338`) into `crates/strata-app/src/thumbnails/tests.rs`.

## Resolution

- Mapped `strata_core::file_activity::HELD_FOR_OPERATION` errors in `crates/strata-app/src/thumbnails/mod.rs` (`made` and `render_camera`) to `Outcome::Stopped` instead of `Outcome::Failed`, avoiding the 30-second failure cache.
- Added `thumbnails::watch_operations` in `crates/strata-app/src/thumbnails/viewer.rs`, attached per window in `crates/strata-app/src/shell.rs`, subscribing to `file_activity::Notice::Lifted(_)` to call `ThumbnailStore::requeue_stopped()`, schedule a zero-delay wake (`tx.wake_after(Duration::ZERO)`), and wake pending window queues.
- Handled the race where an `Outcome::Stopped` result arrives after the operation fence has already lifted (`!file_activity::is_releasing()`) by immediately requeuing and scheduling a wake in `Viewer::complete`.
- Added unit and hosted offscreen regression tests in `crates/strata-app/src/thumbnails/tests.rs`.
