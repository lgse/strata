---
id: QA2-BRW-SEL-05
title: "Properties dialog with a long filename at narrow/short sizes crushes the body to a ~34 px slit, and vertically centers LOCATION on multi-line paths"
status: fixed
severity: P2
area: browser
source_pass: pass2
category: "UI/Visual Bug"
feature_nodes: [browser/properties]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-BRW-SEL-05: Properties dialog with a long filename at narrow/short sizes crushes the body to a ~34 px slit, and vertically centers `LOCATION` on multi-line paths

## Summary

Two layout defects affect the Properties dialog when displaying long filenames or multi-line values:
1. `StrataDialog` wraps its header title with no line cap; on a 153-character filename in a `360×320` window, the header expands to 8 lines (~200 px tall), crushing `scroll-view#properties-*-body` down to a ~34 px slit where only one fragment of the path is visible and `"LOCATION"` is pushed completely out of view.
2. `DetailRow::build` (and `raw_details::section_el`) aligns the key label (`LOCATION`, etc.) with `.center_y()`, vertically centering the key against 2–5 lines of wrapped path text instead of top-aligning with the first line of its value.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live-retested on Rune `81d3d067` (`ver-brw-sel` session, `qa2-brw-sel-05-props-360x320.png`):
    ```text
    dialog#properties-2-dialog role="dialog" name="super-long-filename-..." (12,12 336x296)
      label#properties-2-subtitle role="label" name="Plain text document" (80,202 220x12)
      scroll-view#properties-2-body role="scroll pane" (12,226 336x34)
        label role="label" name="LOCATION" (28,330 128x16)
      button#properties-2-open role="button" name="Open" (96,272 55x24)
    ```
  - Screenshot confirms an 8-line header consuming ~200 px of the 296 px dialog, leaving a 34 px body slit showing only `"/tmp/strata-qa-"` with `"LOCATION"` out of view.
  - Verified in `crates/strata-components/src/dialog/action.rs:404-412` (uncapped `.wrap()` title) and `crates/strata-app/src/properties/view.rs:243-258` / `crates/strata-app/src/raw_details.rs:152-172` (`.center_y()` on `DetailRow` and `raw_details` rows).

## Reproduction Steps

1. Create a file with a 153-character name (`super-long-filename-that-should-wrap-or-truncate-cleanly-across-columns-list-icons-and-properties-dialog-0123456789-abcdefghijklmnopqrstuvwxyz-end.txt`).
2. Send:
   ```json
   {"select":{"entry":"super-long-filename-that-should-wrap-or-truncate-cleanly-across-columns-list-icons-and-properties-dialog-0123456789-abcdefghijklmnopqrstuvwxyz-end.txt"}}
   {"key":"alt+Return"}
   {"wait":{"dialog":true}}
   {"resize":{"width":360,"height":320}}
   {"wait":{"window_width":360}}
   {"query":"tree"}
   ```
3. Inspect `scroll-view#properties-*-body` height (`34 px`) and observe the vertically centered `LOCATION` label even at `1200×760`.

## Expected vs Actual

- **Expected**: Long Properties dialog titles cap line count (e.g., 2–3 lines with middle-ellipsizing or bounded header height) so the scrollable Properties body retains usable vertical space in small windows; multi-line detail rows (`LOCATION`, etc.) top-align their heading label with the first line of the value.
- **Actual**: The header grows to 8 lines (~200 px), shrinking the body to 34 px, and `DetailRow` vertically centers `LOCATION` against wrapped multi-line paths.

## Root Cause

- `crates/strata-components/src/dialog/action.rs:404-412`: `text(keep_words_whole(&self.title)).wrap()` has no `.max_lines(...)` or middle-ellipsizing cap (and `header` has no max-height bound).
- `crates/strata-app/src/properties/view.rs:243-246` (`DetailRow::build`) and `crates/strata-app/src/raw_details.rs:152-155` (`section_el`): use `row().w_full().gap(look.space.md).center_y()` instead of top/first-baseline alignment for multi-line wrapped values.

## Proposed Fix

1. Cap the `StrataDialog` header title (or Properties title via middle-ellipsizing / `.max_lines(2)` or `3` with full title preserved on `dialog` accessible name and tooltip if truncated) in `crates/strata-components/src/dialog/action.rs:404-412` so headers cannot consume the dialog body at small heights.
2. In `crates/strata-app/src/properties/view.rs:243-258` (`DetailRow::build`) and `crates/strata-app/src/raw_details.rs:152-172`, replace `.center_y()` with top alignment (`.items_start()` with optical top offset matching heading-to-body baseline) so key labels stay anchored to line 1 of wrapped values (while keeping single-line rows and trailing spinner/warning icons aligned).
3. Add a layout test in `crates/strata-app/src/properties/tests.rs` opening Properties for a 150-char filename at `360×320` and asserting `scroll-view#properties-*-body` retains a usable height (e.g., `>= 120 px`) and `LOCATION` aligns with the top of its value.

## Resolution

- Bounded `StrataDialog` header titles to `TITLE_MAX_LINES` (2 lines) with `.wrap_anywhere().max_lines(2)` and added `StrataDialog::title_elide_middle(bool)` so Properties preserves both the leading name and file extension when clamping long filenames while keeping the full unclipped filename on the dialog's accessible name.
- Switched detail rows in `properties::view::DetailRow::build`, `raw_details::section_el`, and `drive_dialogs::properties::detail_row` from `.center_y()` to `.items_start()` with semantic line-height-derived top alignment for the heading label (and line-1 vertical centering for trailing spinner/warning suffixes), so headings anchor to the first line of wrapped values across all text sizes.
- Added headless regression tests in `crates/strata-components/src/dialog/tests.rs`, `crates/strata-app/src/properties/tests.rs`, and `crates/strata-app/src/raw_details/tests.rs`.
