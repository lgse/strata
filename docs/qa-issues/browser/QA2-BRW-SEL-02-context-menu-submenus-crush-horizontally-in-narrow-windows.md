---
id: QA2-BRW-SEL-02
title: "Context menu submenus crush horizontally to ~61 px wide in narrow windows, collapsing labels to 0 px"
status: fixed
severity: P1
area: browser
source_pass: pass2
category: "UI/Visual Bug"
feature_nodes: [browser/context-menu]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-BRW-SEL-02: Context menu submenus crush horizontally to ~61 px wide in narrow windows, collapsing labels to 0 px

## Summary

When a context menu submenu (such as `Open in…`) is opened in a narrow window where neither the right nor left side of the parent menu has enough room for the submenu's width, `El::anchored_fit` shrinks the submenu horizontally into the tiny remaining gap (~61 px wide). This collapses item labels (`"New Tab"`, `"New Window"`) to zero width so row icons directly overlap truncated shortcut hints (`+Ctrl+E`, `Shift+`), making the submenu unreadable.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live-retested on Rune `81d3d067` (`ver-brw-sel` session, `qa2-brw-sel-02-narrow-submenu.png`; confirmed NOT fixed by Rune `r520` `91072a17c`):
    - Window `420×300`, List view, parent `alpha-folder` menu at `(42,111 310x180)`.
    - Opening `Open in…` yields:
      ```text
      menu#menu-item-open-in-sub-menu role="menu" name="Open in…" (350,232 61x60)
        menu-item#menu-item-open-in-sub-item-open-in-tab role="menu item" name="New Tab" description="Ctrl+Enter" (352,234 57x28)
        menu-item#menu-item-open-in-sub-item-open-in-window role="menu item" name="New Window" description="Shift+Enter" (352,262 57x28)
      ```
    - Screenshot confirms row labels are completely invisible (`0 px`) and icons collide directly with `+Ctrl+E` and `Shift+`.

## Reproduction Steps

1. Launch Strata in List view on a folder containing `alpha-folder`.
2. Send:
   ```json
   {"key":"ctrl+3"}
   {"wait":{"view_mode":"List"}}
   {"resize":{"width":420,"height":300}}
   {"wait":{"window_width":420}}
   {"click":{"entry":"alpha-folder"},"button":3,"at":[320,"50%"]}
   {"wait":{"menu_items":{"contains":["Open in…"]}}}
   {"click":{"menu_item":"Open in…"}}
   {"wait":{"menu_items":{"contains":["New Tab"]}}}
   {"query":"tree"}
   ```
3. Inspect `menu#menu-item-open-in-sub-menu` bounds (`61×60`) and take a screenshot.

## Expected vs Actual

- **Expected**: When neither side of the parent menu fits a submenu's width, the submenu keeps its readable width (clamped only to `window_w - 16`) and shifts inward overlapping the parent menu while staying at least 8 px inside the window edges.
- **Actual**: The 212 px submenu is crushed into the 61 px gap beside the parent menu, collapsing item labels to `0 px` and colliding icons with truncated shortcuts.

## Root Cause

- `crates/strata-components/src/context_menu/view.rs:369-394` (`mount_submenu`): mounts the submenu with `popover::anchored(&self.look.kit, sub_surface, mount.row.key, Placement::RightStart, 0.0)`.
- In Rune `81d3d06` (`crates/rune-kit/src/overlays/popover.rs:27-47` → `crates/rune/src/el/anchor.rs:51-65`), `popover::anchored` delegates to `El::anchored_fit(..., Side::Right, Align::Start, 0.0)`. Because `Side::Right` makes the horizontal axis the primary fit axis, when neither the right side (`68 px`) nor the left side (`42 px`) of the parent row fits the submenu's `212 px` width, `El::anchored_fit` shrinks the submenu's width to the remaining `61 px` on the wider side instead of shifting inward over the parent menu.

## Proposed Fix

1. In `crates/strata-components/src/context_menu/view.rs:386-392`, avoid `El::anchored_fit` width-crushing on submenus: either use `El::anchored` (which flips `Right` ↔ `Left` and clamps `x` into `[8, window_w - 8]` while preserving submenu width up to `window_w - 16`) paired with vertical `max_h(window_h - 16.0)`, or compute clamped submenu bounds explicitly so submenus overlap the parent menu cleanly when neither side has `sub_spec.width` free.
2. Add a layout test in `crates/strata-components/src/context_menu/tests.rs` opening a 212 px submenu from a 310 px parent menu inside a `420×300` window and asserting the submenu width remains `>= MIN_WIDTH` (ideally `sub_spec.width.min(window_w - 16.0)`) and stays wholly within `[8, window_w - 8]`.

## Resolution

Fixed in `crates/strata-components/src/context_menu/view.rs` (`push_submenu_anchors` / `mount_submenu`) by anchoring submenus through a two-stage horizontal anchor chain instead of passing the owning row directly to `El::anchored_fit(..., Side::Right)`:

- Stage 1 probes `Side::Right` against the owning row with `El::anchored`, placing the submenu on the right when it fits, flipping cleanly to the left when only the left fits, and preserving its full width when neither side has room.
- Stage 2 clamps that horizontal carrier inside `[8, window_w - 8]` via `Side::Bottom` / `Align::Center` (without align-flipping) and exposes a `0 × row_height` edge anchor so `popover::anchored(..., Placement::RightStart, 0.0)` preserves vertical row alignment, slides whole inside `[8, window_h - 8]`, and only shrinks horizontally or scrolls vertically when exceeding `window - 16`.
- Added offscreen Rune regression tests in `crates/strata-components/src/context_menu/tests.rs` covering `420×300` narrow windows (width preservation, readable labels, overlap hit-testing, single-frame placement, AccessKit hygiene), wide-window right/left-flip placement, `200×300` ultra-narrow and `420×120` short scrolling windows, multi-level nested submenus, and fractional HiDPI scales (`1.25×`–`1.75×`).
