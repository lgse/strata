---
id: BRW-NAV-08
title: "Long-press on Back button does not cancel when pointer drags off the button"
status: fixed
severity: P2
area: browser
source_pass: pass1
category: "Rune Bug"
feature_nodes: [browser/navigation/back-history]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# BRW-NAV-08: Long-press on Back button does not cancel when pointer drags off the button

## Summary

Holding the primary mouse button down on the Back button, dragging the pointer well away from the button before the 0.5 s hold threshold, and keeping the button pressed still opens the back-history menu. Unlike `main`'s `gtk::GestureLongPress`, which cancels when the pointer moves past the drag threshold, `strata-next` ignores `Phase::Move` completely.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `ver-brw-nav` run on Rune `81d3d067` (in List view with back history):
    `{"drag":{"from":{"role":"button","name":"Back (Alt+←)"},"to":{"role":"button","name":"Back (Alt+←)"},"to_at":[80,80]},"release":false}` followed by `{"wait_ms":650}` opened `menu#pane-history-menu role="menu" name="Back history" (207,66 360x685)` even though the pointer moved 80 px diagonally off the Back button.
  - Source check: `crates/strata-app/src/pane_header/mod.rs:193-204` (`held`) has `Phase::Move => {}`.

## Reproduction Steps

1. Start a live QA session, switch to List view (`Ctrl+3`), and visit at least two folders so Back is enabled.
2. Press and hold primary mouse button on `Back (Alt+←)`, drag 80 px away without releasing, and wait 650 ms:
   ```bash
   "$QA" ver-brw-nav send '{"drag":{"from":{"role":"button","name":"Back (Alt+←)"},"to":{"role":"button","name":"Back (Alt+←)"},"to_at":[80,80]},"release":false}'
   "$QA" ver-brw-nav send '{"wait_ms":650}'
   "$QA" ver-brw-nav send '{"query":"tree"}' | jq -r .result | grep "pane-history-menu"
   ```

## Expected vs Actual

- **Expected**: Moving the pointer past the drag threshold (8 px) or off the Back button before 0.5 s cancels the hold gesture so the back-history menu does not open (matching `main`'s `gtk::GestureLongPress` and `qa/sweeps/browser.md`).
- **Actual**: `Phase::Move` is a no-op; the hold timer fires at 0.5 s and opens `menu#pane-history-menu`.

## Root Cause

- `strata-next`: `crates/strata-app/src/pane_header/mod.rs:193-204`:
  ```rust
  match drag.phase {
      Phase::Down => { header.held = Some(tx.clock()); ... }
      Phase::Move => {}
      Phase::Up => header.held = None,
  }
  ```
  `header.held` is never cleared on `Phase::Move` when displacement exceeds the drag threshold.
- `main` reference: `src/ui/browser/pane_header.rs:195-201` (`gtk::GestureLongPress`).

## Proposed Fix

1. In `crates/strata-app/src/pane_header/mod.rs:201`, replace `Phase::Move => {}` with a threshold check (e.g., `if drag.dx.hypot(drag.dy) > DRAG_THRESHOLD { header.held = None; }`, using the standard 8 px drag slop).
2. Add an offscreen test in `crates/strata-app/src/pane_header/tests.rs` pressing Back, moving >8 px away before `history::HOLD`, advancing the clock past `history::HOLD`, and asserting `app.pane_header.menu` remains closed.

## Resolution

- Updated `pane_header::held` in `crates/strata-app/src/pane_header/mod.rs` to clear `header.held` on `Phase::Move` whenever straight-line pointer displacement (`drag.dx.hypot(drag.dy)`) exceeds `rune::drag_out::DRAG_THRESHOLD` (8 pt on Linux).
- Added offscreen regression tests in `crates/strata-app/src/pane_header/tests.rs` verifying that dragging past the threshold (both far off Back and diagonally just past the threshold, including returning onto Back without a fresh press) cancels the Back hold menu, while small micro-jitter within the threshold still opens the back-history menu after `history::HOLD`.
