---
id: BRW-SEL-18
title: "Arrow navigation from file lists to pane/column headers and header keyboard focus (Up, Left/Right, Down, Shift+Tab) are missing"
status: fixed
severity: P1
area: browser
source_pass: pass1
category: "Parity Gap"
feature_nodes: [browser/selection/keyboard-navigation]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# BRW-SEL-18: Arrow navigation from file lists to pane/column headers and header keyboard focus (`Up`, `Left`/`Right`, `Down`, `Shift+Tab`) are missing

## Summary

Keyboard navigation between file listings and their pane/column headers is missing across Columns, Icons, and List views. Pressing `Up` from row 0 (or an empty folder) is dropped in all three views, Columns header controls (`Empty Trash`, `New Folder`, `Refresh`, `Sort`, `Filter`) are explicitly marked `.focusable(false)` making them completely unreachable via either `Up` or `Shift+Tab`, and Icons/List pane headers lack `Left`/`Right`/`Down` arrow routing.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `ver-brw-sel` session on Rune `81d3d067`:
    - In List view with `alpha-folder` (row 0) selected and focused, sending `{"key":"Up"}` left `focused: "alpha-folder"` unchanged (never entering the pane header).
    - In Columns view (verified in Pass 2 `qa2-brw-sel` and `ver-brw-sel`), pressing `Up` from row 0 stays on row 0 and never enters the column header.
  - Verified directly in source:
    - `crates/strata-app/src/single/mod.rs:551-552` drops `Intent::Edge(Direction::Up)` with comment `// The pane header an edge moves to is another package's part. _ => {}`.
    - `crates/strata-app/src/columns/intents.rs:143-233` ignores `Intent::Edge(Direction::Up)`.
    - `crates/strata-app/src/pane_header/actions.rs:78-94`, `crates/strata-app/src/filter/mod.rs:838`, and `crates/strata-app/src/sort/mod.rs:97-98` explicitly build Columns header buttons with `.focusable(false).no_focus_ring()`.

## Reproduction Steps

1. Launch Strata in List view (`Ctrl+3`) or Columns view (`Ctrl+1`) on a non-empty folder with `Keep arrows in file list` disabled (default).
2. Send:
   ```json
   {"select":{"entry":"alpha-folder"}}
   {"key":"Up"}
   {"query":"state"}
   ```
3. Observe `focused` remains `"alpha-folder"` instead of moving into the pane/column header controls.
4. In Columns view, press `Shift+Tab` from a focused listing; observe focus skips all column header buttons (`Refresh`, `Sort`, `Filter`) because they are `.focusable(false)`.

## Expected vs Actual

- **Expected**: Matching `main` (`lgse/strata#58`, `#358`, `#555`, `#1088`, `#1533`):
  - `Up` from the first entry (or an empty folder) in Columns, Icons, or List moves focus into that column's or pane's header controls (unless `Keep arrows in file list` is enabled).
  - `Left`/`Right` traverse enabled header controls (and across neighboring columns' headers in Columns; in Icons/List `Left` from the first header control moves to the sidebar).
  - `Down` returns focus to the listing without altering selection.
  - `Shift+Tab` from a Columns listing steps through the open column filter and then its header buttons.
- **Actual**: `Up` from row 0 does nothing in all three views, Columns header buttons are unfocusable via any keyboard key, and pane headers lack arrow routing.

## Root Cause

- `crates/strata-app/src/single/mod.rs:551-552`: `Intent::Edge(Direction::Up)` falls through to `_ => {}`.
- `crates/strata-app/src/columns/intents.rs:155-231`: handles `ColumnsIntent::LeftOfRoot` but has no handler for `Intent::Edge(Direction::Up)` from column listings.
- `crates/strata-app/src/pane_header/actions.rs:80, 85, 92`, `crates/strata-app/src/filter/mod.rs:838`, and `crates/strata-app/src/sort/mod.rs:97-98`: Columns header buttons explicitly opt out of focus with `.focusable(false).no_focus_ring()`.
- `crates/strata-app/src/pane_header/mod.rs`: lacks `Left`/`Right`/`Down` arrow handlers between header controls, sidebar, and listing.
- Reference in `main`: `src/ui/focus_navigation.rs`, `src/ui/browser/tab_stops.rs`, `src/ui/browser/view_navigation.rs`.

## Proposed Fix

1. Handle `Intent::Edge(Direction::Up)` in `crates/strata-app/src/single/mod.rs` and `crates/strata-app/src/columns/intents.rs` (respecting `keep_arrows_in_file_list`), focusing the first enabled header control (or open filter field if mounted).
2. Remove `.focusable(false)` from Columns header action buttons (`pane_header/actions.rs`, `filter/mod.rs`, `sort/mod.rs`) so they participate in `Shift+Tab` and keyboard arrow navigation with keyboard-only focus rings.
3. Implement `Left`/`Right`/`Down` arrow routing across Icons/List pane header controls and Columns column headers (mirroring `sidebar/header.rs`), including `Left` from the leftmost header control into the sidebar and `Down` back to the listing without changing selection.
4. Add hosted keyboard tests mirroring `arrow-keys-move-focus.jsonl` and `arrow-keys-move-focus-remaining.jsonl`.

## Resolution

- Handled `Intent::Edge(Direction::Up)` in `crates/strata-app/src/single/mod.rs` and `crates/strata-app/src/columns/intents.rs` so `Up` (and `k` when type-to-search is disabled) from row 0 or an empty folder enters the first enabled pane/column header control when no filter is open and `arrow_navigation_scoped` / 10xer mode are off.
- Removed `.focusable(false).no_focus_ring()` from Columns header action buttons (`pane_header/actions.rs`, `sort/controls.rs`, `filter/mod.rs`, and `strata-components/src/columns/column.rs`), wired `buttons::on_return` / `.press_on_return()` with `.tab_index(-1)` so Columns remains one Tab stop while header buttons participate in keyboard navigation and `Shift+Tab`, kept filtered-column blur logic aware of column header buttons (`filter/blur.rs`), and removed the obsolete non-focusable `in_columns` sort-menu focus workaround (`sort/mod.rs`).
- Added `crates/strata-app/src/pane_header/nav.rs` for `Left`/`Right`/`Down` arrow routing across enabled pane/column header controls (including stepping across neighboring column headers, entering the sidebar from the leftmost control, and returning via `Down` to the open filter field or listing without altering selection) and `Tab`/`Shift+Tab` routing through Columns listings, open column filter fields, and column header controls, while preserving 10xer mode's `tenxer_header` handling.
- Added 16 behavioral offscreen tests in `crates/strata-app/src/pane_header/nav/tests.rs`.
