---
id: PRV-09
title: "Theme changes do not re-render open or narrow-suspended Model or Route previews"
status: fixed
severity: P2
area: preview
source_pass: pass1
category: "Parity Gap"
feature_nodes: [preview/preview-panel, preview/preview-panel/model-views, preview/preview-panel/routes]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# PRV-09: Theme changes do not re-render open or narrow-suspended Model or Route previews

## Summary

Switching between light and dark themes updates rendered Markdown diagrams and code syntax highlighting, but leaves open (or narrow-window-suspended) 3D Model (`Viewer::Model`) and Route (`Viewer::Route`) previews showing the stale shaded PNG or map PNG rendered for the previous theme.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `qa-agent.sh ver-prv` repro on Rune `81d3d067`: opened `cube.stl` in dark theme, switched via `{"env":{"theme":"light"}}`, captured `cube-light.png` — the UI switched to light theme while the 3D STL render remained on its pitch-dark navy background.
  - Verified in source: `crates/strata-app/src/preview/mod.rs:163-166` (`sync_theme`) calls `app.preview.viewer.sync_theme(&app.look)`, and `crates/strata-app/src/preview/viewer.rs:393-398` matches only `Self::Document(doc) => doc.sync_theme(look)` and `_ => false`.

## Reproduction Steps

1. Start a live QA session with a 3D model (`cube.stl`) or GPX route (`route.gpx`):
   ```bash
   export STRATA_QA_REPO=/home/wmfeht/dev/strata-next
   "$QA" ver-prv start --pref single_click_previews=true --pref browser_mode=list
   ```
2. Select `cube.stl` (or `route.gpx`) in dark theme and wait for the preview render to complete.
3. Switch the theme to light:
   ```bash
   "$QA" ver-prv send '{"env":{"theme":"light"}}' '{"sleep":300}'
   "$QA" ver-prv screenshot cube-light.png
   ```
4. Observe that the 3D model PNG backdrop (or route map PNG palette) remains dark. Also test narrowing the window to suspend the preview, toggling theme, and widening the window again.

## Expected vs Actual

- **Expected**: Matching `main` (`src/ui/preview/drawer.rs:355-369,410-413`), changing light/dark theme immediately re-renders an open 3D model preview (preserving the active camera preset/orbit) or route preview (re-rendering the map PNG in the new theme palette), or marks a narrow-suspended model/route preview for reload when drawer space returns.
- **Actual**: `Viewer::Model` retains the stale theme's shaded PNG images and `Viewer::Route` updates only its vector elevation profile while retaining the stale dark/light map PNG.

## Root Cause

- `crates/strata-app/src/preview/mod.rs:163-166` (`sync_theme`) delegates to `app.preview.viewer.sync_theme(&app.look)` without handling `Viewer::Model` or `Viewer::Route`, and without marking `loader.defer_on_resume` when the drawer is suspended.
- `crates/strata-app/src/preview/viewer.rs:393-398` (`Viewer::sync_theme`) handles only `Self::Document(doc)`.
- Reference `main`: `src/ui/preview/drawer.rs:355-369,410-413`.

## Proposed Fix

1. Track the last-applied `theme_dark: bool` in `Preview` (or `ModelViewer` / `RouteViewer`) so `preview::sync_theme` detects dark/light transitions without spuriously re-rendering on non-polarity theme updates.
2. When polarity changes:
   - If the drawer is suspended and `Viewer::Model` or `Viewer::Route` is active, set `app.preview.loader.defer_on_resume = true` (preserving model camera state if possible).
   - If visible and `Viewer::Model`, re-request the model view render with the updated theme while preserving the current camera preset/orbit.
   - If visible and `Viewer::Route`, trigger route reload with the updated `theme_dark` flag (preserving current playback/hover state where practical).
3. Add an offscreen/unit test toggling light/dark theme on open and narrow-suspended `.stl` and `.gpx` previews and verifying re-render is triggered.

## Resolution

- Tracked the last applied `ModelPalette` (`accent` + `surface` RGB from `model::palette(&app.look)`) in `preview::load::Loader` so light/dark and custom-theme palette transitions trigger re-rendering without spurious reloads on unrelated preference or look updates.
- Wired `preview::sync_theme` (and `Preview::poll`) through `load::sync_palette`:
  - Open visible `Viewer::Model` previews re-render in place via `model::rerender` (preserving the active camera preset via `ModelState::begin_render` and guarding against stale render/decode replies with per-request serials and decode generations).
  - Open visible `Viewer::Route` previews re-render in place via `route::rerender` (updating `Pixels` in place while keeping marker position, playback state, and units intact).
  - In-flight initial model/route loads and `Viewer::Decoding` states cancel and restart with the new palette; narrow-suspended model/route previews invalidate pending renders and set `defer_on_resume = true` so `load::resume_deferred` re-renders in place when drawer space returns.
- Added offscreen regression tests in `crates/strata-app/src/preview/tests/model.rs` and `crates/strata-app/src/preview/tests/route.rs` covering open, custom-theme, narrow-suspended, closed, and mid-load theme changes.
