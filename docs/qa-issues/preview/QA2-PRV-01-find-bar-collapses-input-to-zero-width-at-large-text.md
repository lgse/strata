---
id: QA2-PRV-01
title: "Preview Find bar collapses text input to 0 px width and pushes buttons off-screen at text_size=24 in a 300 px drawer"
status: fixed
severity: P1
area: preview
source_pass: pass2
category: "UI/Visual Bug"
feature_nodes: [preview/preview-panel/find, preview/preview-panel/layout]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-PRV-01: Preview Find bar collapses text input to 0 px width and pushes buttons off-screen at text_size=24 in a 300 px drawer

## Summary

At `text_size=24` inside a 300 px minimum-width preview drawer (and severely degraded even at 444 px), the single-row Preview Find bar gives priority to its unshrinking status label (`Match 1 of 94,466`, 207 px wide) and three `44×44` px action buttons (132 px total), collapsing `text-input#input` (`Find in preview`) to **`0×30` px** so typed text is completely invisible, clipping `Next match` halfway off the window edge, and pushing `Close find` completely off-screen.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**: Live `qa-agent.sh ver-prv` reproduction on repinned Rune `81d3d067` (`text_size=24`, `browser_mode=list`, `large_1.2m.txt` at 300 px drawer width `x = 900..1200`):
  ```text
  group#preview-find-bar role="panel" (900,104 300x52)
    group#preview-find-field role="panel" (908,109 8x42)
      text-input#input role="text" name="Find in preview" text="0123456789" [focused] (916,115 0x30)
    label#preview-find-status role="label" name="Match 1 of 94,466" (920,119 207x22)
    button#preview-find-previous role="button" name="Previous match" (1131,108 44x44)
    button#preview-find-next role="button" name="Next match" (1179,108 44x44)
    button#preview-find-close role="button" name="Close find" (1227,108 44x44)
  ```
  `text-input#input` has `0 px` width, `preview-find-next` extends past `x = 1200` (`1179..1223`), and `preview-find-close` is completely outside the `1200 px` window (`1227..1271`).

## Reproduction Steps

1. Start a live QA session with `text_size=24` and a large text file (`large_1.2m.txt` containing thousands of occurrences of `0123456789`):
   ```bash
   export STRATA_QA_REPO=/home/wmfeht/dev/strata-next
   "$QA" ver-prv restart --pref text_size=24 --pref browser_mode=list --pref single_click_previews=true
   ```
2. Open the file, shrink the preview drawer to its 300 px minimum width, open Find, and type `0123456789`:
   ```bash
   "$QA" ver-prv send \
     '{"select":{"entry":"large_1.2m.txt"}}' \
     '{"wait":{"preview":true},"message":"large open"}' \
     '{"drag":{"from":{"role":"separator","name":"Preview panel minimum width"},"to":{"role":"separator","name":"Preview panel minimum width"},"to_at":[400,"50%"]},"steps":8}' \
     '{"click":{"role":"button","name":"Find in preview (Ctrl+F)"}}' \
     '{"type":"0123456789"}' \
     '{"query":"tree"}'
   ```
3. Inspect the bounds of `text-input#input`, `button#preview-find-next`, and `button#preview-find-close`.

## Expected vs Actual

- **Expected**: The Find text field always retains a usable minimum width, and all Find controls (`Previous match`, `Next match`, `Close find`, and match count) stay strictly within the preview drawer's horizontal bounds (for example, wrapping the status + buttons onto a second row when the bar is tight, or scaling minimum drawer width with `text_size` and using compact `1/94,466` status formatting).
- **Actual**: `text-input#input` collapses to `0×30` px (`group#preview-find-field` `8×42`), `button#preview-find-next` clips halfway off-screen, and `button#preview-find-close` is pushed completely outside the window (`x = 1227..1271` in a 1200 px window).

## Root Cause

- `crates/strata-components/src/preview_drawer/find.rs:60-63,97-122`:
  - `field` sets `.grow(1.0).min_w(0.0)` with zero minimum usable width.
  - `bar` (`preview-find-bar`) is a single non-wrapping `row()` placing `field`, unshrinking `status_elements(...)`, and three fixed `action_button`s (`44×44` at `text_size=24`) horizontally in sequence.
  - `DrawerRules::STRATA` minimum drawer width (`300 px`) does not scale with `text_size`, so `207 + 3 * 44 + gaps + padding > 300 px` crushes the field to `0 px` and overflows the row rightwards.

## Proposed Fix

1. In `crates/strata-components/src/preview_drawer/find.rs:97-122`, detect tight drawer widths (or make `preview-find-bar` a responsive two-row layout when available width cannot fit `min_field_width + status + 3 * button_width`): place `field` + `Close find` on row 1, and `status` + `Previous`/`Next` on row 2 (or compact the status label to `1/94,466` when tight), guaranteeing a usable minimum width for `text-input#input` and keeping every button inside the drawer bounds.
2. Optionally scale minimum preview drawer width modestly with `look` text scale (coordinated with `QA2-PRV-03`).
3. Add a component / `--qa` regression test at `text_size=24` and `300 px` drawer width asserting `text-input#input` width >= `80 px` and every Find bar child lies strictly inside `preview-find-bar`'s bounding box.

## Resolution

Updated `crates/strata-components/src/preview_drawer/find.rs` (receiving `solved.pane` from `crates/strata-components/src/preview_drawer/mod.rs`) to measure the required single-row width (scaled minimum field width, measured match status/partial indicator, and action buttons) against the drawer pane width. When the single row would cramp the query field or overflow the drawer, `preview-find-bar` switches to a two-row layout with the query input and `Close find` on row 1 and the truncating match status/partial indicator plus `Previous match`/`Next match` on row 2 while preserving `preview-find-field`'s element path so typing keeps focus across layout transitions. Added offscreen Rune regression tests in `crates/strata-components/src/preview_drawer/tests.rs`.
