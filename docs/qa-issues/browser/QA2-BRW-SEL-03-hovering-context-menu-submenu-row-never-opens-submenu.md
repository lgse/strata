---
id: QA2-BRW-SEL-03
title: "Hovering a context menu submenu row (Open in…) never opens the submenu"
status: fixed
severity: P2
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

# QA2-BRW-SEL-03: Hovering a context menu submenu row (`Open in…`) never opens the submenu

## Summary

Moving the pointer onto a context menu submenu row (such as `Open in…`) highlights the row but never opens the submenu regardless of how long the pointer rests over it. Users are forced to explicitly click the submenu row (or use keyboard `Right`/`Enter`) to reveal its children, breaking parity with GTK4 `main` and standard desktop menu behavior.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live-retested on Rune `81d3d067` (`ver-brw-sel` session): right-clicked `alpha-folder` in List view, moved pointer onto `Open in…` (`{"move":{"menu_item":"Open in…"}}`), advanced `{"step_ms":500}`, and queried state — `menu` still contained only the top-level items without `"New Tab"` or `"New Window"`.
  - Verified directly in `crates/strata-components/src/context_menu/view.rs:424-448`: `attach_press` attaches only `.on_press_tx(...)` with no pointer-hover enter/leave or hover-delay submenu opening/closing logic.

## Reproduction Steps

1. Launch Strata in List, Icons, or Columns view on a folder containing `alpha-folder`.
2. Send:
   ```json
   {"click":{"entry":"alpha-folder"},"button":3}
   {"wait":{"menu_items":{"contains":["Open in…"]}}}
   {"move":{"menu_item":"Open in…"}}
   {"step_ms":500}
   {"query":"state"}
   ```
3. Observe `"New Tab"` and `"New Window"` never appear in `menu` after hovering `Open in…`.

## Expected vs Actual

- **Expected**: Matching GTK4 `main` and standard desktop menus, hovering over an enabled submenu row opens its submenu after the standard menu hover delay (without requiring a click), and hovering a sibling non-submenu row closes the open submenu (respecting a brief triangular aim grace period when moving diagonally into the submenu).
- **Actual**: Hovering a submenu row never opens the submenu; only clicking it or pressing `Right`/`Enter` opens it.

## Root Cause

- `crates/strata-components/src/context_menu/view.rs:396-448` (`build_item`, `attach_press`): submenu rows only register `.on_press_tx(...)` to invoke `(self.on_submenu)(s, at)`. Neither `build_item` nor `ContextMenuState` attaches pointer-hover handlers (`.on_hover` / `.on_hover_change`) to open submenus on hover or close open submenus when hovering a sibling non-submenu row.

## Proposed Fix

1. Add pointer-hover submenu opening (with a short hover-open delay, e.g., ~150–200 ms, and aim-triangle/grace delay before closing when moving toward an open submenu) in `crates/strata-components/src/context_menu/` (`view.rs` + `state.rs`), invoking `on_submenu` on submenu row hover and `close_to` when hovering a sibling leaf row.
2. Preserve existing click-to-toggle and keyboard `Right`/`Left`/`Enter` behavior so keyboard navigation is never disrupted by a stationary pointer.
3. Add a runtime test in `crates/strata-components/src/context_menu/tests.rs` verifying pointer hover opens a submenu and hovering a sibling item closes it.

## Resolution

Added pointer-hover submenu opening and sibling-row submenu closing to `strata-components`'s `ContextMenu` (`state.rs`, `menu.rs`, `view.rs`) using Rune's `El::hover_delays` (200 ms rest delay) and `El::on_hover_change`:

- Hovering an enabled submenu row opens its submenu after the 200 ms rest delay (waking automatically in both real windowed sessions and virtual-clock `step_ms` frames); leaving early cancels the pending open, and disabled submenu rows never open.
- Hovering a sibling non-submenu or disabled row closes open submenus at that depth after the same 200 ms grace delay, allowing diagonal pointer moves across sibling rows into the open submenu panel (which cancels the pending close immediately).
- Keyboard navigation suppresses hover-driven submenu changes until the pointer enters a menu row, preventing stationary pointers from reopening a `Left`-closed submenu or closing a keyboard-opened submenu, while preserving click-to-open/toggle and nested submenu depth handling.
- Added behavioral regression tests in `crates/strata-components/src/context_menu/tests.rs` and `crates/strata-app/src/menus/tests.rs`.
