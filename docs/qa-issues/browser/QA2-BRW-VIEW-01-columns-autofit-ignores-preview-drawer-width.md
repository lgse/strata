---
id: QA2-BRW-VIEW-01
title: "Miller Columns autofit ignores reserved/open Preview drawer width, clipping text, hiding the active child column, and crushing the Preview drawer"
status: fixed
severity: P1
area: browser
source_pass: pass2
category: "UI/Visual Bug"
feature_nodes: [browser/view-modes/columns, preview/preview-panel/layout]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-BRW-VIEW-01: Miller Columns autofit ignores reserved/open Preview drawer width, clipping text, hiding the active child column, and crushing the Preview drawer

## Summary

Double-clicking a Miller Column's resize edge to autofit a column containing a long filename computes its width cap from the full `split_width` minus only the 1 px divider line — completely ignoring the width of a reserved or open Preview drawer slot. As a result, autofit expands the column up to `998 px` inside a `698 px` `#columns-strip`, hard-clipping the filename mid-character, pushing the active child column completely off-screen, and crushing or pushing an opened Preview drawer completely off the right edge of the window.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live QA (`ver-brw-views` on Rune `81d3d067`): In a `1200×760` window containing a 118-char and 240-char filename plus subfolder `tall/`, selected `tall` (reserving `preview-slot [899.0, 36.0, 301.0, 692.0]`, leaving `columns-strip [201.0, 36.0, 698.0, 692.0]`), then double-clicked the root column's right resize handle (`{"click":{"pane":"<root>"},"at":["end-1","50%"],"count":2}`). Observed elements & prefs:
    - `columns-col-1-body [201.0, 36.0, 998.0, 682.0]` (`browser_column_width = 998` — `300 px` wider than `#columns-strip`!)
    - `columns-col-8-body [1199.0, 36.0, 300.0, 682.0]` (active `tall` child column pushed off-screen!)
    - Selecting `Alpha.csv` and pressing `Space` to open Preview produced:
      `preview-files [201.0, 36.0, 998.0, 692.0]`, `preview-slot [1199.0, 36.0, 1.0, 692.0]`, `preview-drawer [1200.0, 36.0, 240.0, 692.0]` — the entire Preview drawer was pushed completely off the 1200 px window (`ver-qa2-brw-view-01-preview-crushed-2.png`).
  - Source verified at `crates/strata-app/src/preview/layout.rs:65-73` (`publish_column_width_cap`).

## Reproduction Steps

1. Launch Strata in **Columns** view (`1200×760`) in a folder containing a 118+ char filename (e.g., `a_very_long_filename_..._1234567890.txt`), a file `Alpha.csv`, and a subfolder `tall/`.
2. Select `tall` (`{"click":{"entry":"tall"}}`) so `#columns-strip` is `698 px` wide with a `301 px` reserved `#preview-slot` on the right.
3. Double-click the root column's right resize handle: `{"click":{"pane":"<root>"},"at":["end-1","50%"],"count":2}`.
4. Observe `columns-col-*-body` expands to `953–998 px` (`browser_column_width` persisted), hard-clipping text at `x = 899` and pushing the active `tall` column off-screen (`x >= 1154`).
5. Click `Alpha.csv` and press `{"key":"space"}` to open the Preview drawer: observe the Preview drawer is crushed to a ~45 px sliver or pushed entirely off-screen at `x = 1200`.

## Expected vs Actual

- **Expected**: Column autofit and manual drag resizing clamp the maximum column width to the actual visible `#columns-strip` / `#preview-files` width (accounting for any open or reserved Preview drawer width and preserving minimum Preview drawer space when open), never pushing the active child column off-screen or crushing the Preview drawer.
- **Actual**: `publish_column_width_cap()` subtracts only `DrawerRules::STRATA.line` (`1.0 px`) from `split_width`, setting `cap = 998 px` even when `#columns-strip` is `698 px` wide or Preview is open.

## Root Cause

- `crates/strata-app/src/preview/layout.rs:65-73`:
  ```rust
  fn publish_column_width_cap(app: &mut App, split_width: f32) {
      let line = if app.preview.drawer.is_open() || app.preview.reserves_column_space(app) {
          DrawerRules::STRATA.line
      } else {
          0.0
      };
      let cap = (split_width - line - shell::sidebar_held_back(app)).max(0.0);
      app.columns.set_width_cap(Some(cap));
  }
  ```
  `cap` omits subtracting the reserved or open Preview drawer width (e.g., `drawer.width` / `DrawerRules::STRATA.min_drawer`), so `columns::width::fitted()` (`crates/strata-components/src/columns/width.rs:55-57`) allows autofit to grow a column across the entire `split_width`.

## Proposed Fix

- In `crates/strata-app/src/preview/layout.rs:publish_column_width_cap`, subtract the active or reserved Preview drawer width (and enforce `DrawerRules::STRATA.drawer_min` when Preview is open or reserved) so `cap` never exceeds the actual visible `#columns-strip` width.
- Also clamp/re-evaluate column width in `preview::layout` whenever opening the Preview drawer would otherwise leave less than `drawer_min` width for `#preview-drawer`.
- Add offscreen layout regression tests in `crates/strata-app/src/preview/` and `columns/` covering double-click autofit on a 120–240 char filename with reserved and open Preview drawers, asserting the active column remains visible and `#preview-drawer` keeps `width >= drawer_min` inside window bounds.

## Resolution

- Added `columns_reserved_width` in `crates/strata-components/src/preview_drawer/layout.rs` and updated `publish_column_width_cap` in `crates/strata-app/src/preview/layout.rs` (plus cached sync across preview polls and reservation changes) so the Columns width cap subtracts the active or reserved Preview drawer's divider line and minimum width (including any manual minimum).
- Hardened `preview_drawer::solve` so an oversized focused column can no longer collapse `solved.width` below the drawer's floor while `solved.fits` is true, keeping `#preview-drawer` inside window bounds even after window shrinks or previously widened columns.
- Extracted `ColumnsState::narrow_to_cap` and applied it when opening or re-reserving the Preview drawer in Columns, and called `reveal_active` after column autofit and drag-resize commits so the active column stays visible inside `#columns-strip`.
- Added unit and offscreen regression tests in `crates/strata-components/src/preview_drawer/tests.rs` and `crates/strata-app/src/preview/layout/tests.rs`.
