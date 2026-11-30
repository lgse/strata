---
id: OPS-DND-15
title: "Deletion confirmation file list omits per-row icons, middle-ellipsizing, and 256 px rounded scrollable container"
status: fixed
severity: P2
area: operations
source_pass: pass1
category: "Parity Gap"
feature_nodes: [operations/trash, operations/delete]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# OPS-DND-15: Deletion confirmation file list omits per-row icons, middle-ellipsizing, and 256 px rounded scrollable container

## Summary

The item list inside deletion confirmation dialogs (`Shift+Delete`, no-Trash fallback, and 10xer `"Move N items to Trash?"`) omits three core structural/visual elements shipped on `main`: per-row 16 px file/folder icons, `.truncate_middle()` on filenames, and a dedicated tinted rounded scrollable container capped at 256 px height (scaling corner radius with `corner_roundness`). Live Pass 2 testing escalated the resulting visual overpainting and warning-text clipping into P1 issue `QA2-OPS-DND-02`.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live QA (`ver-ops-dnd`, Rune `81d3d067`, screenshot `ver-del-confirm-normal.png`): `"Permanently delete 27 items?"` renders bare text-only rows (`sub_folder`, `item_01.txt`, …) with no icons, no tinted rounded container, no independent 256 px scroll viewport, and no middle-ellipsizing (long filenames paint directly over `5 B`, and the 27-item list pushes the warning paragraph off the bottom edge of `scroll-view#delete-confirm-1-body`).
  - Source verified at `crates/strata-app/src/trash/dialog.rs:115-152`.

## Reproduction Steps

1. Open a folder containing folders, files, and at least one file with a long filename (plus 20+ additional items).
2. Select all items (`Ctrl+A`) and press `Shift+Delete` (or enable 10xer mode and press `d`).
3. Inspect the `"Permanently delete …?"` confirmation dialog:
   - Notice rows render no file/folder icons.
   - Notice there is no tinted rounded scrollable list container (`max_h(256.0)`).
   - Notice long filenames do not middle-ellipsize.

## Expected vs Actual

- **Expected**: On `main` (`src/ui/browser/trash/delete_dialog.rs:188-238`, `src/style.css:937-958`, `lgse/strata#1906`/`#1908`), the deletion confirmation list sits inside a tinted rounded scrollable box (max height 256 px, corner radius scaling `0` / `1.8 px` / `6 px` with `corner_roundness`), with each row displaying a 16 px entry icon, a middle-ellipsized filename, and right-aligned size/kind metadata — keeping warning paragraphs permanently visible below the list box.
- **Actual**: `trash/dialog.rs:116-152` renders a bare `rune::col()` directly inside `StrataDialog`'s body, omitting row icons, `.truncate_middle()`, tinted box styling, and the bounded 256 px scroll viewport.

## Root Cause

- `crates/strata-app/src/trash/dialog.rs:116-134` (`item_row`): Constructs `rune::row().child(name).child(size)` with no leading `entry_icon`, and sets `.single_line()` on `name` (line `122`) without `.truncate_middle()`.
- `crates/strata-app/src/trash/dialog.rs:137-152` (`item_list`): Returns an unstyled, unbounded `rune::col().w_full().gap(app.look.space.xxs)` instead of a tinted, padded, rounded (`look.round(3.0)`), independently scrollable container capped at `max_h(256.0)`.

## Proposed Fix

1. In `crates/strata-app/src/trash/dialog.rs:116-134` (`item_row`), prepend a 16 px entry icon (`crate::entry_icon::entry_icon`) and replace `.single_line()` with `.truncate_middle()` (with `.grow(1.0).min_w(0.0)` and non-shrinking size text) so filenames never collide with the size label (also resolving `QA2-OPS-DND-02`).
2. In `crates/strata-app/src/trash/dialog.rs:137-152` (`item_list`), wrap the rows in a tinted rounded scrollable container (`max_h(256.0)`, `radius(look.round(3.0))`, subtle surface fill, border, and padding) so long lists scroll independently and warning paragraphs remain visible above the footer buttons.
3. Add layout/visual regression tests in `crates/strata-app/src/trash/tests.rs` at corner roundness `0`, `60`, and `200` with 1 item, long filenames, and 27 items.

## Resolution

- Confirmed full parity with `main` (`src/ui/browser/trash/delete_dialog.rs` and `src/style.css:937-958`) across all three deletion confirmation variants (`Shift+Delete`, no-Trash fallback, and 10xer `"Move N items to Trash?"`) in `crates/strata-app/src/trash/dialog.rs` (building on the `QA2-OPS-DND-02` truncation and bounded-scroll fix): per-row 16 px `a11y_hidden` entry icons via `entry_art` (`crate::entry_icon::entry_icon`), `.truncate_middle()` on filenames beside non-shrinking right-aligned metadata, and a tinted (`alpha(look.fill.highlight, 0.42)`), rounded (`look.round(3.0)` scaling `0` / `1.8` / `6` px across `corner_roundness` `0` / `60` / `200`), clipped `256` px vertical scroll container with a `Kit` scrollbar keeping warning paragraphs visible below.
- Added offscreen behavioral and invariant regression tests in `crates/strata-app/src/trash/dialog/tests.rs` verifying single-item and multi-item folder/file icon rendering and accessibility hiding, live `corner_roundness` (`0`, `60`, `200`) radius scaling and semantic highlight tint on the 27-item scrollable list, and 10xer `"Move N items to Trash?"` confirmation list parity.
