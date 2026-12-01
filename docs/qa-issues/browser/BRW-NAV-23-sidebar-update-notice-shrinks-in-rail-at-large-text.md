---
id: BRW-NAV-23
title: "Sidebar update notice shrinks in height when stepping from Full to Rail at large text sizes"
status: fixed
severity: P3
area: browser
source_pass: pass1
category: "Parity Gap"
feature_nodes: [browser/sidebar]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# BRW-NAV-23: Sidebar update notice shrinks in height when stepping from Full to Rail at large text sizes

## Summary

When an update notice is displayed at the bottom of the sidebar at larger text sizes (above default, up to 48 px), stepping from Full sidebar to Icon Rail shrinks the notice button back down to 38 px height. This breaks the vertical-stability invariant from `main` (`lgse/strata#2062`), where Full and Rail keep identical notice height across all text sizes.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified in `crates/strata-app/src/sidebar/update_notice.rs:43-113`:
  - `full_button` (`lines 82-113`) stacks two text lines (`kit.ty.small_medium` + `kit.ty.small`) with vertical padding `look.space.xs`, growing well past 38 px when `text_size` increases (e.g., 32 px or 48 px).
  - `rail_button` (`lines 72-80`) renders only `notice_icon(look)` on `notice_button_base(look, ...)` (which has `.min_h(38.0)`), so in Rail mode the notice collapses to 38 px regardless of text size.

## Reproduction Steps

1. Run Strata with an available update (so the sidebar update notice is visible) and set `text_size = 32` or `text_size = 48`.
2. Measure the height of the sidebar update notice button in Full sidebar mode.
3. Press `Ctrl+B` to step to Icon Rail mode and measure the notice button height again.

## Expected vs Actual

- **Expected**: Per `browser/sidebar` (`lgse/strata#2062`), the update notice button keeps the exact same height in Icon Rail as in Full sidebar at every text size (8–48 px) so stepping Full ↔ Rail does not jump the sidebar footer height.
- **Actual**: In Full mode the notice grows with two lines of scaled text, while in Rail mode it shrinks back to `min_h(38.0)`.

## Root Cause

- `strata-next`: `crates/strata-app/src/sidebar/update_notice.rs:72-113` sets a constant `.min_h(38.0)` in `notice_button_base` rather than matching the two-line scaled height of `full_button` in `rail_button`.
- `main` reference: `src/ui/window/sidebar_view.rs` (`lgse/strata#2062` uses a height-homogeneous stack across Full and Rail).

## Proposed Fix

1. In `crates/strata-app/src/sidebar/update_notice.rs`, compute the minimum notice height from `kit.ty.small_medium.line_px() + kit.ty.small.line_px() + 2.0 * look.space.xs`, clamped at `.max(38.0)`, and apply it as `.min_h(...)` in `notice_button_base` (shared by both `full_button` and `rail_button`).
2. Add an offscreen layout test at `text_size = 32` and `text_size = 48` asserting the Full and Rail update notice buttons have identical rendered height.

## Resolution

- Derived the shared minimum height in `crates/strata-app/src/sidebar/update_notice.rs` (`notice_min_height`) from `(typography::line_of(ty.small_medium) + typography::line_of(ty.small)).max(slot::icon_box(look)) + 2.0 * look.space.xs`, clamped at `38.0`, and applied it in `notice_button_base` so Full and Rail buttons keep identical height across all text sizes.
- Added an offscreen regression test in `crates/strata-app/src/sidebar/tests.rs` verifying identical Full and Rail update notice height and vertical position across `text_size` `[8, 13, 24, 32, 48]` with `>= 38.0` floor.
