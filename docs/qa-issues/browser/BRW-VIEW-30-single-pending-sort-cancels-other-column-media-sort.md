---
id: BRW-VIEW-30
title: "Starting a sort in another column cancels an in-flight Duration or Dimensions sort"
status: fixed
severity: P2
area: browser
source_pass: pass1
category: "Main Bug (Still Present)"
feature_nodes: [browser/view-modes/sorting]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# BRW-VIEW-30: Starting a sort in another column cancels an in-flight Duration or Dimensions sort

## Summary

In both `main` (`lgse/strata#2603`) and `strata-next`, `Browser` stores only a single `pending_sort` and a single `sort_awaiting_fill` across all columns. In Miller Columns view, starting a sort in column B while column A is still filling media metadata for a **Duration** or **Dimensions** sort cancels column A's in-flight sort, silently leaving column A unsorted.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified in `crates/strata-fs/src/app/browser/sort_settings.rs:243-261` at `8c235cb5c`:
  ```rust
  let interrupted_media = self
      .sort_awaiting_fill
      .borrow()
      .and_then(|fill| fill.media.map(|_| fill.depth));
  if let Some(interrupted) = interrupted_media {
      self.cancel_pending_sort_for(interrupted);
  }
  ```
  `self.pending_sort` and `self.sort_awaiting_fill` are still single `Cell`/`RefCell<Option<...>>` slots shared across all column depths (identical to `main` `crates/strata-fs/src/app/browser/sort_settings.rs:245-261`, `lgse/strata#2603`).

## Reproduction Steps

1. In **Columns** view (`Ctrl+1`), have two open columns: column 0 (`media/`) containing many audio/video/image files needing media metadata fills, and column 1 (`sub/`) containing normal files.
2. In column 0's Sort by menu, select **Duration** or **Dimensions** (starting an asynchronous media-metadata fill).
3. While column 0 is still busy filling media metadata, change the sort field or direction in column 1.
4. Observe that column 0's pending Duration/Dimensions sort is immediately cancelled (`cancel_pending_sort_for(0)`) and never completes.

## Expected vs Actual

- **Expected**: Changing the sort in column B does not cancel an independent column A's in-flight Duration or Dimensions sort; both columns finish sorting cleanly.
- **Actual**: `Browser::begin_sort` stores a single global `pending_sort` and `sort_awaiting_fill`, so starting a sort on column B unconditionally cancels column A's in-flight media-metadata sort.

## Root Cause

- `crates/strata-fs/src/app/browser/sort_settings.rs:243-261`: `Browser` models `pending_sort` and `sort_awaiting_fill` as singletons rather than per-column state, so any call to `begin_sort(depth)` cancels an unrelated column's in-flight fill and overwrites `pending_sort`.
- Same bug exists in `main` (`crates/strata-fs/src/app/browser/sort_settings.rs:245-261`, `lgse/strata#2603`).

## Proposed Fix

- Key `pending_sort` and `sort_awaiting_fill` per column depth (e.g., `HashMap<usize, ...>` or per-column fields on `Column`) in `crates/strata-fs/src/app/browser/sort_settings.rs` so `begin_sort(depth)` only supersedes a prior pending sort on the *same* `depth` (and drops entries for depths removed by column truncation/reset).
- Add a multi-column regression test in `crates/strata-fs/src/app/navigation/tests/sorting.rs` starting a Duration/Dimensions sort in column 0, sorting column 1 mid-fill, and asserting both columns complete with the expected sorted order.

## Resolution

Keyed `pending_sorts` (including `applied` and requested preferences) and `sort_awaiting_fill` per column depth in `Browser`, updated `begin_sort(depth)`, `cancel_pending_sort_for(depth)`, truncation (`retain_sort_work`), reset (`cancel_sort_work`), publication completion, and per-column `SortResync` in-flight tracking so sorting one column never cancels or blocks another column's in-flight sort. Added multi-column Duration/Dimensions regression tests in `crates/strata-fs/src/app/browser/sort_settings/tests.rs`.
