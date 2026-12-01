---
id: BRW-VIEW-21
title: "Columns view omits 420 ms parent-folder pulse on empty-space click and 17% unfocused-selected open-path fill nuance"
status: fixed
severity: P3
area: browser
source_pass: pass1
category: "Parity Gap"
feature_nodes: [browser/view-modes/columns]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# BRW-VIEW-21: Columns view omits 420 ms parent-folder pulse on empty-space click and 17% unfocused-selected open-path fill nuance

## Summary

Columns view in `strata-next` omits two visual-feedback nuances from `main`: (1) clicking empty space inside a column after the root column (`depth > 0`) does not trigger a 420 ms pulse animation on its parent folder's row in the preceding column, and (2) an older open-path ancestor row that is also selected in an unfocused column renders the same flat 24% `active_path_fill` without `main`'s distinct 17% unfocused-selected open-path fill and hover-drop nuance.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified at `8c235cb5c`:
  - `crates/strata-components/src/collection/element/row.rs:481-497` (`row_fill` / `row_hover_enabled`): paints `active_parent_fill` when `active_path && active_parent`, else `active_path_fill` for all other `active_path` rows, with no branch differentiating `selected && !focused` on older open-path rows and no pulse animation state.
  - Searching `crates/strata-components/src/columns/` and `collection/` for `pulse` / `420` returns zero matches.

## Reproduction Steps

1. In **Columns** view (`Ctrl+1`), drill down two or more levels (`deep/level-1/level-2`).
2. Click empty space below the entries inside the `level-1` or `level-2` column (with animations enabled).
3. Observe that the parent folder row in the preceding column does not pulse for 420 ms.
4. Inspect an older ancestor open-path row (`deep` in column 0) that is selected while column 2 is focused: observe that it has no distinct unfocused-selected 17% accent state or hover-drop behavior.

## Expected vs Actual

- **Expected** (`main` `src/ui/browser/columns/state.rs:209`, `src/style.css:5523, 5541-5546`):
  1. Clicking empty space in a column at `depth > 0` pulses the corresponding parent row in column `depth - 1` for 420 ms (respecting reduced-motion / `look.animations`).
  2. An older open-path row that is also selected in an unfocused column renders a 17% accent fill over the dimmed selection (dropped under pointer hover unless in keyboard navigation or a context menu is open).
- **Actual**: Neither the 420 ms parent-row pulse nor the 17% unfocused-selected open-path fill state exists in `strata-next`.

## Root Cause

- `crates/strata-components/src/columns/view.rs:648-650`: empty-space click in a column does not start a 420 ms parent-row pulse timer on column `depth - 1`.
- `crates/strata-components/src/collection/element/row.rs:481-497`: `row_fill()` and `row_hover_enabled()` only model `active_parent` and generic `active_path` fills without a separate unfocused-selected open-path token/branch.

## Proposed Fix

- Add a 420 ms parent-row pulse state to `ColumnsState` triggered on empty-space click when `depth > 0` (no-op when `!look.animations`), driving a brief highlight transition on the parent folder row in column `depth - 1`.
- Add the unfocused-selected older open-path fill token and hover gating in `strata-components/src/collection/element/row.rs:481-497`, verifying contrast across light, dark, and high-contrast themes.
- Add unit/offscreen tests in `crates/strata-components/src/columns/` verifying pulse start/expiry and reduced-motion bypass.

## Resolution

- Added a 420 ms parent-folder pulse state to `ColumnsState` triggered on empty-space click in columns at `depth > 0`, gated on `look.animations && !cx.is_reduced_motion()`, rendered as an eased-out `Sequence` overlay (`collection.active_path_pulse.fill` over `collection.active_parent.fill` matching `main`'s 52% -> 38% -> 28% keyframes), expiring cleanly with zero lingering wakeups and clearing on column truncation/reset or mid-pulse motion disable while invalidating only the pulsing parent row's memo.
- Added `collection.active_path_unfocused.fill` (17% accent) in `strata-kit` and wired `row_fill()` / `row_hover_enabled()` / `hover_fill()` in `crates/strata-components/src/collection/element/row.rs` with `CollectionState::set_context_selection` synced from open context menus so selected older open-path rows in unfocused columns paint the 17% fill and drop it under pointer hover unless in keyboard navigation or held by an open context menu.
- Added behavioral tests in `crates/strata-components/src/columns/tests/drawn.rs`, `crates/strata-components/src/collection/element/tests.rs`, and `crates/strata-kit/src/slots/tests.rs`.
