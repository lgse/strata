---
id: QA2-BRW-VIEW-07
title: "Columns 'Column width' resize caption overlaps row 1's item-count badge, and Icons 2-line wrapping leaves trailing spaces before ellipsis / splits short extensions"
status: fixed
severity: P3
area: browser
source_pass: pass2
category: "UI/Visual Bug"
feature_nodes: [browser/view-modes/columns, browser/view-modes/icons]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-BRW-VIEW-07: Columns "Column width" resize caption overlaps row 1's item-count badge, and Icons 2-line wrapping leaves trailing spaces before `…` / splits short extensions

## Summary

Two visual and typography polish defects affect Columns and Icons views: (1) hovering or dragging a Miller Column's right resize edge pins the `"Column width"` caption pill directly over row 1's right side, obscuring row 1's item-count/size badge and folder disclosure chevron; and (2) Icons view's 2-line caption wrapping (`wrap_anywhere`) splits short file extensions mid-extension (e.g., `sample_icon.s` / `vg`) and preserves trailing whitespace immediately before `…` (e.g., `file with   …` / `py) [v2].txt`).

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live QA (`ver-brw-views` on Rune `81d3d067`): In Icons view (`1200×760`, 13 px text, 64 px thumbnails), screenshot `ver-qa2-brw-view-03-tooltip-240char.png` confirms `sample_icon.svg` wraps mid-extension as `sample_icon.s` / `vg` and `file with   multiple spaces (copy) [v2].txt` wraps with trailing spaces before the ellipsis and `py) [v2].txt` on line 2.
  - Pass 2 screenshot `columns-resized-wider.png` and source verification at `8c235cb5c`:
    - `crates/strata-components/src/columns/column.rs:90-110`: pins the `"Column width"` pill at `top = tokens::header_height(look) + look.space.sm`, `right = EDGE_REACH + look.space.xs`, placing it directly over row 1's badge and chevron (`paint_order(2)`).
    - `crates/strata-components/src/icons_grid/caption.rs:96-104, 164-177`: measures with `RichLayoutOptions::new().wrap_anywhere()` (splitting unconditionally at any grapheme, including mid-extension `.s`/`vg`), and `CutSearch::fill()` slices symmetrically by grapheme count (`head = keep.div_ceil(2)`, `tail = keep / 2`) without trimming trailing spaces before `…` or leading spaces after `…`.

## Reproduction Steps

1. **Columns resize caption**: In **Columns** view (`Ctrl+1`), rest the pointer on a column's right resize handle for 400 ms or drag it `+140 px` (`{"drag":{"from":{"pane":"<root>"},"from_at":["end-1","50%"],"to":{"pane":"<root>"},"to_at":["end+140","50%"]},"steps":12}`). Observe the `"Column width"` pill covering row 1's `2 items >` badge and disclosure chevron.
2. **Icons 2-line caption**: In **Icons** view (`Ctrl+2`, `1200×760`, 64 px thumbnails, 13 px text), view files named `sample_icon.svg` and `file with   multiple spaces (copy) [v2].txt`. Observe `sample_icon.s` / `vg` and trailing spaces before `…`.

## Expected vs Actual

- **Expected**:
  1. The `"Column width"` caption renders in the column header band or anchored beside the pointer/handle without obscuring row 1's badge and chevron.
  2. Icons 2-line captions trim whitespace immediately adjacent to the middle ellipsis `…` and prefer breaking before `.ext` (or word/separator boundaries) rather than splitting a 3-letter extension like `.svg` across lines.
- **Actual**:
  1. The `"Column width"` pill floats directly over row 1's right-hand badge and chevron.
  2. `wrap_anywhere` splits `sample_icon.svg` as `sample_icon.s` / `vg`, and middle truncation leaves trailing spaces before `…`.

## Root Cause

- `crates/strata-components/src/columns/column.rs:103-108`: `.pin(None, Some(tokens::header_height(look) + look.space.sm), Some(EDGE_REACH + look.space.xs), None)` places the caption inside row 1's vertical span.
- `crates/strata-components/src/icons_grid/caption.rs:96-104`: `measure()` uses `RichLayoutOptions::new().wrap_anywhere()`, allowing line breaks anywhere inside short extensions even when a cleaner break exists at `_` or `.`.
- `crates/strata-components/src/icons_grid/caption.rs:164-177`: `CutSearch::fill()` concatenates `&name[..head_end] + "…" + &name[tail_start..]` without trimming trailing whitespace on the head slice.

## Proposed Fix

- In `crates/strata-components/src/columns/column.rs:103-108`, position the `"Column width"` caption vertically centered in the header band (or aligned with the pointer's drag/hover `y` offset clear of row 1's badge) so row 1's item count and chevron stay legible.
- In `crates/strata-components/src/icons_grid/caption.rs`:
  - Trim trailing whitespace on the head slice (`trim_end()`) before appending `'…'` in `CutSearch::fill()`.
  - Prefer word/separator wrapping (falling back to `wrap_anywhere` only for tokens wider than `width`, or keeping short `.ext` suffixes attached when they fit on line 2).
- Add unit tests in `crates/strata-components/src/icons_grid/caption.rs` covering `sample_icon.svg` and multi-space filenames.

## Resolution

- Repositioned the Columns `"Column width"` resize caption (`crates/strata-components/src/columns/column.rs`) vertically centered inside the column header band (`tokens::header_height(look)`), right-aligned clear of the resize edge and clamped to the column width, keeping row 1's badge and disclosure chevron unobscured across text sizes.
- Updated Icons caption formatting and tile rendering (`crates/strata-components/src/icons_grid/caption.rs`, `tile.rs`) to trim whitespace graphemes immediately before and after `'…'` during middle truncation, insert zero-width break opportunities at filename separators (`_`, `/`, `\`, `-` before digits) and before `.ext` dots on overflowing sub-tokens so short extensions stay intact, and share the exact measured display string and highlight span mapping between measurement and Rune layout.
- Added behavioral tests in `crates/strata-components/src/columns/tests/drawn.rs`, `crates/strata-components/src/icons_grid/tests.rs`, and `crates/strata-components/src/icons_grid/tests/runtime.rs`.
