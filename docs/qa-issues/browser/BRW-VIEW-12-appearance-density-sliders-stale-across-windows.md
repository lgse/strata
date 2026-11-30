---
id: BRW-VIEW-12
title: "Open Appearance popover density sliders do not sync live when another window changes density"
status: fixed
severity: P2
area: browser
source_pass: pass1
category: "Rune Bug"
feature_nodes: [browser/view-modes/density]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# BRW-VIEW-12: Open Appearance popover density sliders do not sync live when another window changes density

## Summary

In `main`, changing **Frame** or **Content** density in Window B immediately updates the slider thumb, numeric value label, and snap-button active highlight inside an already-open Appearance popover in Window A. In `strata-next`, `FRAME.follow_saved(app)` and `CONTENT.follow_saved(app)` run only when opening the Appearance popover, so cross-window density updates re-layout Window A while leaving its open Appearance popover showing stale slider values.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified at `8c235cb5c`:
  - `crates/strata-app/src/appearance/popover.rs:92-101` (`toggle`): `FRAME.follow_saved(app)` and `CONTENT.follow_saved(app)` are called only when `state.open` flips to `true`.
  - `crates/strata-app/src/shell/preferences.rs:149-180` (`follow_another_window`): calls `follow_look_tx(app, tx)` at line 162, updating the window's `Look`, but never refreshes `app.appearance.density` sliders (`FRAME` / `CONTENT`).

## Reproduction Steps

1. Open two Strata windows (Window A and Window B).
2. Open the **Appearance** popover in Window A (leave it open).
3. Open the **Appearance** popover in Window B and drag **Frame** or **Content** density from Compact (`0 px` / `4 px`) to Airy (`16 px` / `16 px`).
4. Observe Window A: its chrome/listing spacing updates live, but the open Appearance popover's slider knobs, value labels, and snap buttons remain stuck at the old Compact values until the popover is closed and reopened.

## Expected vs Actual

- **Expected** (`main` `src/ui/window/density_slider.rs:206-226`): Window A's open Appearance popover immediately reflects the new Frame and Content slider positions, value labels, and snap-button highlights.
- **Actual**: Window A's open Appearance popover retains stale `SliderState` values until closed and reopened.

## Root Cause

- `crates/strata-app/src/shell/preferences.rs:149-180` (`follow_another_window`): invokes `follow_look_tx(app, tx)` without synchronizing `crate::appearance::density::FRAME` and `CONTENT` `SliderState` from the reloaded preferences.
- `crates/strata-app/src/appearance/popover.rs:96-97`: only syncs slider state on open.

## Proposed Fix

- Call `crate::appearance::density::FRAME.follow_saved(app)` and `crate::appearance::density::CONTENT.follow_saved(app)` inside `crates/strata-app/src/shell/preferences.rs:follow_another_window` (or inside `follow_look_tx` / `follow_look` so any programmatic preference change keeps open sliders in sync).
- Add a two-window regression test in `crates/strata-app/src/appearance/tests/density.rs` with the Appearance popover open in both windows, verifying Window A's slider state updates live when Window B changes density.

## Resolution

- Added drag-aware `density::follow_saved(app)` syncing both `FRAME` and `CONTENT` `SliderState` values from saved preferences while skipping any slider with an active pointer drag.
- Wired `crate::appearance::density::follow_saved(app)` into `shell::preferences::follow_look`, `shell::preferences::follow_look_tx` (used by `follow_another_window`), and `appearance::popover::follow` (to reconcile after a zero-move drag release).
- Added two-window regression tests in `crates/strata-app/src/appearance/tests/density.rs` covering live cross-window sync of slider values, value labels, and snap-button highlights as well as active-drag protection.
