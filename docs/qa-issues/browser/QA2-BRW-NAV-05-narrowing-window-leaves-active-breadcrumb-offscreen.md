---
id: QA2-BRW-NAV-05
title: "Narrowing the window leaves the active breadcrumb scrolled off-screen to the right"
status: fixed
severity: P2
area: browser
source_pass: pass2
category: "UI/Visual Bug"
feature_nodes: [browser/navigation/location-bar]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-BRW-NAV-05: Narrowing the window leaves the active breadcrumb scrolled off-screen to the right

## Summary

When viewing a deeply nested path (or long folder name) whose breadcrumbs overflow horizontally, narrowing the window leaves the active (rightmost) breadcrumb scrolled completely off the right edge of the breadcrumb viewport. The active folder only snaps back into view after opening and cancelling the location editor (`Ctrl+L`, `Escape`).

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `ver-brw-nav` run on Rune `81d3d067` in a 10-level nested path (`lvl_01_...` .. `lvl_10_jjjjjjjjjjjjjjjjjjjjjjjj`):
    - At `1200×760`: `scroll-view#location-crumbs (32,6 990x24)` (right edge `x=1022`), active crumb `lvl_10_...` at `(736,8 242x20)` (visible).
    - After `{"resize":{"width":600,"height":600}}`: `scroll-view#location-crumbs (32,6 390x24)` (right edge `x=422`), active crumb `lvl_10_...` remains at `(736,8 242x20)` — completely off-screen (`x=736 > 422`).
    - After `ctrl+l` + `Escape`: active crumb snaps back into view at `(136,8 242x20)`.
  - Source check: `crates/strata-components/src/location_bar/crumbs.rs:71-75` only calls `tx.scroll_to_x(reveal_key.clone(), f32::MAX)` when `access(s).take_reveal()` is true (navigation or edit exit), never when the breadcrumb strip viewport width shrinks.

## Reproduction Steps

1. Navigate into a deep nested path (e.g., 10 nested 30-char folders) at `1200×760`:
   ```bash
   "$QA" ver-brw-nav send '{"key":"ctrl+l"}' '{"type":"<FIXTURE>/deep/lvl_01_.../lvl_10_jjjjjjjjjjjjjjjjjjjjjjjj"}' '{"key":"Return"}' '{"wait_ms":300}'
   "$QA" ver-brw-nav send '{"query":"tree"}' | jq -r .result | grep -E "location-crumbs|lvl_10"
   ```
2. Narrow the window to `600×600` and inspect breadcrumb coordinates:
   ```bash
   "$QA" ver-brw-nav send '{"resize":{"width":600,"height":600}}'
   "$QA" ver-brw-nav send '{"query":"tree"}' | jq -r .result | grep -E "location-crumbs|lvl_10"
   ```
3. Press `Ctrl+L` then `Escape` and note that `lvl_10` immediately snaps back into the visible `[32..422]` range.

## Expected vs Actual

- **Expected**: When the breadcrumb strip is pinned to the end (showing the active folder) and the window narrows, the scroller stays pinned to the right edge so the active folder breadcrumb remains visible.
- **Actual**: The horizontal scroll offset remains unchanged on resize, pushing the active folder breadcrumb off-screen to the right.

## Root Cause

- `strata-next`: `crates/strata-components/src/location_bar/crumbs.rs:71-75` runs `tx.scroll_to_x(reveal_key, f32::MAX)` solely when `LocationBarState::take_reveal()` is set (on path change or leaving edit mode). Resizing the window shrinks `scroll-view#location-crumbs` without triggering `scroll_to_x(reveal_key, f32::MAX)` even when the strip was already scrolled to its right edge.

## Proposed Fix

1. Track whether the breadcrumb scroller is currently pinned at the right edge (using `ScrollPos` from `on_scroll_offset`, e.g., `pos.at_end()` or `offset + viewport >= content - 1.0`) and track the last viewport width in `LocationBarState`.
2. In `crates/strata-components/src/location_bar/crumbs.rs:71-75` (or an `on_layout_tx` on the viewport), when the viewport width changes while pinned at the right edge, call `tx.scroll_to_x(reveal_key, f32::MAX)` to keep the active crumb visible without disturbing users who intentionally scrolled left to inspect ancestors.
3. Add a layout test in `crates/strata-components/src/location_bar/` resizing a deep breadcrumb trail from `1200` down to `600` and asserting the active crumb remains within the viewport bounds.

## Resolution

- Tracked right-edge pinning (`EndPin`) in `crates/strata-components/src/location_bar/state.rs`, updated from `on_scroll_offset` (`ScrollPos`) so layout/resize reports (`ScrollSource::None`) preserve an existing pin while deliberate left scrolls unpin and returning to the end (or fitting without overflow, navigating, or exiting edit mode) re-pins.
- Wired `on_layout_tx` on the breadcrumb scroll viewport (and content row) in `crates/strata-components/src/location_bar/crumbs.rs` to call `tx.scroll_to_x(viewport, f32::MAX)` with `tx.live_only()` whenever pinned and lagging behind `max[0]`.
- Added behavioral regression tests in `crates/strata-components/src/location_bar/tests.rs` covering overflowing narrow resize, non-overflowing-to-overflowing narrow resize, preserving manual left scrolls across narrow resizes, re-pinning upon scrolling back to the end, and re-pinning after exiting edit mode or navigating.
