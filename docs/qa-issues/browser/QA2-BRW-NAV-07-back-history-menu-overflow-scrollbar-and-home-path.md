---
id: QA2-BRW-NAV-07
title: "Back-history menu ignores 400 px max-height cap, overlaps footer bar, draws scrollbar through `BACK TO` header, and shows `~/` for Home"
status: fixed
severity: P2
area: browser
source_pass: pass2
category: "UI/Visual Bug"
feature_nodes: [browser/navigation/back-history]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-BRW-NAV-07: Back-history menu ignores 400 px max-height cap, overlaps footer bar, draws scrollbar through `BACK TO` header, and shows `~/` for Home

## Summary

The Back-history menu in List and Icons view exhibits three parity/visual bugs that remain present on repinned Rune `81d3d067`: (1) it lacks `main`'s 400 px max-height cap, growing to 685 px and overlapping the bottom footer bar (`F1 Shortcuts`); (2) its header (`BACK TO`) is placed inside the scroll container, so the cyan scrollbar thumb extends all the way up through the `BACK TO` header row; and (3) the Home entry's subtitle displays `"~/"` instead of `"~"`.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `ver-brw-nav` run on Rune `81d3d067` (List view, 19 back-history entries including Home, `1200×760` window):
    ```text
    menu#pane-history-menu role="menu" name="Back history" (207,66 360x685)
        menu-item#pane-history-item-back-17 role="menu item" name="~" description="~/" (209,815 356x42)
    ```
  - Rendered screenshot (`qa2-brw-nav-07-81d3d067.png`) confirms:
    1. The menu extends down to `y=751` (685 px tall), covering the bottom footer bar (`y=728..760`, `F1 Shortcuts`).
    2. The cyan scrollbar thumb runs up to the very top right edge of the menu, flush beside the `BACK TO` header row instead of starting below the header divider.
    3. Home renders subtitle `"~/"` instead of `"~"`.
  - Source check:
    - `crates/strata-app/src/pane_header/mod.rs:245-253` builds `ContextMenu` with no 400 px max-height cap.
    - `crates/strata-components/src/context_menu/view.rs:251-274, 313-321, 637-657` inserts `header_entries(...)` inside `list` before wrapping `list` in `scroll_body(...)`, placing the header inside the scrollable area with the scrollbar spanning from `y = 0`.
    - `crates/strata-app/src/pane_header/history.rs:40-45` (`abbreviate`) computes `format!("~/{}", rest.display())` even when `rest` is empty (`Path::new("")`), producing `"~/"`.

## Reproduction Steps

1. Start a live QA session at `1200×760`, switch to List view (`Ctrl+3`), visit Home (`Alt+Home`), and visit 18 subfolders (`d01`..`d18`).
2. Right-click `Back (Alt+←)` and inspect the tree and screenshot:
   ```bash
   "$QA" ver-brw-nav send '{"click":{"role":"button","name":"Back (Alt+←)"},"button":3}'
   "$QA" ver-brw-nav send '{"query":"tree"}' | jq -r .result | grep -E "pane-history-menu|pane-history-item-back-17"
   "$QA" ver-brw-nav screenshot qa2-brw-nav-07.png
   ```

## Expected vs Actual

- **Expected**: Per `browser/navigation/back-history` (`lgse/strata#1977`), a back-history list taller than `400 px` scrolls inside a `400 px` max-height viewport (never covering the footer), the `BACK TO` header remains pinned above the scrolling list so the scrollbar begins below the header divider, and Home abbreviates cleanly to `"~"`.
- **Actual**: The menu grows to `685 px` covering the bottom footer bar, the scrollbar extends up through the `BACK TO` header, and Home displays subtitle `"~/"`.

## Root Cause

- `strata-next`:
  - `crates/strata-app/src/pane_header/mod.rs:245-253` & `crates/strata-components/src/context_menu/view.rs:637-657`: `ContextMenu` offers no `.max_height(f32)` cap on the scroll viewport, so `popover::fit_scroll` expands to nearly the entire window height (685 px).
  - `crates/strata-components/src/context_menu/view.rs:251-274, 316-321`: `header_entries` are appended as children of `list` inside `scroll_body` rather than placed as a fixed non-scrolling sibling above `scroll_body`.
  - `crates/strata-app/src/pane_header/history.rs:40-45`: `abbreviate` unconditionally formats `"~/{}"` without handling `rest.as_os_str().is_empty()`.

## Proposed Fix

1. Add an optional `.max_height(f32)` builder on `strata_components::ContextMenu` (clamping `scroll_body`'s viewport height) and pass `.max_height(400.0)` in `crates/strata-app/src/pane_header/mod.rs:245-253`.
2. In `crates/strata-components/src/context_menu/view.rs:248-322`, render `header_entries` (title + divider) above `scroll_body` inside `frame` so the header stays pinned and the scrollbar starts strictly below the header divider.
3. In `crates/strata-app/src/pane_header/history.rs:40-45`, return `"~".to_owned()` when `rest.as_os_str().is_empty()` (matching `strata-desktop`'s `abbreviate_home`).
4. Add unit/layout tests covering: (a) 20-item back-history menu height `<= 400 px` (plus header), (b) scrollbar top Y below header divider, and (c) `abbreviate(home, home) == "~"`.

## Resolution

- Added `ContextMenu::max_height(f32)` in `crates/strata-components/src/context_menu/` to cap the top-level menu height (while still allowing `anchored_fit` to clamp further in shorter windows) and passed `MAX_HEIGHT = 400.0` for the back-history menu in `crates/strata-app/src/pane_header/`.
- Moved `ContextMenu` header lines and the header divider out of the scrollable row list into a pinned non-scrolling header block above the scroll viewport, keeping the `BACK TO` header stationary on scroll and starting the scrollbar strictly below the header divider.
- Updated `pane_header::history::abbreviate` to return `"~"` when `path.strip_prefix(home)` yields an empty relative path instead of `"~/"`.
- Added behavioral regression tests in `crates/strata-components/src/context_menu/tests.rs`, `crates/strata-app/src/pane_header/history/tests.rs`, and `crates/strata-app/src/pane_header/tests.rs`.
