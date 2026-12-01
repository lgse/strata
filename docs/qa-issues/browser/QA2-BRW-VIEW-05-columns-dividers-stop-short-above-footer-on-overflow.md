---
id: QA2-BRW-VIEW-05
title: "Miller Columns vertical column dividers terminate 10 px short above the footer when horizontal overflow occurs"
status: fixed
severity: P2
area: browser
source_pass: pass2
category: "UI/Visual Bug"
feature_nodes: [browser/view-modes/columns, browser/scrolling]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-BRW-VIEW-05: Miller Columns vertical column dividers terminate 10 px short above the footer when horizontal overflow occurs

## Summary

Whenever the Miller Columns strip overflows horizontally (e.g., after drilling down 4+ folder levels), `columns_row()` adds `pb(bar.edge + bar.band())` (`10 px`) to the entire columns row even though the horizontal scrollbar is a hidden overlay (`opacity: 0.0` at rest). Every column shell and vertical column divider line (`columns-col-*-edge-line`) shrinks from `692 px` to `682 px`, terminating 10 px short in mid-air above the footer border.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live QA (`ver-brw-views` on Rune `81d3d067`): Drilled down 5 levels (`deep/level-1/level-2/level-3/level-4`) in Columns view (`1200×760`) and queried elements:
    ```text
    columns-strip [201.0, 36.0, 998.0, 692.0]
    columns-slot-3 [-1.0, 36.0, 300.0, 682.0]
    columns-col-3-edge-line [298.0, 36.0, 1.0, 682.0]
    columns-slot-4 [299.0, 36.0, 300.0, 682.0]
    columns-col-4-edge-line [598.0, 36.0, 1.0, 682.0]
    columns-slot-5 [599.0, 36.0, 300.0, 682.0]
    columns-col-5-edge-line [898.0, 36.0, 1.0, 682.0]
    columns-strip-bar [201.0, 714.0, 998.0, 14.0]
    ```
    Visually confirmed in `ver-qa2-brw-view-04-columns-left.png`: all visible vertical column dividers stop cleanly 10 px above the bottom footer border.
  - Source verified at `crates/strata-components/src/columns/view.rs:1060-1065`.

## Reproduction Steps

1. Open Strata in **Columns** view (`1200×760`) and drill down 4+ levels (`deep/level-1/level-2/level-3/level-4`) so the columns strip overflows horizontally.
2. Observe the bottom of each vertical column divider line above the footer bar while at rest (overlay horizontal scrollbar hidden).
3. Query `{"query":"elements"}` and compare `columns-strip` height (`692.0`) against `columns-col-*-edge-line` height (`682.0`).

## Expected vs Actual

- **Expected**: Vertical column divider lines (and column shells) extend all the way to the footer border (`692 px`), while any bottom scrollbar clearance applies only to the scrollable entry list content (or only when non-overlay scrollbars are reserved, never shortening the divider lines).
- **Actual**: `columns_row()` applies `.pb(bar.edge + bar.band())` to the outer `row()` holding all column shells, shortening every column shell and vertical divider line by `10 px` whenever `strip_overflows_now` is true.

## Root Cause

- `crates/strata-components/src/columns/view.rs:1056-1068`:
  ```rust
  if overflows {
      let bar = BarLook::strip(p.look);
      content = content.pb(bar.edge + bar.band());
  }
  ```
  Applying bottom padding to `content` (`row().key("columns")`) shrinks every child `column::shell(sh, s, depth)` — including its full-height vertical divider (`columns-col-*-edge-line`) — by `10 px`, even though `with_bar` (`lines 1082-1089`) draws `columns-strip-bar` as an overlay above the viewport.

## Proposed Fix

- Remove `.pb(bar.edge + bar.band())` from the outer `columns` row in `crates/strata-components/src/columns/view.rs:1062-1065` so column shells and `columns-col-*-edge-line` dividers always span the full `h_full()` height of `columns-strip` down to the footer border.
- If bottom entry-list clearance is desired so the last row in a column does not sit directly beneath an active horizontal strip bar, apply that bottom inset only inside each column's entry scroll area (`collection` content bottom padding), leaving the column shell and vertical divider full height.
- Add a layout test in `crates/strata-components/src/columns/` asserting `columns-col-*-edge-line` height equals `columns-strip` height when `strip_overflows` is true.

## Resolution

- Removed `.pb(bar.edge + bar.band())` from the outer `columns` row in `crates/strata-components/src/columns/view.rs` (`columns_row`) so column shells, vertical divider lines (`columns-col-*-edge-line`), and resize handles (`columns-col-*-edge`) always span the full height of `columns-strip` down to the footer border.
- Applied the horizontal strip scrollbar bottom clearance (`bar.edge + bar.band()` when `strip_overflows` is true) inside each column's `Collection` via `.viewport_bottom_pad(...)` in `crates/strata-components/src/columns/view.rs` (`collection` / `strip_bottom_pad`), matching `ListTable` so the last row and each column's vertical scrollbar remain clear of the horizontal strip bar band without shortening column dividers.
- Added regression test `column_dividers_and_shells_span_full_strip_height_when_overflowing` in `crates/strata-components/src/columns/tests/scrollbar.rs` covering populated and empty columns under horizontal overflow.
