---
id: BRW-NAV-17
title: "Tab name and window title are not held during pending folder clicks in Columns"
status: fixed
severity: P2
area: browser
source_pass: pass1
category: "Parity Gap"
feature_nodes: [browser/tabs]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# BRW-NAV-17: Tab name and window title are not held during pending folder clicks in Columns

## Summary

Pressing the mouse button down on a folder in a parent column in Miller Columns immediately retitles the active tab to the parent directory before the button is released, then switches it to the clicked child folder on release. `main`'s `TabLocation` / `TabLocationHold` mechanism (`lgse/strata#1507`, `#1827`) has not been ported to `strata-next`.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `ver-brw-nav` run on Rune `81d3d067` with two tabs open, column 0 on `strata-qa-fixture-EvVyC4` and column 1 active on `documents`:
    - Before pointer-down on `archive` in column 0: `tab#t-tabs-1 name="documents" [selected] (0,0 134x36)`
    - During pointer-down on `archive` (before release): `tab#t-tabs-1 name="strata-qa-fixture-EvVyC4" [selected] (0,0 236x36)` (immediate flicker to parent directory and tab width jump!)
    - After pointer-up on `archive`: `tab#t-tabs-1 name="archive" [selected] (0,0 119x36)`
  - Source check: `crates/strata-app/src/shell/tabs.rs:267-271` computes `located()` directly from `browser.active_location().or_else(awaited)` with no hold state; searching `crates/strata-app/src/` for `hold_tab_location` / `TabLocation` returns zero matches.

## Reproduction Steps

1. Start a live QA session with at least two folders (`archive`, `documents`) and open a second tab (`Ctrl+T`, then switch back to tab 1 via `Ctrl+Shift+Tab`) so the tab strip is visible.
2. Click `documents` to open column 1, then click `report.md` inside `documents` so column 1 is active (`tab#t-tabs-1` is named `"documents"`).
3. Move to `archive` in column 0 and press primary button without releasing:
   ```bash
   "$QA" ver-brw-nav send '{"move":{"entry":"archive"}}' '{"button_down":1}'
   "$QA" ver-brw-nav send '{"query":"tree"}' | jq -r .result | grep -E "window role|page tab\""
   "$QA" ver-brw-nav send '{"button_up":1}'
   ```

## Expected vs Actual

- **Expected**: Pressing a folder row in a parent column holds the published tab label and window title on `"documents"` until pointer release (and until any remote validation settles), so clicking or cancelling a drag never flickers the tab label to the parent directory (`lgse/strata#1507`, `#1827`).
- **Actual**: On pointer-down, `tab#t-tabs-1` immediately flickers from `"documents"` to the parent folder name (`"strata-qa-fixture-EvVyC4"`), then jumps again to `"archive"` on release.

## Root Cause

- `strata-next`: `crates/strata-app/src/shell/tabs.rs:267-271` (`located`) reads `browser.active_location().or_else(awaited)` directly with no `TabLocationHold` state, and `crates/strata-app/src/columns/` never holds the tab location across pointer-down → pointer-up / validation.
- `main` reference: `src/ui/browser/tab_location.rs:1-211` and `src/ui/browser/tab_location/tests.rs`.

## Proposed Fix

1. Port `TabLocation` / `TabLocationHold` into `crates/strata-app/src/shell/tabs.rs` (or a sibling `tab_location.rs` module) so `located()` returns the held location while a Columns folder press or pending remote validation is active.
2. Acquire a hold on pointer-down of a Columns folder row and release it on click settlement, drag cancellation, or validation completion, then call `app.retitle(tx)`.
3. Port `main`'s `tab_location::tests` as offscreen tests verifying tab label and window title stability across press, cancelled drag, and release.

## Resolution

Ported `TabLocation` per-tab hold state into `crates/strata-app/src/shell/tab_location.rs` (wired through `Here` in `shell/tabs.rs` and `Browser::observe_navigation` in `shell.rs`) and emitted `ColumnsIntent::FolderPressStarted` / `ColumnsIntent::FolderPressEnded` from `ColumnsView` (`crates/strata-components/src/columns/`) before moving the active column on primary single-click folder presses. Releasing on a folder dispatches through `navigate_held_location` (holding through async remote URI validation until completion, rejection, superseding navigation, or parent relocation), while dragging away, cancelling, pressing Escape, losing window focus, switching tabs, or changing view modes releases the pressed hold and retitles cleanly. Added unit parity tests in `crates/strata-app/src/shell/tab_location/tests.rs` and offscreen hosted Columns tests in `crates/strata-app/src/columns/tests/tab_location.rs`.
