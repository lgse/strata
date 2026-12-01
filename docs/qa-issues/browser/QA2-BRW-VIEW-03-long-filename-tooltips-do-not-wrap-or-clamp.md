---
id: QA2-BRW-VIEW-03
title: "Long-filename entry hover tooltips do not wrap or clamp to window width, spanning across the sidebar and clipping off-screen"
status: fixed
severity: P2
area: browser
source_pass: pass2
category: "UI/Visual Bug"
feature_nodes: [browser/view-modes/entry-tooltips]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-BRW-VIEW-03: Long-filename entry hover tooltips do not wrap or clamp to window width, spanning across the sidebar and clipping off-screen

## Summary

Hovering an entry with a long unbroken filename (such as a 118–240 character filename with underscores or no spaces) renders a single unwrapped tooltip line that spans across the entire window — including over the left sidebar — and hard-clips the second half of the filename and extension off the right edge of the window.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live QA (`ver-brw-views` on Rune `81d3d067`): In Icons view (`1200×760`), hovered the 240-char filename `zzzz_extremely_long_240_char_filename_..._END.txt` for 600 ms. Screenshot `ver-qa2-brw-view-03-tooltip-240char.png` shows the black tooltip bar spanning from `x ≈ 5` (directly across the entire sidebar!) past `x = 1200`, cutting off everything after `_with_numbers_0123456789_012` (the entire second half and `_END.txt` are invisible).
  - Source verified at `strata-next` `8c235cb5c` + Rune `81d3d067`:
    - `crates/strata-kit/src/look.rs:158-167`: `Look::help_look()` never calls `.max_width(Some(...))`, leaving `look.max_w = None`.
    - Rune `81d3d067` `crates/rune/src/runtime/input/help.rs:543, 568-575`: falls back to full viewport width (`vw - 2*margin - 2*pad_x`) and lays out words with `self.text.layout_rich(words, &[], look.font, s, Some(...))` (word-boundary wrapping only, NOT `wrap_anywhere`), so a single unbroken 240-char token has `full_width() > vw`, pushing the tooltip box width `w` past the viewport edges.

## Reproduction Steps

1. Create a file with a 240-character filename without spaces (e.g., `zzzz_extremely_long_240_char_filename_..._END.txt`).
2. Open its directory in **Icons** (`Ctrl+2`), **List** (`Ctrl+3`), or **Columns** (`Ctrl+1`) at `1200×760`.
3. Hover the entry (`{"move":{"entry":"zzzz_extremely_long_240_char_filename_..._END.txt"}}`) and wait `600 ms`.
4. Observe that the tooltip stretches across the entire window width (covering the sidebar) and clips the trailing half of the filename off the right window edge.

## Expected vs Actual

- **Expected**: Entry tooltips constrain to a reasonable maximum width (e.g., ~420–480 px, clamped inside window bounds) and break long unbroken filenames across multiple lines (`wrap_anywhere` / soft breaks) so the entire filename and extension remain legible inside the window.
- **Actual**: `Look::help_look()` sets no `.max_width(...)` and Rune's tooltip renderer only wraps at whitespace boundaries, producing a single full-width+ bar that crosses the sidebar and clips off-screen.

## Root Cause

- **Strata-side**: `crates/strata-kit/src/look.rs:158-167` (`Look::help_look()`) omits `.max_width(Some(...))` (which already exists on `rune::HelpLook::max_width` at `crates/rune/src/runtime/input/help_look.rs:203`).
- **Rune tooltip layout**: `crates/rune/src/runtime/input/help.rs:568` uses `self.text.layout_rich(...)` without `wrap_anywhere` / character-level emergency wrapping, so even with `max_width(Some(420.0))` a single space-less filename still overflows `max_w` unless Rune wraps unbroken tokens or Strata inserts zero-width break opportunities / wraps lines.

## Proposed Fix

- Set a bounded `.max_width(Some(...))` (e.g., `420.0` scaled/clamped) in `crates/strata-kit/src/look.rs:158-167` (`Look::help_look()`).
- Ensure unbroken filenames wrap cleanly inside `max_width`: either enable emergency character wrapping (`wrap_anywhere` / `WordBreak::BreakWord`) in Rune's `draw_tooltip` (`help.rs:568`) or format entry tooltip filenames in `strata-app` (`details::entry_tooltip`) with breakable line wrapping / soft break opportunities (preserving copy/a11y cleanliness).
- Add a visual/offscreen regression test verifying a 240-char unbroken filename tooltip stays within `[margin, vw - margin]` and displays its `_END.txt` suffix.

## Resolution

- Added explicit bounded `max_width` (`420.0` pt) and `margin` (`4.0` pt) to `Look::help_look()` plus viewport-clamped `Look::help_look_in(viewport_width)` in `crates/strata-kit/src/look.rs`, wired from `crates/strata-app/src/shell/chrome.rs` so narrow windows clamp tooltips inside `[margin, vw - margin]`.
- Added grapheme-aware soft-wrapping helper `strata_components::tooltip::wrappable` (`crates/strata-components/src/tooltip.rs`) that inserts zero-width space (`U+200B`) break opportunities inside long unbroken runs while leaving short names, naturally spaced/hyphenated names, and metadata lines untouched, and wired it into entry and sidebar tooltips (`details::entry_tooltip_text`, `list/view.rs`, `icons_grid/tile.rs`, `list_table/rows.rs`, `columns/badge.rs`, `sidebar/rows.rs`) without leaking `U+200B` into AccessKit labels or descriptions.
- Added headless behavioral regression tests in `strata-kit`, `strata-components`, and `strata-app` covering `Look::help_look_in`, zero-advance `U+200B` shaping, Unicode/combining/CJK/emoji clusters, 240-char unbroken filenames across Icons/List/Columns views at `1200×760`, and narrow `400×300` viewports.
