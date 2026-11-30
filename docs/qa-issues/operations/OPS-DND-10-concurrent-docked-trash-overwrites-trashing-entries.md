---
id: OPS-DND-10
title: "Concurrent docked Move to Trash overwrites app.trash.trashing, dropping no-Trash fallback dialogs"
status: fixed
severity: P1
area: operations
source_pass: pass1
category: "Rune Bug"
feature_nodes: [operations/trash, operations/trash/fuse-refusals]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# OPS-DND-10: Concurrent docked Move to Trash overwrites app.trash.trashing, dropping no-Trash fallback dialogs

## Summary

`Trash` stores only a single flat `trashing: Vec<FileEntry>` instead of keying pending Move-to-Trash entries per `OperationRequestId`. Starting a second Move to Trash while an earlier docked Move to Trash is still running overwrites `app.trash.trashing`, so when the first operation fails with `TrashUnsupported` (for example on a FUSE mount), Strata finds zero matching entries and silently drops both the `"This location doesn't support Trash"` fallback confirmation dialog and the `"Delete Permanently"` / `"Delete without Trash"` retry button.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `crates/strata-app/src/trash.rs:57`: `trashing: Vec<FileEntry>` is a single flat `Vec` on `Trash`.
  - `crates/strata-app/src/trash.rs:324-329`: `move_to_trash` unconditionally overwrites it via `app.trash.trashing.clone_from(&entries);`.
  - `crates/strata-app/src/trash/delete_error.rs:33-67`: `completed_with_errors` drains `std::mem::take(&mut app.trash.trashing)` and `background_completed_with_errors` filters `app.trash.trashing` against `failed.retryable` — finding nothing once a second `move_to_trash` has overwritten the vector.

## Reproduction Steps

1. Start Move to Trash (`Delete`) on a slow or FUSE-backed location (Operation A) that docks into the background and will fail with `TrashUnsupported` (`retryable_locations` non-empty).
2. Before Operation A fails, start Move to Trash (`Delete`) on another file elsewhere (Operation B).
3. Wait for Operation A to emit `OperationCompletedWithErrors { retryable_locations, .. }`.
4. Observe that no `"This location doesn't support Trash"` confirmation dialog opens (and if combined with non-retryable failures, the `"Delete Permanently"` / `"Delete without Trash"` retry button is absent).

## Expected vs Actual

- **Expected**: On `main` (`src/ui/browser/progress/context.rs:224-234`), when a Move to Trash operation docks, `pending_delete_entries.take()` is moved into `BackgroundProgress.delete_entries` keyed by `OperationRequestId`, so concurrent docked trashes independently preserve their retryable `FileEntry` lists and always show fallback confirmations / retry buttons.
- **Actual**: Operation B's `move_to_trash` overwrites `app.trash.trashing`, erasing Operation A's entries and causing `background_completed_with_errors` to drop the fallback dialog and retry action.

## Root Cause

- `crates/strata-app/src/trash.rs:57,326`: Single flat `trashing: Vec<FileEntry>` field overwritten by `clone_from(&entries)` on every `move_to_trash` call.
- `crates/strata-app/src/trash/delete_error.rs:34-35,47-56`: Foreground and background error handlers both look up retryable entries from the same single `app.trash.trashing` vector rather than per-`OperationRequestId` storage.

## Proposed Fix

1. Store `pending_trashing: Vec<FileEntry>` for the just-started foreground delete and move it into a `HashMap<OperationRequestId, Vec<FileEntry>>` keyed by `request_id` when `DeletionStarted` captures `last_started_operation()` (or when `transfer/dock.rs` docks the operation, mirroring `main`'s `BackgroundProgress.delete_entries`).
2. Pass `request_id: Option<OperationRequestId>` into `delete_error::background_completed_with_errors` and remove that operation's map entry on completion, cancellation, or error.
3. Add an offscreen unit test in `crates/strata-app/src/trash/delete_error/tests.rs` starting two concurrent docked Move to Trash operations where the first fails with `retryable_locations`, verifying the `"This location doesn't support Trash"` dialog opens with Operation A's entries.

## Resolution

- Split pending Move to Trash tracking on `Trash` (`crates/strata-app/src/trash.rs`) into `foreground_trashing: Option<(OperationRequestId, Vec<FileEntry>)>` and `docked_trashing: HashMap<OperationRequestId, Vec<FileEntry>>`, promoting entries in `crates/strata-app/src/transfer/dock.rs` (`on_removal_started`) only when `Browser::background_file_operation` returns `true`.
- Scoped foreground terminal events (with `OperationFailed` guarded by `!browser.has_foreground_operation()`) and `delete_error::completed_with_errors` to `foreground_trashing`, and scoped `BackgroundOperation` terminal events and `delete_error::background_completed_with_errors` to `docked_trashing`.
- Added offscreen regression tests in `crates/strata-app/src/trash/delete_error/tests.rs` covering concurrent docked Move to Trash fallback dialogs, mixed-failure `"Delete Permanently"` retry actions, pre-flight `OperationFailed` isolation, and tracked-entry cleanup.
