---
id: OPS-DND-08
title: "Docked deletion cards omit Deletion complete card, destination labels, and N items deleted progress"
status: fixed
severity: P1
area: operations
source_pass: pass1
category: "Parity Gap"
feature_nodes: [operations/progress/dock, operations/progress, operations/delete]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# OPS-DND-08: Docked deletion cards omit Deletion complete card, destination labels, and N items deleted progress

## Summary

Four deletion-progress behaviors from `main` are missing or broken on `strata-next`: `BrowserEvent::DeletionEntriesRemoved { count }` is completely unhandled (so deleting one large folder never shows `"N items deleted"`), docked deletion cards capture no destination label (`"→ Trash"`, `"Permanent deletion"`, `"Deletion without Trash"`), the footer left status incorrectly displays `"0 / N items"`, and completed docked deletions call `dock.remove(...)` instead of `dock.complete(..., "Deletion complete")`, causing finished cards to vanish with no completion state.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live QA (`ver-ops-dnd`, Rune `81d3d067`): permanently deleting 1,500 files showed `group#dock-card-2 name="Deleting items"`, `label#dock-card-2-info name="f0001"`, `progress-indicator#dock-card-2-bar description="9 / 1,500 items" text="0%"` (screenshot `ver-del-dock-running.png`: `29 / 1,500 items` / `1%` in footer, **no** destination line `"Permanent deletion"`). On completion, `on_removal_finished` immediately removes the card with no `"Deletion complete"` card.
  - `rg "DeletionEntriesRemoved" crates/strata-app/src/` returns zero hits.
  - Source verified at `crates/strata-app/src/transfer.rs:232-259` and `crates/strata-app/src/transfer/dock.rs:493-606`.

## Reproduction Steps

1. Create a folder `many_del` containing 1,500 files (`for i in $(seq -w 1 1500); do : > many_del/f$i; done`).
2. Select all 1,500 files, press `Shift+Delete`, and confirm with `Return`.
3. Observe the docked `"Deleting items"` card while running:
   - Missing destination line (`"Permanent deletion"`).
   - Footer left shows `"N / 1,500 items"` instead of staying empty.
   - When finished, the card vanishes immediately with no `"Deletion complete"` card, pin button, or 5-second countdown.
4. Permanently delete a single large directory (`many_del` itself selected): observe `DeletionEntriesRemoved` is ignored so progress stays stuck at `0%` instead of showing `"N items deleted"` with pulsing `"…"` bar.

## Expected vs Actual

- **Expected**: On `main` (`src/ui/browser/progress/context.rs:183-189,330-375`, `src/ui/browser/progress/status.rs`, `src/ui/browser/events/operations.rs`):
  1. `DeletionEntriesRemoved { count }` pulses the bar with `"…"` and displays `"N items deleted"` for single-folder permanent deletions (`lgse/strata#1935`, `#2837`).
  2. Docked deletion cards display destination labels (`"→ Trash"`, `"Permanent deletion"`, or `"Deletion without Trash"`).
  3. Normal deletion cards leave the footer left label empty (`lgse/strata#1562`).
  4. Finishing a docked deletion transitions to a `"Deletion complete"` card (`100%`, Complete button, Pin button, 5 s countdown).
- **Actual**: None of those four behaviors are implemented in `strata-app/src/transfer.rs` or `transfer/dock.rs`.

## Root Cause

- `crates/strata-app/src/transfer.rs:232-259` (`queue_removal_event`) and `crates/strata-app/src/transfer/dock.rs` (`on_background_event`): Neither matches `BrowserEvent::DeletionEntriesRemoved { count }`.
- `crates/strata-app/src/transfer/dock.rs:495-513` (`StartedRemoval::capture`) and `:536-544` (`on_removal_started`): Never captures `browser.operation_destination_label()` / `operation_destination_description()` into `spec.destination` / `spec.destination_description`.
- `crates/strata-app/src/transfer/dock.rs:567-582` (`removal_sample`): Sets `.status(t!("%{completed} / %{items}", ...))` on every deletion sample instead of keeping footer left status empty except for `DeletionEntriesRemoved`.
- `crates/strata-app/src/transfer/dock.rs:600-606` (`on_removal_finished`): Calls `app.transfer.ops.dock.remove(tracked.op_id)` unconditionally instead of `dock.complete(tracked.op_id, tr("Deletion complete"), tx)` when `tracked.docked` is true (and not restoring).

## Proposed Fix

1. Handle `BrowserEvent::DeletionEntriesRemoved { count }` in both `transfer.rs::queue_removal_event` and `dock.rs::on_background_event`, forwarding `Sample::new(Progress::Count(count)).status(count("items_deleted", count))` when not cancelled.
2. Capture `destination` and `destination_description` from `Browser` in `StartedRemoval::capture` and populate `spec.destination` / `spec.destination_description` in `on_removal_started`.
3. Update `removal_sample` to leave footer left status empty for normal item-count deletions while keeping the bar's accessible description accurate.
4. In `on_removal_finished`, call `dock.complete(tracked.op_id, tr("Deletion complete"), tx)` for docked deletions (retaining `dock.remove` for dialog/restoration finishes).
5. Add unit/offscreen tests in `crates/strata-app/src/transfer/tests.rs` covering all four behaviors.

## Resolution

Restored full deletion-progress dock parity with `main`:

- Handled `BrowserEvent::DeletionEntriesRemoved { removed }` in both `transfer.rs::queue_removal_event` and `transfer/dock.rs::on_background_event`, pulsing with `Progress::Count(removed)` and localized `"%{items} deleted"` status for single-item deletions while ignoring updates when `total_items > 1`, restoring, or cancelling.
- Captured `destination` and `destination_description` in `StartedRemoval::capture` and populated `OpSpec.destination` / `OpSpec.destination_description` in `on_removal_started` (`"→ Trash"`, `"Permanent deletion"`, `"Deletion without Trash"`).
- Updated `removal_sample` to omit the redundant `"N / M items"` footer status on normal item-count deletions while keeping the progress bar's value and percentage intact.
- Updated `on_removal_finished` to call `dock.complete(tracked.op_id, tr("Deletion complete"), tx)` for successful docked deletions (retaining `dock.remove` for fast unrevealed, unsuccessful, failed, cancelled, dialog, and restoration finishes), and restored `"Deletion complete"` in all 13 locale catalogs.
- Added offscreen behavioral tests in `crates/strata-app/src/transfer/tests/deletion_dock.rs`.
