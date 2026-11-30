---
id: QA2-INT-10X-03
title: "Committing 10xer f filter or s search with Return draws no visual focus ring / cursor indicator on the focused first result (all 3 views)"
status: fixed
severity: P1
area: integration
source_pass: pass2
category: "UI/Visual Bug"
feature_nodes: [integration/10xer-mode/search]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-INT-10X-03: Committing 10xer `f` filter or `s` search with `Return` draws no visual focus ring / cursor indicator on the focused first result (all 3 views)

## Summary

Immediately after committing a 10xer `f` filter or `s` recursive search with `Return`, the first result receives programmatic cursor focus (`app.focused = "alpha.txt"`, `selected = []`), yet **no visual focus ring or cursor outline** is drawn on that row or tile in Columns, List, or Icons. Keyboard-first users cannot see which item the cursor is on until they press `j`, `k`, or `l`.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live QA (`ver-int-10x`, Rune `81d3d067`, Columns view):
    - `f` → `txt` → `Return`: state reported `focused: "alpha.txt", selected: []`; screenshot `03-after-f-return.png` shows zero focus ring / cursor outline around `alpha.txt`.
    - `s` → `txt` → `Return`: state reported `focused: "alpha.txt", selected: []`; screenshot `03-after-s-return.png` shows zero focus ring / cursor outline around `alpha.txt`.
  - Pass 2 (`qa2-int-10x`) also verified the identical bug in List (`30-list-after-f-return.png`) and Icons (`31-icons-after-f-return.png`).
  - Source verified at `crates/strata-app/src/filter/tenxer.rs:315-341` (`cursor_on_first_result`) and `crates/strata-components/src/collection/element/mod.rs:578` (`cursor_shown: st.keyboard && st.active`).

## Reproduction Steps

1. Start `strata --qa` with `--pref tenxer_mode=true` in Columns (`ctrl+1`), List (`ctrl+2`), or Icons (`ctrl+3`) view in a folder containing `alpha.txt` and `beta.txt`.
2. Send `{"key":"f"}`, `{"type":"txt"}`, `{"wait":{"ms":300}}`, `{"key":"Return"}` (do not press `j`/`k`).
3. Capture a screenshot. Observe `alpha.txt` has no cursor outline or focus ring even though `app.focused == "alpha.txt"`.
4. Press `{"key":"Escape"}`, then repeat with `{"key":"s"}`, `{"type":"txt"}`, `{"wait":{"ms":300}}`, `{"key":"Return"}`, and observe the same missing focus ring until `j`/`k` is pressed.

## Expected vs Actual

- **Expected**: Committing `f` or `s` via keyboard `Return` immediately renders the keyboard focus ring on the focused first result across Columns, List, and Icons.
- **Actual**: No visual cursor outline or focus ring is drawn on the first result immediately after `Return` in any of the three views.

## Root Cause

- `crates/strata-components/src/collection/element/mod.rs:578` gates row/tile cursor outline drawing on `cursor_shown: st.keyboard && st.active` (used by `collection/element/row.rs:584-585` and `icons_grid/tile.rs:62`).
- `crates/strata-components/src/collection/element/state.rs:258-261` provides `CollectionState::keyboard_moved(&mut self)` specifically to set `self.keyboard = true; self.hover_live = false;` when keyboard navigation places the cursor from outside the collection's own key handler.
- `crates/strata-app/src/filter/tenxer.rs:315-341` (`cursor_on_first_result`) mutates the cursor via `app.columns.move_cursor_to(open.depth, 0, tx)` (Columns, line `330`) or `collection.selection.move_cursor(source, 0, AnchorRule::Keep)` + `collection.note_selection(source)` (List/Icons, lines `334-339`) without calling `keyboard_moved()` on the target `CollectionState`, leaving `st.keyboard == false`.

## Proposed Fix

- In `crates/strata-app/src/filter/tenxer.rs::cursor_on_first_result` (and inside `Columns::move_cursor_to` / `app.filter.pane`):
  - Call `collection.keyboard_moved()` when placing the cursor on index `0` from keyboard commit (`Return`) or on arrival after `focus_results_or_view`.
  - Also ensure that if a cursor was already set before `Return` (e.g. via `Down` while typing in the prompt), `focus_results_or_view` still marks `collection.keyboard_moved()` on the results collection.
- Add offscreen tests for Columns, List, and Icons verifying `collection.is_keyboard()` (and visible cursor ring) is `true` immediately after committing `f` and `s` with `Return`.

## Resolution

- Added `CollectionState::cursor_shown()` (`keyboard && active`) in `crates/strata-components/src/collection/element/state.rs` and wired `Collection::build` to use it.
- Marked keyboard navigation via `CollectionState::keyboard_moved()` in `Columns::move_cursor_to` and `filter::tenxer::cursor_on_first_result` (including when async `s` search results arrive after `Return`) and ensured `filter::tenxer::focus_results_or_view` marks the focused results collection as keyboard-driven even when a cursor was already set before `Return`.
- Added offscreen behavioral tests in `crates/strata-app/src/filter/tests/tenxer_focus.rs` covering `f` filter + `Return`, `s` recursive search + `Return` (both pre-loaded and async post-`Return` arrival), `Down` + `Return`, pre-existing cursor re-commit, and pointer clicks clearing keyboard mode across Columns, List, and Icons.
