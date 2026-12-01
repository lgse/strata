---
id: BRW-VIEW-13
title: "Appearance popover fixes width to 260 px instead of reserving space for localized snap buttons at large text sizes"
status: fixed
severity: P3
area: browser
source_pass: pass1
category: "Parity Gap"
feature_nodes: [browser/view-modes/density]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# BRW-VIEW-13: Appearance popover fixes width to 260 px instead of reserving space for localized snap buttons at large text sizes

## Summary

In `main` (`lgse/strata#1909`), the Appearance popover dynamically expands to reserve the combined width of the localized density snap buttons plus an 8 px gap (tested with Russian at 13 px and 24 px). In `strata-next`, `appearance/popover.rs` hardcodes a fixed `.w(260.0)` on the popover body, overriding `Slider`'s `.min_w(...)` reservation and causing horizontal text bleed and clipping at large text sizes and verbose locales. *(Escalated in Pass 2 by `QA2-BRW-VIEW-02`, which demonstrates severe English-locale horizontal & vertical overflow at `text_size = 24` across all four browser popovers.)*

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live QA (`ver-brw-views` on Rune `81d3d067`, English locale, `text_size = 24`): `appearance-popover` remained locked at `rect: [902.0, 48.0, 260.0, 703.0]`, causing `Preview panel Space`, `Frame Compact · 0 px`, `Content Compact · 4 px`, and `Group by file type` to bleed past the right card border (`ver-qa2-brw-view-02-appearance-24px.png`).
  - Source verified at `crates/strata-app/src/appearance/popover.rs:178-179`: `let body = col().w(260.0)...` pins width rigidly despite `crates/strata-components/src/controls/slider/view.rs:230-235` computing `reserve` and setting `.min_w(reserve.max(m.knob))`.

## Reproduction Steps

1. Launch Strata (English or Russian locale `LANG=ru_RU.UTF-8`).
2. Press `Ctrl+=` 11 times (`{"key":"ctrl+equal","repeat":11}`) to set `text_size = 24`.
3. Click the **Appearance** toggle button (`{"click":{"role":"toggle button","name":"Appearance"}}`).
4. Observe `appearance-popover` remains fixed at `260.0 px` wide while row labels, shortcut hints, and density value readouts overflow past the right border (and localized snap buttons collide/clip).

## Expected vs Actual

- **Expected** (`main` `src/ui/window/density_slider.rs`, `lgse/strata#1909`): The Appearance popover uses a minimum width rather than a hard fixed width so localized snap buttons + 8 px gap and large-text labels fit cleanly inside the popover (clamped to viewport width).
- **Actual**: `.w(260.0)` forces a rigid 260 px width regardless of text size or locale, overflowing text outside the popover border.

## Root Cause

- `crates/strata-app/src/appearance/popover.rs:178-179`: uses `.w(260.0)` instead of `.min_w(260.0)` (or text-scaled minimum width), defeating `Slider`'s `.min_w(reserve.max(m.knob))` in `crates/strata-components/src/controls/slider/view.rs:230-235`.
- Note: Rune `r520`'s `anchor_with` fit change (`81d3d067`) did not affect `appearance-popover` because `popover::Plain` uses `appearance/popover.rs`'s explicit `.w(260.0)`.

## Proposed Fix

- Change `crates/strata-app/src/appearance/popover.rs:179` from `.w(260.0)` to `.min_w(260.0)` (capped to viewport width with vertical scrolling per `QA2-BRW-VIEW-02`).
- Add an offscreen regression test at Russian locale and `text_size = 24` verifying the Appearance popover widens to contain both snap buttons with >= 8 px separation and zero horizontal overflow outside `appearance-popover`.

## Resolution

- Builds on `QA2-BRW-VIEW-02` (which replaced `.w(260.0)` in `crates/strata-app/src/appearance/popover.rs` with `Plain { min_width: 260.0, ... }` and a bounded vertical scroll area).
- Updated `crates/strata-components/src/controls/slider/view.rs` so `Slider` reserves natural width for localized snap buttons plus the 8 px gap (`look.space.md`) via a shrinkable width reservation instead of a hard `.min_w(reserve)` floor, proportionally fits and truncates snap buttons when a narrow viewport clamps the container below `reserve`, and keeps `crates/strata-app/src/appearance/density.rs` wrappers shrinkable (`min_w(0.0)`).
- Added offscreen Russian-locale regression tests at `13 px`, `24 px`, and narrow clamped viewports (`320x320` at `24 px`, `420x320` at `48 px`) in `crates/strata-app/src/appearance/tests/popover.rs`, plus `Slider` reservation and clamping tests in `crates/strata-components/src/controls/slider/tests.rs`.
