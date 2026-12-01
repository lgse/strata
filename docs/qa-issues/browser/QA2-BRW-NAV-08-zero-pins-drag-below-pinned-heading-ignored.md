---
id: QA2-BRW-NAV-08
title: "With zero pins, dragging a folder into blank sidebar space below `PINNED` fails to highlight or pin"
status: fixed
severity: P2
area: browser
source_pass: pass2
category: "UI/Visual Bug"
feature_nodes: [browser/sidebar/pins/drag-to-pin, browser/sidebar]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-BRW-NAV-08: With zero pins, dragging a folder into blank sidebar space below `PINNED` fails to highlight or pin

## Summary

When the user has zero pinned folders and drags a folder from the file listing toward the sidebar, the `PINNED` heading appears (`24 px` tall) with only a tiny `2 px` drop gap directly underneath it (`group#sidebar-section-pinned` total height `26 px`). Dropping the folder anywhere in the large empty sidebar area below `PINNED` (for example, `16 px` below the heading) shows no drop indicator and silently cancels the pin.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `ver-brw-nav` run on Rune `81d3d067` with zero pins:
    - Dragging `documents` to `Desktop` `["50%","end+40"]` (blank space below `PINNED`) revealed `group#sidebar-section-pinned (4,142 193x26)` (`button#sidebar-heading-pinned` `y=142..166`, gap `y=166..168`). Releasing at `end+40` produced zero pins.
    - Dragging `documents` to `Desktop` `["50%","end+25"]` (hitting the exact narrow hit band at `y=167`) pinned `documents` (`button#sidebar-pin-0 name="documents"`).
  - Source check: `crates/strata-components/src/sidebar/build.rs:410-412, 428-460` inserts only a single standard `gap(ctx, pins, 0, verdict)` (`height = slot::row_gap(look)` = `2 px`, with hit band height `closed + 2 * reach`) when `n == 0`, leaving the empty sidebar area below `PINNED` outside any drop zone.

## Reproduction Steps

1. Start a live QA session with zero pinned folders:
   ```bash
   STRATA_QA_REPO=/home/wmfeht/dev/strata-next "$QA" ver-brw-nav start --tree '{"documents":{"notes.txt":"notes\n"}}'
   ```
2. Drag `documents` into the blank sidebar area below `PINNED` (`end+40` below `Desktop`) and release:
   ```bash
   "$QA" ver-brw-nav send '{"drag":{"from":{"entry":"documents"},"to":{"sidebar":"Desktop"},"to_at":["50%","end+40"]},"release":false}'
   "$QA" ver-brw-nav send '{"query":"tree"}' | jq -r .result | grep -E "sidebar-section-pinned|sidebar-heading-pinned"
   "$QA" ver-brw-nav send '{"button_up":1}' '{"wait_ms":200}'
   "$QA" ver-brw-nav send '{"query":"tree"}' | jq -r .result | grep "sidebar-pin-"
   ```
   Observe no pin is added.
3. Repeat with `"to_at":["50%","end+25"]` — observe `documents` is pinned.

## Expected vs Actual

- **Expected**: When `PINNED` has zero items and is revealed during a folder drag, the drop zone below the `PINNED` heading covers a generous area (or the empty section space below `PINNED`) so releasing a folder underneath `PINNED` reliably highlights the drop indicator and pins the folder.
- **Actual**: Only the narrow gap band directly touching the bottom of `PINNED` accepts the drop; dropping anywhere slightly lower in the blank sidebar space is ignored.

## Root Cause

- `strata-next`: `crates/strata-components/src/sidebar/build.rs:410-412` and `:428-460` reuse the inter-row `gap()` widget (closed height `2 px`, hit reach `slot::gap_reach(look)`) as the sole drop target when `n == 0`, without giving the empty `PINNED` section an expanded drop target or extending the drop zone over the empty sidebar space below `PINNED`.

## Proposed Fix

1. In `crates/strata-components/src/sidebar/build.rs:410-460`, when `shown.is_empty() && n == 0` during an active folder drag, give `gap(ctx, pins, 0, verdict)` a generous drop hit zone (e.g., at least one full row height or filling the empty space below `PINNED` up to `DEVICES`/bottom of the sidebar) so hovering anywhere below `PINNED` activates `DropSite::Gap(0)` and shows the insertion indicator.
2. Add an offscreen drag-to-pin test in `crates/strata-app/src/sidebar/tests.rs` with zero pins, dropping a folder 30–40 px below the `PINNED` heading and asserting the folder is pinned.

## Resolution

- Added an empty-pins drop target (`empty_pin_gap`) in `crates/strata-components/src/sidebar/build.rs` that renders only while dragging with zero pins: when no `DEVICES` follow, the drop zone grows to fill the blank sidebar space below `PINNED` (without triggering scroll overflow or breaking overflow scrolling); when `DEVICES` are present, it reserves one row height above `DEVICES` without overlapping device rows. The insertion line always stays anchored immediately beneath the `PINNED` heading.
- Recorded the active drag offer on `drops::background` and `drops::row` hovers in `crates/strata-components/src/sidebar/drops.rs` so local refused drags (such as plain files) never flash an insertion line, and triggered `dnd::repick` in `crates/strata-app/src/sidebar.rs` when blank sidebar space reveals the empty `PINNED` section so `DropSite::Gap(0)` activates immediately without requiring extra pointer motion.
- Added behavioral regression tests in `crates/strata-components/src/sidebar/tests.rs` and `crates/strata-app/src/sidebar/tests.rs` covering Full and Rail modes, blank-space drops, `DEVICES` coexistence, plain-file rejection, overflow scrolling, and Full/Rail vertical alignment.
