---
id: QA2-BRW-VIEW-04
title: "Keyboard navigation, directory entry, and horizontal/vertical scrolling trigger spurious hover tooltips under stationary pointers"
status: fixed
severity: P2
area: browser
source_pass: pass2
category: "Rune Bug"
feature_nodes: [browser/view-modes/entry-tooltips, browser/view-modes/columns, browser/view-modes/icons]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: ["anomalyco/rune#2846"]
consolidated_ids: []
---

# QA2-BRW-VIEW-04: Keyboard navigation, directory entry, and horizontal/vertical scrolling trigger spurious hover tooltips under stationary pointers

## Summary

Whenever keyboard navigation (`Left`, `Right`, `End`, `Return`, `Alt+Up`), directory loading, or viewport/strip scrolling moves a different entry underneath a **stationary** mouse pointer, Strata immediately arms and pops up that entry's hover tooltip on top of unrelated rows or cards — even though the user never moved the mouse.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live QA (`ver-brw-views` on Rune `81d3d067`): Drilled down 5 levels in Columns (`deep/level-1/.../level-4`), placed pointer once at `(350, 120)`, then pressed `{"key":"Left"}` 3 times without moving the pointer and waited `600 ms`. Screenshot `ver-qa2-brw-view-04-columns-left.png` shows the `"level-1\nNov 14, 2023"` tooltip popped open right beneath the stationary cursor after pure keyboard navigation.
  - Same behavior observed in Pass 2 across Icons directory entry (`Return` / `Alt+Up` into `media/` or root) and keyboard scrolling (`End` in `tall/`).
  - Source verified in Rune `81d3d067` `crates/rune/src/runtime/input/help.rs:113-157, 391-415`: `step()` re-evaluates `pointer_help_over()` on every `Event::Frame` using the cached stationary pointer coordinates; whenever scrolling or navigation changes the element under `(x, y)`, `Over::Help(at)` differs from `tip.target()`, triggering `leave(tip, Some(at), now, delays)` -> `Tip::Waiting` (or immediate `Tip::Open` if warm) without requiring any actual pointer movement.

## Reproduction Steps

1. **Columns**: Open `deep/level-1/level-2/level-3/level-4` in Columns view, place the pointer over the columns area (`{"move":{"x":350,"y":120}}`), then press `{"key":"Left"}` 3–4 times without moving the pointer and wait `600 ms`.
2. **Icons (navigation)**: Place the pointer over the Icons grid area, select `tall` or `media`, press `{"key":"Return"}` or `{"key":"alt+Up"}` without moving the pointer, and wait `600 ms`.
3. **Icons (keyboard scrolling)**: Inside `tall/` (70 entries), press `{"key":"End"}` without moving the pointer and wait `600 ms`.
4. Observe in all three cases that an entry tooltip pops up for whichever unrelated row/tile scrolled or loaded beneath the stationary cursor.

## Expected vs Actual

- **Expected**: Pure keyboard navigation, directory changes, and keyboard-driven scrolling do not trigger hover tooltips until the pointer actually moves and rests on an entry.
- **Actual**: Any element that slides or loads beneath a stationary pointer starts a new tooltip wait (or opens immediately if warm) and pops up a tooltip covering neighboring items.

## Root Cause

- Rune `81d3d067` `crates/rune/src/runtime/input/help.rs:113-157, 391-415`: Rune's tooltip state machine (`Tip`) polls `pointer_help_over()` on every frame based solely on hit-testing the last pointer position `(x, y)` without gating new `Tip::Waiting` arming on an actual pointer-move event (closely related to `anomalyco/rune#2846`, where `Tip::Waiting` does not track pointer motion).
- Strata's `columns`, `icons_grid`, and `list_table` attach `.help(...)` unconditionally to rows even while the collection is in keyboard-driven mode (`row_hover() == false`).

## Proposed Fix

- **Strata-side**: Gate row/tile `.help(...)` attachment (or suppress hover tooltips) when `collection.row_hover()` is `false` (i.e., while keyboard navigation/scrolling is active until the pointer next moves, matching `strata-components`'s existing `hover_live` suppression for row hover highlights!).
- **Upstream Rune (complementary to `anomalyco/rune#2846`)**: Only arm `Tip::Waiting` for a new `Over::Help(at)` after real pointer motion, or dismiss/suppress tooltips on keyboard input and scroll changes until the pointer moves.
- Add offscreen regression tests in `strata-app` pressing `Left` in deep Columns and `End`/`Return` in Icons with a stationary pointer and asserting `help_tooltip().is_none()`.

## Resolution

- Gated entry hover tooltips (`.help(...)` and `.help_when_truncated(...)`) on `rcx.hover_live` across Columns (`columns/badge.rs`), Icons (`icons_grid/tile.rs`), List (`list_table/rows.rs`), and filtered List results (`list/view.rs`), leveraging `Collection`'s existing `frame.hover_live` row memo key so toggling hover cleanly detaches and re-attaches tooltips without affecting accessible names or descriptions.
- Suppressed `hover_live` until the next pointer move on directory entry (`CollectionState::enter`), handled keyboard navigation (`route::dispatch`, `route::on_key`), wheel scrolling (`Collection::build`, `columns/strip.rs`), and Columns strip navigation/glides/truncation (`columns/view.rs`, `columns/state.rs`).
- Added offscreen and component behavioral regression tests covering Columns `Left`, Icons/List `Return` and `Alt+Up`, keyboard `End` and wheel scrolling, and pointer-move recovery.
- Upstream `anomalyco/rune#2846` remains the complementary enhancement for intra-element pointer-motion rest reset tracked in `BRW-VIEW-14`.
