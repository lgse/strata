---
id: BRW-SEL-06
title: "Unselected background tabs receive Presence::Focused instead of Presence::Hidden, causing continuous network polling"
status: fixed
severity: P1
area: browser
source_pass: pass1
category: "Rune Bug"
feature_nodes: [browser/directory-monitoring/network-checks]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# BRW-SEL-06: Unselected background tabs receive `Presence::Focused` instead of `Presence::Hidden`, causing continuous network polling

## Summary

`shell::presence::follow` gives every parked (unselected) tab in a window the active window's `Presence` (`Focused` or `Visible`) instead of `Presence::Hidden`. As a result, background tabs open on NFS, SMB, sshfs, or GVfs keep issuing periodic 3-second network stamp checks while unselected, and switching back to a tab that sat inactive for ≥30 seconds never triggers the `Hidden -> Focused` return-check transition.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `crates/strata-app/src/shell/presence.rs:32-38` explicitly passes `presence` (not `Presence::Hidden`) to `app.window.tabs.for_each_parked(|browser, _| give(browser, presence))`.
  - `crates/strata-app/src/shell/presence/tests.rs:43, 47, 53, 64` currently asserts `vec![Presence::Focused; 2]` and `vec![Presence::Focused; 3]` across all tabs instead of `[Focused, Hidden, ...]`.

## Reproduction Steps

1. Open two tabs in one Strata window, with Tab 1 pointed at a network mount (NFS/SMB/sshfs/GVfs) and Tab 2 active on a local folder.
2. Inspect `tab_browser(app, tab1_key).freshness_input().presence` (or observe network `stat`/stamp traffic on Tab 1's mount while Tab 2 stays focused).
3. Observe Tab 1 has `Presence::Focused` and continues polling every 3 seconds instead of pausing while hidden.

## Expected vs Actual

- **Expected**: Matching `main` (`src/ui/window/composition/tabs.rs:197`) and `features/browser/directory-monitoring/network-checks.md`, only the active tab receives the window's `Presence` (`Focused`/`Visible`/`Hidden`); every unselected background tab receives `Presence::Hidden` until selected, at which point it transitions `Hidden -> Focused` (or `Visible`) and triggers the return freshness check.
- **Actual**: Every unselected parked tab receives `Presence::Focused` (when the window is focused) or `Presence::Visible` (when unfocused), polling network mounts continuously and missing the `Hidden -> Focused` return transition.

## Root Cause

- `crates/strata-app/src/shell/presence.rs:32-38`:
  ```rust
  pub(super) fn follow(app: &App) {
      let presence = of(&app.window);
      give(&app.browser, presence);
      app.window
          .tabs
          .for_each_parked(|browser, _| give(browser, presence));
  }
  ```
- Reference in `main`: `src/ui/window/composition/tabs.rs:197`, `src/ui/window/composition/tabs/tests.rs:790-832`.

## Proposed Fix

1. In `crates/strata-app/src/shell/presence.rs:35-37`, pass `Presence::Hidden` for every parked tab:
   ```rust
   app.window
       .tabs
       .for_each_parked(|browser, _| give(browser, Presence::Hidden));
   ```
2. Verify that tab creation and tab switching in `crates/strata-app/src/shell/tabs.rs` call `presence::follow(app)` so the newly active tab gets `of(&app.window)` and the newly parked tab immediately transitions to `Presence::Hidden`.
3. Update `crates/strata-app/src/shell/presence/tests.rs` to assert `[Focused, Hidden]`, `[Visible, Hidden]`, `[Hidden, Hidden]`, and verify that switching active tabs swaps which browser holds `Focused` vs `Hidden`.

## Resolution

Updated `shell::presence::follow` to give the active tab's browser the window's `Presence` (`Focused`/`Visible`/`Hidden`) and every parked tab `Presence::Hidden`. New tabs in `shell::tabs::open` attach with `Presence::Hidden`, and `shell::tabs::show` calls `presence::follow` after `catch_up` so outgoing tabs immediately transition to `Presence::Hidden` and incoming tabs transition from `Hidden` to the window's current `Presence` (firing `Hidden -> Focused` return freshness checks when focused). Added behavioral regression tests in `crates/strata-app/src/shell/presence/tests.rs`.
