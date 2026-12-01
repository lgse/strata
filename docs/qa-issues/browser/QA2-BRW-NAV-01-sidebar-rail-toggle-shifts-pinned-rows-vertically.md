---
id: QA2-BRW-NAV-01
title: "Toggling `Ctrl+B` between Full sidebar and Icon Rail shifts `PINNED` (and `DEVICES`) rows vertically by 13 px"
status: fixed
severity: P2
area: browser
source_pass: pass2
category: "UI/Visual Bug"
feature_nodes: [browser/sidebar/rail, browser/sidebar]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-BRW-NAV-01: Toggling `Ctrl+B` between Full sidebar and Icon Rail shifts `PINNED` (and `DEVICES`) rows vertically by 13 px

## Summary

Stepping between Full sidebar and Icon Rail via `Ctrl+B` (or the sidebar toggle button) shifts the `PINNED` heading and every pinned row downward by 13 px (and `DEVICES` rows cumulatively by 26 px when `PINNED` is present). This violates Strata's vertical alignment guarantee (`lgse/strata#2062`) that stepping between Full and Rail moves no sidebar icon vertically.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `ver-brw-nav` run on Rune `81d3d067` with two pins (`archive`, `documents`):
    - Full sidebar:
      - `button#sidebar-heading-pinned (4,142 193x24)`
      - `button#sidebar-pin-0 name="archive" (4,168 193x24)`
      - `button#sidebar-pin-1 name="documents" (4,194 193x24)`
    - After `Ctrl+B` (Icon Rail):
      - `button#sidebar-heading-pinned (4,155 24x24)` (**+13 px**)
      - `button#sidebar-pin-0 name="archive" (4,181 24x24)` (**+13 px**)
      - `button#sidebar-pin-1 name="documents" (4,207 24x24)` (**+13 px**)
  - Source check: `crates/strata-components/src/sidebar/build.rs:366-368` and `:489-491` conditionally insert `separator(ctx)` (a `1.0 px` bar with `.my(look.space.sm)` = `2 * 6 px`, totaling `13 px`) only when `ctx.rail` is true.

## Reproduction Steps

1. Start a live QA session and pin at least one folder (e.g., drag `documents` onto `PINNED`).
2. Query sidebar row Y coordinates in Full mode, press `Ctrl+B` to step to Rail, and query again:
   ```bash
   "$QA" ver-brw-nav send '{"query":"tree"}' | jq -r .result | grep -E "sidebar-heading-pinned|sidebar-pin-"
   "$QA" ver-brw-nav send '{"key":"ctrl+b"}'
   "$QA" ver-brw-nav send '{"query":"tree"}' | jq -r .result | grep -E "sidebar-heading-pinned|sidebar-pin-"
   ```

## Expected vs Actual

- **Expected**: Per `browser/sidebar/rail` and `browser/sidebar` (`lgse/strata#2062`), stepping between Full sidebar and Icon Rail moves no row icon vertically; each place, heading, pin, and device keeps its exact Y coordinate.
- **Actual**: Every `PINNED` row shifts down by +13 px in Rail mode (and `DEVICES` shifts by +26 px when both sections exist).

## Root Cause

- `strata-next`: `crates/strata-components/src/sidebar/build.rs:366-368`, `:489-491`, and `:503-510`:
  ```rust
  if ctx.rail {
      section = section.child(separator(ctx));
  }
  ```
  where `separator()` adds `el().h(1.0).w_full().my(look.space.sm)` (`1 + 6 + 6 = 13 px`) only in Rail mode, whereas Full mode puts the heading rule inline inside the 24 px heading row without an extra 13 px spacer above it.

## Proposed Fix

1. Remove the extra vertical layout height introduced exclusively in Rail mode in `crates/strata-components/src/sidebar/build.rs:366-368, 489-491` (either match the Full section's exact top spacing in both modes, or draw the Rail divider inside the same vertical spacing slot shared by Full and Rail without changing section Y offsets).
2. Add a layout test in `crates/strata-components/src/sidebar/tests.rs` asserting that the Y coordinates of every place, `PINNED` heading, pin row, `DEVICES` heading, and device row are identical between Full and Rail modes.

## Resolution

Updated `crates/strata-components/src/sidebar/build.rs` so `PINNED` and `DEVICES` always mount their keyed section `separator` whenever content precedes them (matching `upstream/main`'s `#2062` `.sidebar-section-separator` layout), using `Color::TRANSPARENT` in Full mode and `slot::divider_color(look)` in Rail mode. Added regression tests in `crates/strata-components/src/sidebar/tests.rs` verifying zero vertical shift across Full/Rail toggles (including mid-transition frames, collapsed sections, zero-pin/zero-place combinations, and scaled text sizes).
