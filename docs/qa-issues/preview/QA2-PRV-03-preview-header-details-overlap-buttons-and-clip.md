---
id: QA2-PRV-03
title: "Preview header metadata (preview-details) overlaps header action buttons and clips vertically at text_size=24"
status: fixed
severity: P2
area: preview
source_pass: pass2
category: "UI/Visual Bug"
feature_nodes: [preview/preview-panel, preview/preview-panel/layout]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-PRV-03: Preview header metadata (preview-details) overlaps header action buttons and clips vertically at text_size=24

## Summary

In the preview drawer header, `group#preview-details` (Size · Modified · Type) does not clip or shrink its non-final items and paints directly over the header action buttons (`View source`, `Find`, `Open`, `Wrap`) — reproducible even at default `text_size=medium` when an ISO/absolute date is shown in a 300 px drawer, and leaving a dangling `"·"` when the MIME type collapses to `0 px`. At `text_size=24`, the fixed-height `52 px` `preview-header` also clips the `59 px` `preview-handle` vertically.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**: Live `qa-agent.sh ver-prv` reproductions on repinned Rune `81d3d067`:
  1. **`text_size=medium`, `date_format=iso`, `rich.md`, 300 px drawer (`x = 900..1200`)**:
     ```text
     group#preview-header role="panel" (900,36 300x36)
       group#preview-handle role="panel" (908,38 146x32)
         group#preview-details role="panel" (930,58 124x12)
           label#preview-detail-0 name="12.4 kB" (930,58 46x12)
           label name="·" (978,58 7x12)
           label#preview-detail-1 name="2026-11-29 22:00" (987,58 106x12)  <-- extends to x=1093!
           label name="·" (1094,58 7x12)                                   <-- extends to x=1101!
           label#preview-detail-2 name="text/markdown" (1103,58 0x12)      <-- 0 px wide!
       button#preview-view-switch (1058,42 24x24)                          <-- overlapped!
       button#preview-find (1086,42 24x24)                                 <-- overlapped!
     ```
  2. **`text_size=24`, `large_1.2m.txt`, 300 px drawer**:
     ```text
     group#preview-header role="panel" (900,52 300x52)
       group#preview-handle role="panel" (908,48 94x59)                    <-- 59 px > 52 px!
         group#preview-details role="panel" (944,86 58x22)
           label#preview-detail-0 name="1.3 MB" (944,86 73x22)             <-- wider than 58 px parent!
           label#preview-detail-1 name="2026-11-29 22:00" (1033,86 195x22) <-- spans x=1033..1228!
           label#preview-detail-2 name="text/plain" (1244,86 0x22)
       button#preview-find (1006,56 44x44)                                 <-- overlapped!
     ```

## Reproduction Steps

1. Default text size overlap:
   ```bash
   export STRATA_QA_REPO=/home/wmfeht/dev/strata-next
   "$QA" ver-prv restart --pref text_size=medium --pref date_format=iso --pref browser_mode=list --pref single_click_previews=true
   "$QA" ver-prv send \
     '{"select":{"entry":"rich.md"}}' \
     '{"wait":{"preview":true},"message":"rich open"}' \
     '{"drag":{"from":{"role":"separator","name":"Preview panel minimum width"},"to":{"role":"separator","name":"Preview panel minimum width"},"to_at":[400,"50%"]},"steps":8}' \
     '{"query":"tree"}'
   ```
2. Large text vertical clipping + overlap:
   ```bash
   "$QA" ver-prv restart --pref text_size=24 --pref browser_mode=list --pref single_click_previews=true
   "$QA" ver-prv send \
     '{"select":{"entry":"large_1.2m.txt"}}' \
     '{"wait":{"preview":true},"message":"large open"}' \
     '{"drag":{"from":{"role":"separator","name":"Preview panel minimum width"},"to":{"role":"separator","name":"Preview panel minimum width"},"to_at":[400,"50%"]},"steps":8}' \
     '{"query":"tree"}'
   ```

## Expected vs Actual

- **Expected**: `preview-header` grows vertically (`min_h` instead of fixed `h`) to enclose `preview-handle` without clipping descenders at large `text_size`; `preview-details` clips/ellipsizes cleanly inside `preview-handle`'s bounds without painting over any header action button; and trailing `"·"` separators do not dangle when subsequent detail segments do not fit.
- **Actual**: `preview-details` has no clipping and only sets `.grow(1.0).min_w(0.0)` on the final segment, so earlier segments overflow right across action buttons while the final segment collapses to `0 px` behind a dangling `"·"`; and `preview-header` hardcodes `.h(...)` smaller than `preview-handle` at `text_size=24`.

## Root Cause

- `crates/strata-components/src/preview_drawer/header.rs:78-81`: `preview-header` uses fixed `.h(look.frame.bar + 2.0 * look.frame.inset)` instead of `.min_h(...)` with vertical padding, clipping `title + details` (`59 px` at `text_size=24`) inside `52 px`.
- `crates/strata-components/src/preview_drawer/header.rs:267-294` (`details_row`):
  - `line` (`preview-details`) does not `.clip()` overflow.
  - Only the last item (`index + 1 == details.len()`) gets `.grow(1.0).min_w(0.0)`, so `detail-0` and `detail-1` expand past `preview-details`'s width and paint over `controls`, while `detail-2` shrinks to `0 px` leaving a stray `"·"` separator visible.

## Proposed Fix

1. Change `crates/strata-components/src/preview_drawer/header.rs:81` from `.h(look.frame.bar + 2.0 * look.frame.inset)` to `.min_h(look.frame.bar + 2.0 * look.frame.inset).py(look.frame.inset)` so `preview-header` fits `preview-handle` cleanly at `text_size=24` and above.
2. In `details_row` (`header.rs:267-294`), clip overflow on `preview-details` (or combine/truncate segments into a single ellipsized metadata line / progressively drop trailing `· detail` pairs when they do not fit) so metadata text never paints outside `preview-handle` or over action buttons and never leaves a dangling `"·"`.
3. Add component / `--qa` tests at both `(text_size=medium, date_format=iso, 300 px)` and `(text_size=24, 300 px)` asserting `preview-handle` fits vertically inside `preview-header` and no `preview-detail-*` box intersects any header button.

## Resolution

Fixed in `crates/strata-components/src/preview_drawer/header.rs` and `crates/strata-components/src/preview_drawer/mod.rs`:
- Changed `preview-header` from fixed `.h(look.frame.bar + 2.0 * look.frame.inset)` to `.min_h(look.frame.bar + 2.0 * look.frame.inset).py(look.frame.inset)` so default text sizes keep the standard bar height while larger text sizes (`24`, `32`, `48`) grow vertically to enclose `preview-handle` without clipping.
- Passed `solved.pane` into `header::header`, computed the exact handle/heading width remaining after header controls and icon, switched `preview-title` to `.w_full().truncate()`, clipped `preview-handle`, heading, and `preview-details`, and progressively included only `preview-detail-*` segments that fit with `.truncate().grow(1.0).min_w(0.0)` on the final visible segment so metadata never overlaps header action buttons or leaves a dangling `"·"` separator.
- Added offscreen Rune layout tests in `crates/strata-components/src/preview_drawer/tests.rs` covering narrow `300 px` drawers at `text_size` 13, 14, 24, and 48 as well as wide `600 px` drawers.
