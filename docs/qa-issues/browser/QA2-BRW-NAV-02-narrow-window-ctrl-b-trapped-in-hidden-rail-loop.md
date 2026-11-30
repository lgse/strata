---
id: QA2-BRW-NAV-02
title: "Narrow-window `Ctrl+B` / sidebar toggle is trapped in a `Hidden <-> Rail` loop and can never show Full sidebar"
status: fixed
severity: P1
area: browser
source_pass: pass2
category: "Rune Bug"
feature_nodes: [browser/sidebar/rail]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-BRW-NAV-02: Narrow-window `Ctrl+B` / sidebar toggle is trapped in a `Hidden <-> Rail` loop and can never show Full sidebar

## Summary

Whenever a window is narrow enough to trigger sidebar auto-rail (for example, `680×600`), pressing `Ctrl+B` or clicking the header sidebar toggle button is permanently trapped in a `Hidden ↔ Rail` loop. Choosing Full sidebar from Hidden is immediately overwritten back to Rail on the very next layout pass, making the Full sidebar completely unreachable in narrow windows.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `ver-brw-nav` run on Rune `81d3d067`:
    - After `{"resize":{"width":680,"height":600}}`: `group#sidebar (0,36 32x532)`, toggle description `"Hide sidebar (Ctrl+B)"`.
    - After `Ctrl+B` #1: sidebar hidden, toggle description `"Show sidebar (Ctrl+B)"`.
    - After `Ctrl+B` #2: sidebar immediately re-rails to `group#sidebar (0,36 32x532)`, toggle description `"Hide sidebar (Ctrl+B)"` (never Full!).
    - After `Ctrl+B` #3: sidebar hidden again, toggle description `"Show sidebar (Ctrl+B)"`.
  - Source check: `crates/strata-app/src/preview/layout.rs:75-104` (`sync_sidebar_rail`) computes `wants_rail` level-triggered on every layout pass and calls `app.sidebar.set_auto_rail(wants_rail)`, immediately clobbering `SidebarWidth::advance()`'s `self.auto_rail = false` (`crates/strata-components/src/sidebar/state.rs:80-88`).

## Reproduction Steps

1. Start a live QA session and resize the window to `680×600`:
   ```bash
   "$QA" ver-brw-nav send '{"resize":{"width":680,"height":600}}'
   ```
2. Press `Ctrl+B` three times in a row, inspecting `group#sidebar` width and `#header-sidebar-toggle` description after each press:
   ```bash
   for i in 1 2 3; do
     "$QA" ver-brw-nav send '{"key":"ctrl+b"}' > /dev/null
     echo "=== After Ctrl+B #$i ==="
     "$QA" ver-brw-nav send '{"query":"tree"}' | jq -r .result | grep -E "group#sidebar |Hide sidebar|Show sidebar|Collapse sidebar"
   done
   ```

## Expected vs Actual

- **Expected**: Per `browser/sidebar/rail` (`lgse/strata#1602`, `#1606`), auto-rail is edge-triggered: stepping from `Hidden` to `Full` via `Ctrl+B` (or the header toggle) shows the Full sidebar even in a narrow window, staying Full until the window or preview drawer next narrows / runs out of room.
- **Actual**: `Ctrl+B` cycles only `Rail → Hidden → Rail → Hidden`, and Full sidebar can never be opened while the window is narrow.

## Root Cause

- `strata-next`:
  - `crates/strata-components/src/sidebar/state.rs:80-88`: `SidebarWidth::advance()` sets `self.chosen = Step::Full` and `self.auto_rail = false` when advancing from `Hidden`.
  - `crates/strata-app/src/preview/layout.rs:75-104`: `sync_sidebar_rail` runs level-triggered on every layout frame whenever `app.sidebar.chosen_full()` is true, immediately setting `self.auto_rail = true` again when `room_after_full_sidebar < needs + margin`.
- `main` reference: `src/ui/window/sidebar_view.rs` / preview layout uses edge-triggered auto-rail (respecting an explicit user Full override until the next space shortfall edge).

## Proposed Fix

1. Make `sync_sidebar_rail` in `crates/strata-app/src/preview/layout.rs:75-104` edge-triggered (track the previous `wants_rail` / user-override state):
   - When the user explicitly advances to `Step::Full` via `Ctrl+B` or the header toggle while `wants_rail` is already true, suppress re-railing until either the window widens past the release margin or the user further narrows the window / opens a preview that increases demand.
   - Still auto-release `auto_rail` when room exceeds `needs + RAIL_RELEASE_MARGIN`.
2. Add an offscreen test resizing to `680×600`, asserting auto-rail engages, then pressing `Ctrl+B` twice and asserting the sidebar reaches Full width and stays Full across subsequent layout frames.

## Resolution

Replaced level-triggered `Sidebar::set_auto_rail` with edge-triggered `Sidebar::observe_fit(SidebarFit)` backed by the sidebar-independent content width (`split_width + sidebar_layout_width`), and reconciled cached fit during `Preview::poll` when preview presence changes without a window resize. Stepping `Hidden → Full` via `Ctrl+B` or the header toggle in a narrow window now stays Full until a new space-shortage edge occurs, while wide→narrow auto-collapse, preview-arrival auto-collapse, and narrow→wide auto-restore continue to work. Added offscreen regression tests in `crates/strata-app/src/preview/layout/tests.rs`.
