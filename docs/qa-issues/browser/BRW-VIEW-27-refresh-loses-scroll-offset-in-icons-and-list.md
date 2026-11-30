---
id: BRW-VIEW-27
title: "Refreshing (F5 / Refresh / network relist / rescan) in Icons and List loses the exact scroll offset"
status: fixed
severity: P2
area: browser
source_pass: pass1
category: "Rune Bug"
feature_nodes: [browser/view-modes/position-restore]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# BRW-VIEW-27: Refreshing (`F5` / Refresh / network relist / rescan) in Icons and List loses the exact scroll offset

## Summary

In `main`, `BrowserEvent::ColumnReloading` captures the exact scroll offset, selection, cursor, and focus owner before the listing clears so that `F5`, the Refresh button, network relists, and rescans past 4,096 changes restore the exact viewport position when entries finish loading. In `strata-next`, `events.rs` ignores `ColumnReloading` and immediately empties the listing on `ColumnReloaded` without saving a `Position`, collapsing the vertical scroll offset back to `0.0` (and losing the exact pre-refresh viewport position).

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live QA (`ver-brw-views` on Rune `81d3d067`): In List view inside `tall/` (70 entries), selected `entry-01.txt`, wheeled down 5 ticks, then pressed `F5`:
    ```text
    BRW-VIEW-27 BEFORE-F5 focused: entry-01.txt rows_scroll: [[0.0, 200.0]]
    BRW-VIEW-27 AFTER-F5 focused: entry-01.txt rows_scroll: [None]
    ```
    The pre-refresh scroll offset `200.0 px` was completely discarded and snapped back to `0.0`.
  - Source verified at `crates/strata-app/src/events.rs:434-438` and `crates/strata-app/src/pane.rs:225-233, 281-293`: searching `crates/strata-app/src/` for `ColumnReloading` returns zero matches; `ColumnReloaded` emits `Load::Loading` + `Edit::Replace(vec![])` without saving `collection.position(column)` or arming restore state.

## Reproduction Steps

1. Open a tall scrollable directory (`tall/` with 70 entries) in **List** (`Ctrl+3`) or **Icons** (`Ctrl+2`) view.
2. Select `entry-01.txt` (`{"click":{"entry":"entry-01.txt"}}`), then wheel down (`{"wheel":{"viewport":null},"clicks":5,"direction":"down"}`) so `rows` is scrolled to `y = 200.0`.
3. Press `F5` (`{"key":"F5"}`) and wait `300 ms`.
4. Inspect `rows` scroll offset via `{"query":"elements"}`: `scrolled` has collapsed to `None` (`0.0`) instead of remaining at `200.0`. (Similarly, scrolling so the selected item sits at a specific non-edge offset in the viewport and pressing `F5` fails to keep that row at the same vertical screen position.)

## Expected vs Actual

- **Expected** (`main` `src/ui/browser_modes/events.rs:39-40`, `src/ui/browser_modes/navigation.rs`): `BrowserEvent::ColumnReloading` captures the exact scroll offset, selection, cursor, and focus owner (`Items` vs `Ctrl+F` vs `Outside`) before the model clears, and `LoadFinished` restores the exact scroll position and focus owner.
- **Actual**: `ColumnReloading` is ignored, emptying the rows resets scroll to `0.0`, and when `Load::Listed` arrives `pending` restore state is `None`, so the exact scroll offset is lost (and focus return for a focused `Ctrl+F` field across a slow reload is untracked).

## Root Cause

- `crates/strata-app/src/events.rs:434-438`: handles `BrowserEvent::ColumnReloaded` by replacing rows with an empty list and `Load::Loading`, but never handles `BrowserEvent::ColumnReloading`.
- `crates/strata-app/src/pane.rs:225-233, 281-293`: `apply()` only saves `restore` position on `Reset | Truncated | Added`, never on reload, so `CollectionState::sync` has no saved `Position` to restore on `Load::Listed`.
- Reference in `main`: `src/ui/browser_modes/events.rs:39-40`, `src/ui/browser_modes/navigation.rs`.

## Proposed Fix

- Handle `BrowserEvent::ColumnReloading { depth }` in `crates/strata-app/src/events.rs` (emitting e.g. `Change::Reloading { depth }`) and in `crates/strata-app/src/pane.rs` capture `self.collection.position(column)` (plus focus owner) and call `self.collection.enter(scope, column, Some(&position), Listing::Loading, tx)` before `ColumnReloaded` empties the listing.
- Restore the exact scroll offset, selection, cursor, anchor, and focus owner once `Load::Listed` arrives.
- Add offscreen regression tests in `crates/strata-app/src/list/` and `icons/` covering mid-scroll `F5`, `End` → `F5`, and `F5` with `Ctrl+F` focused.

## Resolution

- Handled `BrowserEvent::ColumnReloading { depth }` in `crates/strata-app/src/events.rs` by emitting `Change::Reloading { depth }`, and tagged `Change::Selection` with `explicit` (`SelectionSetChanged { take_focus }`) so background mid-reload selection updates do not cancel a pending position restore.
- Captured the active listing's `Position` (exact scroll offset, selection, cursor, anchor, and keyboard mode) on `Change::Reloading` in `crates/strata-app/src/pane.rs` (Icons and List) and `crates/strata-app/src/columns/mod.rs` (Columns), arming `CollectionState` restore state before `ColumnReloaded` empties rows while keeping burst reloads on the first capture.
- Guarded `CollectionState::sync` in `crates/strata-components/src/collection/element/state.rs` against emitting `keep_on_screen` while a restore is pending so multi-batch reloads do not scroll away before `Load::Listed` applies the saved viewport offset.
- Added unit and offscreen regression tests in `crates/strata-app/src/events/tests.rs`, `pane/tests.rs`, `list/tests/refresh.rs`, `icons/tests.rs`, and `columns/tests/refresh.rs`.
