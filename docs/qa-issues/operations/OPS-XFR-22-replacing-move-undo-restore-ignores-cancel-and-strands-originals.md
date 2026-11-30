---
id: OPS-XFR-22
title: "Restoring replaced originals during replacing-move undo ignores Cancel, reports no progress, and strands originals when moved item is gone"
status: fixed
severity: P2
area: operations
source_pass: pass1
category: "Main Bug (Still Present)"
feature_nodes: [operations/undo/replacing-moves]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# OPS-XFR-22: Restoring replaced originals during replacing-move undo ignores Cancel, reports no progress, and strands originals when moved item is gone

## Summary

Two defects from `main` (`lgse/strata#2080`) remain identical in `strata-next` for undoing a replacing move:
1. `restore_replaced()` allocates a fresh, unlinked `gio::Cancellable::new()` and emits zero progress events while restoring staged originals from Trash, so large cross-filesystem restores ignore Cancel and freeze progress until completion.
2. If the moved item was deleted or moved away before `Ctrl+Z`, `resume_move` silently discards the undo record, leaving the replaced original stranded in Trash with no notice to the user.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified in `crates/strata-fs/src/adapters/local_operations/undo_move/replaced.rs:82-124` (line `86`: `let cancellable = gio::Cancellable::new();` unlinked from operation cancellation and emitting no progress) and `crates/strata-app/src/undo.rs:211-225` (lines `217-224`: `if accepted.is_empty() && collisions.is_empty() { replay.discard(&app.browser); return; }` with no check for trashed originals or user notice).

## Reproduction Steps

### Scenario A — Uncancellable / frozen progress during Trash restore
1. Perform a move with **Replace** on a large directory located on a mount where Trash restore must copy rather than rename (e.g., cross-filesystem).
2. Press `Ctrl+Z` to undo the replacing move.
3. Once the moved item returns and Trash restoration of the replaced original begins, observe the progress UI and click **Cancel**.
4. Observe that progress freezes and clicking Cancel has no effect until the copy finishes.

### Scenario B — Stranded original in Trash when moved item is gone
1. Move `a.txt` over an existing `b/a.txt` choosing **Replace** (the original `b/a.txt` is moved to Trash).
2. Delete or rename `b/a.txt` before undoing.
3. Press `Ctrl+Z`.
4. Observe that the undo entry is silently discarded with no message, and the replaced original remains stranded in Trash.

## Expected vs Actual

- **Expected**:
  1. Restoring replaced originals during undo reports live progress and respects cancellation safely (without corrupting partial restores).
  2. When the moved item is already gone at undo time, Strata either offers to restore the replaced original from Trash or explicitly notifies the user that the replaced original remains in Trash.
- **Actual**: Both `main` (`lgse/strata#2080`) and `strata-next` allocate an unlinked `gio::Cancellable::new()` with zero progress reporting in `restore_replaced()`, and silently discard the undo record when `accepted` and `collisions` are empty, stranding the replaced original in Trash.

## Root Cause

- `crates/strata-fs/src/adapters/local_operations/undo_move/replaced.rs:82-124`: line `86` constructs a brand-new `let cancellable = gio::Cancellable::new();` ignored by the operation's `OperationControl` / cancel token, and `restore_trash_entry` receives no progress emitter for the restore phase.
- `crates/strata-app/src/undo.rs:211-225`: `resume_move` treats `accepted.is_empty() && collisions.is_empty()` as a pure no-op and calls `replay.discard(&app.browser)` without inspecting whether any missing `MoveRecord` carries staged replaced-original Trash metadata.

## Proposed Fix

- Wire `restore_replaced()` in `crates/strata-fs/src/adapters/local_operations/undo_move/replaced.rs:82-124` to report restore progress through the operation's progress channel and honor a cancellation signal (with safe cleanup of any partially copied target).
- In `crates/strata-app/src/undo.rs:211-225` (and `crates/strata-fs` replay metadata), detect when a missing `MoveRecord` has a trashed replaced original and either still offer to restore the original or display a clear notice pointing the user to Trash instead of silently discarding the record.
- Add regression tests in `crates/strata-fs/src/adapters/local_operations/tests/undo/replacements.rs` and `crates/strata-app/src/undo/tests.rs`.

## Resolution

- Wired `UndoMove::restore_replaced()` to the operation's `gio::Cancellable` and `TransferProgressTracker`, sizing staged Trash originals in `ReplacedMoves::prepare()` and streaming live copy progress through `copy_engine::copy_in_place()`. Cancelling during the restore phase aborts in-flight copies cleanly without leaving partial targets, keeps un-restored originals intact in Trash, and emits `OperationEvent::Cancelled` instead of claiming full success (while still allowing fast atomic renames for already-committed moves when cancel arrived during the move phase).
- Updated move replay preflight (`crates/strata-app/src/undo.rs`, `crates/strata-app/src/undo/replay.rs`, and `crates/strata-fs/src/adapters/local_operations/probes.rs`) to track missing records that staged replaced originals and verify whether those originals still exist in Trash. When no items can be moved back and replaced originals remain in Trash, Strata discards the unreplayable move record and displays an informational dialog offering **Restore from Trash** (via `Browser::restore_originals`) or **Close**, localized across all 13 catalogs.
- Added regression tests in `crates/strata-fs/src/adapters/local_operations/tests/undo/replacements/partial.rs` and `crates/strata-app/src/undo/tests.rs`.
