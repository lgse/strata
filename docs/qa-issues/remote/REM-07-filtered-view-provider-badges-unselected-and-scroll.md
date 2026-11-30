---
id: REM-07
title: "Provider badges in filtered/search List and Icons views fail when unselected and ignore scroll past 200 items"
status: fixed
severity: P2
area: remote
source_pass: pass1
category: "Rune Bug"
feature_nodes: [remote/file-providers/external]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# REM-07: Provider badges in filtered/search List and Icons views fail when unselected and ignore scroll past 200 items

## Summary

In filtered List and Icons views (`app.filter.pane.shows()`), external file provider badges are not queried or rendered whenever no filtered row is currently selected. Additionally, filtered views always query only indices `0..len.min(200)` instead of `pane.collection().visible_range()`, so scrolling past item 200 leaves all subsequent rows without badges.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `ver-rem` session with `mockcloud` provider returning `"badge": "ok", "description": "Synced offline"` for all paths, entering a fresh folder `subfilter/` with 5 files (`item_1.txt`..`item_5.txt`) in List view (`Ctrl+3`) and opening the pane filter (`Ctrl+F` → type `"item"`):
    - Before selecting any row (`focus: text-input#filter-1-field`):
      ```text
      list-item#row-4 role="list item" name="item_1.txt" description="item_1.txt" (201,106 999x41)
      list-item#row-5 role="list item" name="item_2.txt" description="item_2.txt" (201,147 999x41)
      ...
      ```
      Zero rows have provider badges or descriptions.
    - Immediately after pressing `Down` to select `item_1.txt`:
      ```text
      list-item#row-4 role="list item" name="item_1.txt" [selected] description="item_1.txt, mockcloud: Synced offline" [focused] (201,106 999x41)
      list-item#row-5 role="list item" name="item_2.txt" description="item_2.txt, mockcloud: Synced offline" (201,147 999x41)
      ```
      All 5 rows immediately receive badges.

## Reproduction Steps

1. Install a working external file provider (e.g., `mockcloud`) that returns a badge and description on `"query"`.
2. Create a subfolder `subfilter/` with 5+ files (`item_1.txt`..`item_5.txt`) (or >200 files to also exercise the scroll cutoff).
3. Launch Strata, switch to List view (`{"key":"ctrl+3"}`) or Icons view (`{"key":"ctrl+2"}`), enter `subfilter/`, and open the pane filter without selecting a result:
   ```json
   {"key":"ctrl+f"}
   {"type":"item"}
   {"wait":400}
   {"query":"tree"}
   ```
4. Observe that none of `item_1.txt`..`item_5.txt` display provider badges or descriptions until a row is selected (`{"key":"Down"}`).

## Expected vs Actual

- **Expected**: Matching `main`, visible rows in filtered List and Icons views receive provider badge queries and render badges regardless of whether any row is selected, and scrolling beyond row 200 queries the visible viewport range.
- **Actual**: When no filtered row is selected, `pane_visible_rows` returns an empty `Vec` so zero badges are queried or presented; when a row is selected, only rows `0..min(len, 200)` are ever queried regardless of scroll position.

## Root Cause

- `crates/strata-app/src/file_providers.rs:400-408`:
  ```rust
  fn pane_visible_rows(pane: &Pane, app: &App) -> Vec<(usize, EntryId)> {
      if app.filter.pane.shows() {
          let Some((_, depth)) = crate::filter::targets::selected_with_depth(app) else {
              return Vec::new();
          };
          let source = app.filter.pane.source();
          let len = source.len().min(protocol::PATH_LIMIT);
          return (0..len).map(|i| (depth, source.id_at(i))).collect();
      }
  ```
  1. It derives `depth` from `filter::targets::selected_with_depth(app)`, which returns `None` when nothing is selected in the filtered pane.
  2. Unlike the unfiltered branch at lines `414-420`, it never inspects `pane.collection().visible_range()` and hardcodes `0..len.min(protocol::PATH_LIMIT)`.
- **Main reference**: `src/ui/file_providers.rs:149-196,654-675`.

## Proposed Fix

1. In `crates/strata-app/src/file_providers.rs:400-408`, resolve the filtered pane's depth without requiring an active selection (e.g., `pane.depth().or_else(|| app.browser.active_depth())` or the depth owned by `app.filter.pane`).
2. Compute the queried index range using `pane.collection().visible_range()` (falling back to `0..len.min(protocol::PATH_LIMIT)` only when `visible_range().is_empty()`), matching lines `414-420`.
3. Add unit/offscreen tests in `crates/strata-app/src/file_providers/tests.rs` verifying provider badges in filtered List and Icons views both with no selection and when scrolled past index 200.

## Resolution

- Updated `pane_visible_rows` in `crates/strata-app/src/file_providers.rs` to resolve the filtered pane's depth directly from `pane.depth().or_else(|| app.browser.active_depth())` instead of calling `filter::targets::selected_with_depth(app)`.
- Replaced the hardcoded `0..source.len().min(protocol::PATH_LIMIT)` slice with `visible_row_range(source.len(), app.filter.pane.collection().visible_range())`, reading the filtered pane's own `CollectionState` and falling back to `0..len.min(protocol::PATH_LIMIT)` when the visible range is empty or lies past a shrunk result length (and shared `visible_row_range` with unfiltered panes and `Columns::visible_rows`).
- Added unit and offscreen tests in `crates/strata-app/src/file_providers/tests.rs` covering filtered List and Icons views with zero selection and with >200 filtered items scrolled past index 200.
