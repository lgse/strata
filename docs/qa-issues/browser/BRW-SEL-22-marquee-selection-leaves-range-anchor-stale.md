---
id: BRW-SEL-22
title: "Marquee selection does not update the range anchor, leaving subsequent Shift+arrow extending from a stale entry (lgse/strata#1871)"
status: fixed
severity: P2
area: browser
source_pass: pass1
category: "Main Bug (Still Present)"
feature_nodes: [browser/selection, browser/selection/marquee]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# BRW-SEL-22: Marquee selection does not update the range anchor, leaving subsequent `Shift+arrow` extending from a stale entry (`lgse/strata#1871`)

## Summary

Completing a rubber-band marquee selection updates `Selection::members` without updating `Selection::anchor` or `Selection::cursor`. Consequently, pressing `Shift+Down` or `Shift+Up` immediately after a marquee selection jumps back and extends a range from whatever entry was anchored prior to the marquee — carrying over `main`'s known bug (`lgse/strata#1871`) and now affecting Columns as well as Icons and List.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Verified live in Pass 2 (`qa2-brw-sel`) and on Rune `81d3d067`: selecting `alpha-folder`, marquee-selecting lower entries, and pressing `Shift+Down` leaves focus and range anchor stuck on `alpha-folder` (`selected: ["alpha-folder", "many-files"]`) instead of extending from the marquee's selected range.
  - Verified directly in `crates/strata-components/src/collection/selection/mod.rs:524-568`: `begin_band`, `band`, and `end_band` only touch `self.members`, `self.gesture`, and `provisional`, never updating `self.anchor` or `self.cursor`.

## Reproduction Steps

1. Launch Strata in List, Icons, or Columns view on a folder with at least 6 entries (`alpha-folder`, `many-files`, `unreadable-dir`, `note-a.txt`, `notes.txt`, `todo.txt`).
2. Click `alpha-folder` (sets cursor & anchor to row 0).
3. Drag a marquee box from empty space below `todo.txt` upward across `todo.txt` and `notes.txt` and release.
4. Press `Shift+Down`.
5. Observe the selection jumps back to `["alpha-folder", "many-files"]` (extending from the stale pre-marquee anchor at row 0) instead of extending from the marquee selection.

## Expected vs Actual

- **Expected**: After a marquee drag selects one or more entries, `Selection::anchor` and `Selection::cursor` align to the marquee's selected boundary so a subsequent `Shift+arrow` extends smoothly from the marquee selection.
- **Actual**: `anchor` and `cursor` remain at their pre-marquee entry, causing `Shift+arrow` to discard or jump away from the marquee selection (`lgse/strata#1871`, now in all 3 views).

## Root Cause

- `crates/strata-components/src/collection/selection/mod.rs:524-568` (`begin_band`, `band`, `end_band`):
  ```rust
  pub fn end_band(&mut self) {
      if matches!(self.gesture, Gesture::Band(_)) {
          self.gesture = Gesture::None;
      }
  }
  ```
  Neither `band()` nor `end_band()` updates `self.anchor` or `self.cursor` when the marquee selects entries.
- Reference in `main`: `src/ui/marquee.rs`, `lgse/strata#1871`.

## Proposed Fix

1. In `crates/strata-components/src/collection/selection/mod.rs`, update `band()` / `end_band()` (when the marquee has selected at least one entry) to set `self.anchor` and `self.cursor` to the marquee's leading/trailing selected boundary (matching drag direction or first/last crossed entry).
2. Add unit tests in `crates/strata-components/src/collection/selection/tests.rs` performing `begin_band` → `band` → `end_band` followed by `Shift+Down` and `Shift+Up`, asserting the range extends from the marquee selection rather than the stale pre-marquee anchor.

## Resolution

Updated `Selection::end_band` (with `BandDirection` derived in `MarqueeMachine::end` from drag direction across list, grid, and column geometries) to align `anchor` and `cursor` to the marquee's selected boundary on release while preserving pre-band state on empty bands and `Escape` cancel. Tracked marquee-release state via `Selection::ended_band` (cleared automatically on any subsequent selection operation) and guarded `preview::follow` (`follow_synced_focus`) and `Preview::poll` so marquee release in List, Icons, Columns, or filter results keeps a closed enabled preview closed (`#1122`) while immediate follow-up navigation resumes preview normally. Added unit, property, marquee-machine, keyboard, preview, and cross-view (`list`, `icons`, `columns`) integration tests.
