---
id: OPS-DND-03
title: "Empty Trash lacks progress dialog, cancellation, concurrency guard, and window close guard"
status: fixed
severity: P1
area: operations
source_pass: pass1
category: "Parity Gap"
feature_nodes: [operations/trash/empty, operations/progress]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# OPS-DND-03: Empty Trash lacks progress dialog, cancellation, concurrency guard, and window close guard

## Summary

After confirming `"Empty Trash?"`, `strata-next` spawns `empty_trash` with a no-op progress callback (`|_| {}`) and drops the `JoinHandle`. Large Trash empties display zero progress feedback, cannot be cancelled, allow re-entering `"Empty Trash?"` to run concurrent `empty_trash` passes simultaneously, and do not guard window or tab closure while deletion is still in flight.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `crates/strata-app/src/trash/empty.rs:195-228`: `confirmed()` sets `empty.open = false` immediately (line `204`), and `poll()` spawns `empty_trash(&gio_file_for_location(&trash), |_| {}).await` (lines `222-226`) discarding the `JoinHandle` and ignoring the progress count callback.
  - `crates/strata-app/src/trash/empty.rs:71-74`: `run()` only checks `app.trash.open || app.trash.empty.open || listed_empty(app)` — nothing tracks an active emptying task.
  - `crates/strata-app/src/shell/tabs.rs` / `shell/close_guard.rs` do not consult any `empty_trash` running state.

## Reproduction Steps

1. In a session with `gvfsd`, populate Trash with several thousand files so `empty_trash` takes several seconds.
2. Open Trash (or right-click `Trash` in the sidebar) and click **Empty Trash…** → **Empty Trash**.
3. Observe that the confirmation closes with no `"Emptying Trash"` progress dialog and no Cancel button.
4. Click **Empty Trash…** a second time while deletion is still running: observe a second confirmation and concurrent `empty_trash` run can start.
5. Attempt to close the window mid-empty: observe no active-operation close confirmation is shown.

## Expected vs Actual

- **Expected**: On `main` (`src/ui/browser/trash/empty.rs:105-108,303-342`), confirming Empty Trash shows a blocking `"Emptying Trash"` progress dialog with live deleted item count, a Cancel button / Escape cancellation, re-entry rejection while emptying is active, and a window/tab close guard.
- **Actual**: Progress updates are discarded (`|_| {}`), no progress dialog opens, cancellation is impossible, concurrent runs are not blocked, and window close is unguarded.

## Root Cause

- `crates/strata-app/src/trash/empty.rs:60-69`: `Empty` tracks only `dialog`, `open`, `measuring`, `generations`, and `confirmed` — there is no `emptying` task/cancellable state or `OpId`.
- `crates/strata-app/src/trash/empty.rs:221-226`: `poll()` spawns `empty_trash(..., |_| {})` as a detached fire-and-forget task without opening `ProgressDialog` (`Placement::Dialog`) or registering with `tabs::is_busy`.

## Proposed Fix

1. Track active emptying state (`emptying: Option<EmptyingOp>` with `gio::Cancellable` and `OpId`, coordinated with `OPS-DND-16`) on `Empty` (or route it through `transfer/dock.rs` as a `Placement::Dialog` `ProgressDialog`).
2. Forward `empty_trash`'s progress callback to update live item counts (`Progress::Count(n)`) in the `"Emptying Trash"` dialog, and wire Cancel / Escape to trigger the `gio::Cancellable` and refresh `trash:///`.
3. Reject re-entry in `trash::empty::run` whenever `empty.emptying.is_some()` and expose `trash::empty::is_running(app)` to `shell/tabs.rs::is_busy` so window/tab close guards protect in-flight emptying.
4. Add unit/offscreen tests using `empty::use_test_root` covering live progress reporting, re-entry blocking, cancellation, and close-guard activation.

## Resolution

- Added `gio::Cancellable` support to `strata_fs::adapters::trash::empty_trash` so preview release, enumeration, batch reads, and item deletions stop promptly on cancellation.
- Updated `crates/strata-app/src/trash/empty.rs` to track active Empty Trash runs (`EmptyingOp` with `OpId`, `gio::Cancellable`, `JoinHandle`, and `Drop` cleanup), present a blocking `"Emptying Trash"` `ProgressDialog` (`Placement::Dialog`) with live `"%{items} deleted"` (`Progress::Count(n)`) updates, wire Cancel / Escape to cancel deletion and refresh `trash:///` and sidebar Trash state, and display partial-failure / error dialogs matching `main`.
- Guarded re-entry in `trash::empty::run`, `trash::restore::request`, `trash::show`, and `Trash::poll` while emptying is active, wired `trash::empty::is_running(app)` into `shell/tabs.rs::is_busy` and sibling-window close guards, and restored the 4 Empty Trash strings across all 13 locales.
- Added unit and offscreen behavioral tests in `crates/strata-fs/src/adapters/trash/tests.rs` and `crates/strata-app/src/trash/empty/tests.rs`.
