---
id: QA2-APP-06
title: "Header Appearance popover lacks a vertical scroll container and clips lower controls on short windows"
status: fixed
severity: P2
area: app
source_pass: pass2
category: "UI/Visual Bug"
feature_nodes: [app/window, app/dialogs, browser/view-modes/density]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-APP-06: Header Appearance popover lacks a vertical scroll container and clips lower controls on short windows

## Summary

The header **Appearance** popover is ~523 px tall and builds its body as a plain `col()` with no vertical scroll container. On short windows (such as `420×320`) or large text sizes, the popover clamps visually to the viewport height while its content overflows past the bottom rounded border, slicing `Content` in half and clipping `Text size`, `Group by file type`, `Show sizes in Columns view`, and `Hidden files` completely off-screen and unreachable.

*(See also `QA2-BRW-VIEW-02` for broader popover overflow at `text_size=24`.)*

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live on `ver-app` at `420×320` against repinned Rune `81d3d067` (confirmed Rune `r520` `anchor_with` fit did NOT make the popover scrollable):
    ```text
    dialog#appearance-popover role="dialog" name="Appearance" (152,34 260x277)
      button#appearance-text-smaller role="button" name="Decrease text size (Ctrl+−)" (290,415 26x26)
      menu-item-check-box#appearance-hidden role="check menu item" name="Hidden files" description="Ctrl+H" (160,521 244x28)
    ```
    No `scroll-view` exists inside `dialog#appearance-popover`, and controls at `y=415` and `y=521` sit far below the `320 px` window bottom.
  - Source verified in `crates/strata-app/src/appearance/popover.rs:178-196`.

## Reproduction Steps

1. Run via `qa-drive.sh`:
   ```json
   {"resize":{"width":420,"height":320}}
   {"click":{"role":"toggle button","name":"Appearance"}}
   {"query":"tree"}
   ```
2. Capture a screenshot and inspect `dialog#appearance-popover` bounds vs its child controls.
3. Observe `dialog#appearance-popover` is `277 px` tall with no `scroll-view`, while `appearance-text-smaller` (`y=415`) and `appearance-hidden` (`y=521`) overflow past the bottom border and off the `320 px` window.

## Expected vs Actual

- **Expected**: The Appearance popover constrains its content cleanly inside its rounded border and scrolls vertically when the window height (or scaled text size) is shorter than the popover's natural height, keeping all controls reachable.
- **Actual**: `appearance/popover.rs:178-196` constructs a plain non-scrolling `col()`, causing controls to spill past the bottom border and clip unreachably off-screen.

## Root Cause

- `crates/strata-app/src/appearance/popover.rs:178-196`: `body` is a bare `col().w(260.0)...` with no `.scroll(ScrollSpec { stick_bottom: false })` and no `.min_h(0.0)` / `max_h` bound inside the popover surface.

## Proposed Fix

- Wrap the Appearance popover content in `crates/strata-app/src/appearance/popover.rs:178-196` (or inside the shared `Plain` popover shell) in a vertical `.scroll(ScrollSpec { stick_bottom: false })` container with `.min_h(0.0)` and `max_h` clamped to available viewport height so short windows and large `text_size` keep every control inside the rounded border and scrollable.
- Add a layout test at `420×320` verifying `appearance-popover` contains a scrollable viewport and that scrolling reaches `appearance-hidden`.

## Resolution

- `Plain::build` (`crates/strata-app/src/popover.rs`) wraps popover content in `rune_kit::popover::fit_scroll` + `scroll_bar` with `.min_h(0.0)` under `popover::anchored` (`anchored_fit`), clips the scroll area to the surface's rounded border via `.clip_rounded(kit.radius.lg)`, and calls `tx.scroll_into_view_in(keys.surface, target)` alongside `tx.focus(target, true)` in both dialog and menu keyboard handlers so `Tab`/`Shift+Tab`/arrow navigation scrolls overflowed controls into view on short windows.
- Added offscreen regression tests in `crates/strata-app/src/appearance/tests/popover.rs` covering `420×320` clipping, keyboard `Shift+Tab`/`Tab` scroll-into-view, wheel scrolling to click/toggle `appearance-hidden`, and zero vertical overflow at `1200×760` (`text_size = 13`).
