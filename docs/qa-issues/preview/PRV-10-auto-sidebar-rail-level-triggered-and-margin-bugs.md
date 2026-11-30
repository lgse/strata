---
id: PRV-10
title: "Automatic sidebar rail is level-triggered (overrides explicit Full choice), misapplies 24 px margin without preview, and clamps narrow Columns width"
status: fixed
severity: P2
area: preview
source_pass: pass1
category: "Rune Bug"
feature_nodes: [preview/preview-panel/layout]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# PRV-10: Automatic sidebar rail is level-triggered (overrides explicit Full choice), misapplies 24 px margin without preview, and clamps narrow Columns width

## Summary

Automatic sidebar collapsing (`auto_rail`) in `strata-app/src/preview/layout.rs` has three regressions versus `main`: (1) it is level-triggered rather than edge-triggered, so pressing `Ctrl+B` to cycle back to the Full sidebar in a narrow window with a preview open is immediately overwritten back to Rail on the next layout pass (trapping `Ctrl+B` in a `Rail <-> Hidden` loop, also observed as `QA2-BRW-NAV-02`); (2) the 24 px `RAIL_RELEASE_MARGIN` hysteresis is applied even when no preview is present; and (3) Columns mode floors the focused column width up to `rules.files_min` (300 px) instead of using its actual width capped at 300 px.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `qa-agent.sh ver-prv` repro on Rune `81d3d067` (`resize: [640, 480]`, `todo.txt` preview open, pressing `Ctrl+b` repeatedly):
    - Step 0: `scroll-view#sidebar-scroll (0,36 201x412)`, `description="Compact sidebar (Ctrl+B)"`
    - Step 1 (`Ctrl+b`): `scroll-view#sidebar-scroll (0,36 32x412)`, `description="Hide sidebar (Ctrl+B)"` (Rail)
    - Step 2 (`Ctrl+b`): sidebar hidden, `description="Show sidebar (Ctrl+B)"`
    - Step 3 (`Ctrl+b`): immediately snapped back to Rail `scroll-view#sidebar-scroll (0,36 32x412)`, `description="Hide sidebar (Ctrl+B)"` — Full sidebar is unreachable!
  - Source verified at `crates/strata-app/src/preview/layout.rs:75-104` and `crates/strata-components/src/sidebar/state.rs:80-97`.

## Reproduction Steps

1. Start a live QA session:
   ```bash
   export STRATA_QA_REPO=/home/wmfeht/dev/strata-next
   "$QA" ver-prv start --pref single_click_previews=true --pref browser_mode=list
   ```
2. Resize the window to `640×480` and select a previewable file (`todo.txt`):
   ```bash
   "$QA" ver-prv send '{"resize":[640,480]}' '{"select":{"entry":"todo.txt"}}' '{"sleep":250}'
   ```
3. Press `Ctrl+b` three times, querying `{"query":"tree"}` after each press.
4. Observe that after `Rail` → `Hidden`, pressing `Ctrl+b` sets `chosen = Step::Full` and `auto_rail = false`, which `on_split_layout` immediately forces back to `auto_rail = true` (Rail `32×412`).

## Expected vs Actual

- **Expected**: Matching `main` (`src/ui/preview/layout/sidebar.rs:73-203`):
  1. Auto-rail is edge-triggered (`observe_fit`): explicitly switching from `Hidden` → `Full` in a narrow window keeps the Full sidebar until the fit condition transitions again.
  2. `RAIL_RELEASE_MARGIN` (24 px) applies only while `preview_present` is true.
  3. In Columns mode, the focused column's standard width is counted as `min(focused, 300)` rather than floored upward to `rules.files_min`.
- **Actual**:
  1. `sync_sidebar_rail` re-applies `set_auto_rail(wants_rail)` on every layout frame, overriding explicit Full choices into an infinite `Rail <-> Hidden` loop.
  2. `layout.rs:97-102` applies `RAIL_RELEASE_MARGIN` unconditionally whenever `is_auto_railed()`.
  3. `layout.rs:85-89` computes `.keep_focused_standard.max(rules.files_min)`.

## Root Cause

- `crates/strata-app/src/preview/layout.rs:75-104` (`sync_sidebar_rail`):
  - Line `88-89`: `.keep_focused_standard.max(rules.files_min)` clamps narrow Columns upward to `files_min`.
  - Lines `97-101`: `let margin = if app.sidebar.is_auto_railed() { RAIL_RELEASE_MARGIN } else { 0.0 };` ignores `app.preview.preview_present(app)`.
  - Line `103`: calls `app.sidebar.set_auto_rail(wants_rail)` on every `on_split_layout` without tracking edge transitions.
- `crates/strata-components/src/sidebar/state.rs:80-97`: `set_auto_rail` overwrites `self.auto_rail = rail` unconditionally with no prior-fit memory (`observe_fit`).
- Reference `main`: `src/ui/preview/layout/sidebar.rs:73-203`. Related Pass 2 finding: `QA2-BRW-NAV-02`.

## Proposed Fix

1. Store `last_fit: Option<bool>` (or `last_tight: Option<bool>`) in `SidebarState` (`crates/strata-components/src/sidebar/state.rs`) and replace level-triggered `set_auto_rail` with an edge-triggered `observe_fit(tight: bool)` matching `main`'s `SidebarState::observe_fit`, so manual `Ctrl+B` overrides persist until tightness changes.
2. In `crates/strata-app/src/preview/layout.rs:97-101`, apply `RAIL_RELEASE_MARGIN` only when `app.sidebar.is_auto_railed() && app.preview.preview_present(app)`.
3. In `crates/strata-app/src/preview/layout.rs:85-89`, match `main`'s `preview_standard_navigation_width()` (count the focused column's actual width up to 300 px rather than `.max(rules.files_min)`).
4. Add unit tests mirroring `main`'s `layout/sidebar` suite verifying: manual `Ctrl+B` override to Full survives relayouts in narrow windows, closing the preview releases auto-rail without the 24 px margin, and narrow Columns widths are not floored to 300 px.

## Resolution

- Edge-triggered `Sidebar::observe_fit` (`SidebarFit { fits, preview }`) in `crates/strata-app/src/sidebar.rs` (landed in `1e0190c4a`) keeps explicit `Ctrl+B` Full overrides across subsequent layout passes in narrow windows.
- `crates/strata-app/src/preview/layout.rs` now applies `RAIL_RELEASE_MARGIN` only when `preview && app.sidebar.is_auto_railed()`, so closing a preview or widening without a preview releases auto-rail without the 24 px hysteresis band.
- `crates/strata-app/src/preview/layout.rs` now computes Columns mode's focused-column navigation width as `focused.min(rules.files_min)` (with `rules.files_min` fallback when no columns are open) instead of flooring narrow columns upward to `rules.files_min`.
- Added behavioral regression coverage in `crates/strata-app/src/preview/layout/tests.rs` for narrow-window `Ctrl+B` persistence, preview-gated release hysteresis, and narrow/widened Columns focused-column thresholds.
