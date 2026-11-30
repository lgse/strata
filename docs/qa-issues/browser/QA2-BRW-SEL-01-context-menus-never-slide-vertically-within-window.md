---
id: QA2-BRW-SEL-01
title: "Context menus never slide vertically within the window, clipping actions behind a scrollbar even when the full menu fits"
status: fixed
severity: P1
area: browser
source_pass: pass2
category: "Parity Gap"
feature_nodes: [browser/context-menu]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-BRW-SEL-01: Context menus never slide vertically within the window, clipping actions behind a scrollbar even when the full menu fits

## Summary

Right-clicking a file or folder (or pressing `Shift+F10`) anchors the context menu strictly below OR strictly above the click point and clamps its height to that half of the window instead of sliding vertically across the click point inside the window (`lgse/strata#2081` regression). Even in a standard `1200×760` window (`744 px` usable height with 8 px top/bottom margins), where 632–688 px item menus fit completely, almost every right-click — including on row 0 — clips the bottom 2–9 actions behind a scrollbar.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live-retested on Rune `81d3d067` (`ver-brw-sel` session; confirmed NOT fixed by Rune `r520` `91072a17c`, which only updated `rune_kit::overlay::anchor_with` to match `popover::anchored`'s existing `El::anchored_fit` behavior):
    - Right-click `todo.txt` (Columns, `1200×760`): menu opens below `todo.txt` and clips 6 bottom actions (`Customize…` through `Permanently delete`) behind a scrollbar despite >350 px open above (`qa2-brw-sel-01-todo-columns.png`).
    - Right-click `item-20.txt` (Columns `many-files`, `1200×760`): menu flips above `item-20.txt` and clips `Move to Trash` and `Permanently delete` behind a scrollbar despite ~175 px open below (`qa2-brw-sel-01-item20.png`).
    - Right-click `alpha-folder` (List row 0, `1200×760`): `menu#menu-menu (700,111 310x640)` vs `group#rows (700,111 310x688)` — clips `Move to Trash` and `Permanently delete` even on the very first row (`qa2-brw-sel-01-alpha-list.png`).

## Reproduction Steps

1. Launch Strata at default `1200×760` in Columns or List view on a folder containing `alpha-folder` and `todo.txt`.
2. Send:
   ```json
   {"key":"ctrl+3"}
   {"wait":{"view_mode":"List"}}
   {"click":{"entry":"alpha-folder"},"button":3}
   {"wait":{"menu_items":{"contains":["Properties"]}}}
   {"query":"tree"}
   ```
3. Inspect `menu#menu-menu` vs `group#rows` bounds: `menu#menu-menu` is clamped to `640 px` while `group#rows` is `688 px` even though `688 px <= 760 - 16 px` fits whole inside the window.
4. Repeat in Columns view by right-clicking `todo.txt` (mid-window) or `item-20.txt` (bottom row) and observe 2–9 actions hidden behind a scrollbar.

## Expected vs Actual

- **Expected**: Per `features/browser/context-menu.md` (`lgse/strata#2081`): *"A menu that fits neither below nor above the click slides up inside the window and shows whole. A menu scrolls only when it is taller than the window less 8 px at the top and 8 px at the bottom."*
- **Actual**: Context menus strictly flip below or above the anchor point and clamp their height to whichever half of the window has more room, scrolling needlessly even in a `1200×760` window where the entire menu fits.

## Root Cause

- `crates/strata-components/src/context_menu/view.rs:185-191, 237-243`: mounts a `0×0` anchor point at `self.at` and positions the menu via `rune_kit::popover::anchored(kit, top, &point_key, Placement::BottomStart, 0.0)`.
- In Rune `81d3d06` (`crates/rune-kit/src/overlays/popover.rs:27-47` → `crates/rune/src/el/anchor.rs:51-65`), `popover::anchored` calls `El::anchored_fit(..., Side::Bottom, Align::Start, 0.0)`, which explicitly clamps the overlay's primary-axis size (height for `Side::Bottom`/`Side::Top`) to the room strictly on the chosen side of the anchor rather than sliding the overlay across the anchor inside `[8, window_h - 8]`.

## Proposed Fix

1. For top-level point-anchored context menus in `crates/strata-components/src/context_menu/view.rs:237-243`, do not use `Placement::BottomStart` with `El::anchored_fit`'s half-viewport height clamp. Instead either:
   - Anchor horizontally (`Side::Right` / `Align::Start` on the `0×0` point, where the vertical axis is the cross axis and slides freely within `[8, window_h - 8]` while only clamping height when taller than `window_h - 16`), or
   - Compute explicit window-clamped `(x, y)` coordinates with `max_h(window_h - 16.0)` so the menu starts at `self.at`, slides vertically inside `[8, window_h - 8]` to show whole whenever `menu_h <= window_h - 16`, and only scrolls when `menu_h > window_h - 16`.
2. Add a runtime layout test in `crates/strata-components/src/context_menu/tests.rs` opening a 688 px menu at `y = 111`, `y = 371`, and `y = 579` in a `1200×760` window and asserting the rendered `menu` height equals the full `rows` height with zero scrolling, while a menu taller than `window_h - 16` clamps to `window_h - 16` and scrolls.

## Resolution

Replaced the single `Placement::BottomStart` anchor for top-level point-anchored context menus in `crates/strata-components/src/context_menu/view.rs` with a two-stage anchor (`push_point_anchors`): stage 1 anchors a zero-height horizontal carrier of the menu's width below `self.at` (with `.instant_changes()` on both the point and carrier) so Rune flips or slides `x` within `[8, window_w - 8]` without half-viewport width clamping; stage 2 anchors the menu surface to a `0×0` edge anchor at the carrier's left edge with `Placement::RightStart`, making the vertical axis the cross axis so menus flip above/below or slide whole inside `[8, window_h - 8]` and only scroll when taller than `window_h - 16`. Added offscreen Rune runtime tests in `crates/strata-components/src/context_menu/tests.rs` covering vertical sliding across top/middle/bottom clicks, horizontal clamping in right-edge and narrow windows without width crushing, scrolling when taller than `window_h - 16`, submenu interaction, and accessibility-tree hygiene.
