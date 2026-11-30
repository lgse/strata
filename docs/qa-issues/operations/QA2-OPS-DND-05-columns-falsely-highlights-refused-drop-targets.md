---
id: QA2-OPS-DND-05
title: "Columns view falsely highlights refused drop targets with a bright cyan drop-target border"
status: fixed
severity: P2
area: operations
source_pass: pass2
category: "UI/Visual Bug"
feature_nodes: [operations/drag-and-drop, browser/view-modes/columns]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-OPS-DND-05: Columns view falsely highlights refused drop targets with a bright cyan drop-target border

## Summary

In **Columns** view, dragging an entry over a **refused** drop target — such as the item's own source column background (self-drop) or an open descendant column of a dragged folder — lights up the entire column with a bright cyan drop-target border, falsely signaling that the drop will be accepted even though releasing performs a no-op refusal. List and Icons views correctly suppress any drop-target highlight on refused targets.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live QA (`ver-ops-dnd`, Rune `81d3d067`):
    - Screenshot `ver-dnd-self-bg.png`: dragging `readme.md` onto the empty background of its own root column renders a bright cyan drop-target border around the entire root column.
    - Screenshot `ver-dnd-descendant.png`: dragging `documents` onto `documents/child_dir` renders a bright cyan drop-target border around the entire `documents` column.
  - Source verified at `crates/strata-app/src/columns/intents.rs:290-328` and `crates/strata-components/src/columns/state.rs:330-333`.

## Reproduction Steps

1. **Case 1 — Self-folder background drop in Columns**:
   ```json
   {"drag":{"from":{"entry":"readme.md","dir":"<ROOT>"},"to":{"background":true,"dir":"<ROOT>"}},"steps":10,"release":false}
   ```
   Capture a screenshot before `{"button_up":1}`: observe the entire `<ROOT>` column is outlined in bright cyan despite being a refused self-drop.
2. **Case 2 — Folder onto its own open descendant column in Columns**:
   ```bash
   mkdir -p "$FIXTURE/documents/child_dir"
   ```
   ```json
   {"select":{"entry":"documents","dir":"<ROOT>"}}
   {"wait":{"entry":"child_dir","dir":"documents"}}
   {"drag":{"from":{"entry":"documents","dir":"<ROOT>"},"to":{"entry":"child_dir","dir":"documents"}},"steps":12,"release":false}
   ```
   Capture a screenshot before `{"button_up":1}`: observe the entire `documents` column is outlined in bright cyan despite being refused.

## Expected vs Actual

- **Expected**: A column whose drop action is refused (`DropHover::Rejecting`) must not render a cyan drop-target border highlight (matching List and Icons views, while still allowing edge autoscroll if desired).
- **Actual**: `ColumnsState::drop_column()` returns `Some(depth)` whenever the pointer is inside a column during a URI drag regardless of whether the target accepts or rejects the drop, lighting up the entire refused column border in cyan.

## Root Cause

- `crates/strata-app/src/columns/intents.rs:290-328`:
  - `strip_hover` records `app.columns.strip_refused = (hover == DropHover::Rejecting).then(|| offer.offers(URI_LIST))` — so for a refused URI drag, `strip_refused` is `Some(true)`.
  - `strip_move` (line `298`) checks `if app.columns.strip_refused != Some(false)` — which is `true` for `Some(true)` — and calls `strip_over(app, Some(point), tx)`.
  - `strip_over` (lines `305-309`) correctly filters `target` on `app.columns.strip_refused.is_none()` (preventing `col.collection.set_drop_over(...)`), **but still calls `app.columns.state.drag_over(at)` with `Some(point)` unconditionally** (line `309`).
- `crates/strata-components/src/columns/state.rs:330-333`: `ColumnsState::drop_column()` returns `self.drag.pointer().and(self.drag.hovered())`, which drives the cyan column border highlight even when the hovered column is rejecting the drop.

## Proposed Fix

1. Separate horizontal strip edge-autoscroll pointer tracking from accepted drop-column highlighting in `crates/strata-components/src/columns/state.rs` (or pass `accepted: bool` / `drop_column: Option<usize>` into `state.drag_over(at, accepted)` from `crates/strata-app/src/columns/intents.rs:305-309`), so `drop_column()` returns `None` whenever `app.columns.strip_refused.is_some()` (or when hovering a specific folder row inside the column if only the row should highlight).
2. Add an offscreen regression test in `crates/strata-app/src/columns/tests/` asserting `app.columns.state.drop_column() == None` while hovering a self-column background or a dragged folder's own descendant column.

## Resolution

- Separated drop-column highlight gating from edge-autoscroll pointer tracking in `ColumnsState::drop_column()` (`crates/strata-components/src/columns/state.rs`): `drop_column()` now returns `Some(depth)` only when the hovered column has an accepted background drop (`DropOver::Background`), keeping refused targets (self-column background, dragged folder's own descendant column, read-only columns) and folder-row targets unhighlighted at the column level while preserving horizontal/vertical edge autoscroll.
- Updated `ColumnsView::drag_over` and `drive` (`crates/strata-components/src/columns/view.rs`) to track highlight changes via `drop_column()`, cleared column `DropOver` in `ColumnsState::reset()` and on refused `strip_hover` in `crates/strata-app/src/columns/intents.rs`, and updated the `c2-drop-column` gallery scene accordingly.
- Added component and offscreen regression tests in `crates/strata-components/src/columns/tests/drawn.rs` and `crates/strata-app/src/columns/tests/dnd.rs`.
