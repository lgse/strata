---
id: INT-DSK-15
title: "Saved `sidebar_compact = true` (or `sidebar_expanded = false`) leaks into the file chooser's initial sidebar state"
status: fixed
severity: P2
area: integration
source_pass: pass1
category: "Rune Bug"
feature_nodes: [integration/portal-file-chooser]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# INT-DSK-15: Saved `sidebar_compact = true` (or `sidebar_expanded = false`) leaks into the file chooser's initial sidebar state

## Summary

Opening a file chooser when the user has saved `sidebar_compact = true` (icon rail) or `sidebar_expanded = false` (hidden sidebar) in browser `settings.toml` initializes the chooser's sidebar in that saved compact/hidden state instead of starting in the full sidebar state. Chooser sidebar state is supposed to be independent of browser windows and always start full on wide choosers.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Verified in `crates/strata-app/src/sidebar.rs:277-284`: `sidebar::start(app)` unconditionally calls `state.width.choose(saved_step(saved.sidebar_expanded, saved.sidebar_compact))` without checking `app.browser.is_chooser_mode()` (even though live sync at line `237` and save at `sidebar/width.rs:34, 50` do guard on `!app.browser.is_chooser_mode()`).
  - Reproduced live in QA session `ver-int-dsk` on Rune `81d3d067`: pressed `Ctrl+B` in the browser (writing `sidebar_compact = true` to `settings.toml`), then opened **Move to…** floating chooser on `todo.txt`. Querying the `Move to` chooser window returned `present(button "Home") == true` and `present(button "PINNED") == false`, confirming the chooser started on the compact rail rather than `Step::Full`.

## Reproduction Steps

1. Start Strata (`ver-int-dsk start --bus`).
2. Press `Ctrl+B` so the browser sidebar collapses to the compact rail (`sidebar_compact = true` in `$XDG_CONFIG_HOME/strata/settings.toml`), or collapse again to hidden (`sidebar_expanded = false`).
3. Select a file (e.g., `todo.txt`), open its context menu (`Shift+F10`), and click **Move to…** (or trigger any portal file chooser).
4. Inspect the chooser window's sidebar (`{"holds":{"some_window":{"title":"Move to","holds":{"present":{"role":"button","name":"PINNED"}}}}}`).
5. Observe that the chooser opens with the sidebar in compact rail (or hidden) mode instead of full expanded mode.

## Expected vs Actual

- **Expected**: Per `features/integration/portal-file-chooser/index.md` (`lgse/strata#1606`) and `main` (`src/ui/chooser/layout.rs:288-290, 861-899`), chooser sidebar steps apply to that dialog only and are not saved, and a saved `sidebar_compact = true` or `sidebar_expanded = false` does **not** start a chooser on the rail or hidden.
- **Actual**: `sidebar::start(app)` (`crates/strata-app/src/sidebar.rs:280-282`) reads `saved_step(saved.sidebar_expanded, saved.sidebar_compact)` unconditionally, leaking the browser's saved sidebar step into every chooser window on startup.

## Root Cause

- `crates/strata-app/src/sidebar.rs:277-284`:
  ```rust
  fn start(app: &mut App) {
      let saved = shell::preferences(app);
      let mut state = SidebarState::new(&app.look);
      state
          .width
          .choose(saved_step(saved.sidebar_expanded, saved.sidebar_compact));
  ```
  Unlike `crates/strata-app/src/sidebar.rs:237` (`let sync_width = !app.browser.is_chooser_mode() && ...`), `start()` never checks `app.browser.is_chooser_mode()`.
- `main` reference: `src/ui/chooser/layout.rs:288-290, 861-899`.

## Proposed Fix

- In `crates/strata-app/src/sidebar.rs:280-282`, initialize `state.width.choose(...)` with `Step::Full` whenever `app.browser.is_chooser_mode()` is `true`:
  ```rust
  let initial_step = if app.browser.is_chooser_mode() {
      Step::Full
  } else {
      saved_step(saved.sidebar_expanded, saved.sidebar_compact)
  };
  state.width.choose(initial_step);
  ```
- Add a unit test in `crates/strata-app/src/chooser/tests.rs` (or `sidebar/tests.rs`) with `sidebar_compact = true` and separately `sidebar_expanded = false` in saved settings, opening a wide chooser and asserting `app.sidebar.state.width.shown() == Step::Full`.

## Resolution

- Added `initial_step(app)` in `crates/strata-app/src/sidebar.rs` so chooser windows (`app.browser.is_chooser_mode()`) always initialize their sidebar width step to `Step::Full` instead of reading the browser's saved `sidebar_expanded` / `sidebar_compact` preferences.
- Updated `crates/strata-app/src/sidebar/width.rs::shown` to use `initial_step(app)` before the sidebar's first poll so the chooser's header toggle tooltip and checked state also reflect `Step::Full` immediately.
- Added offscreen regression tests in `crates/strata-app/src/chooser/tests/sidebar.rs` covering saved compact-rail and hidden browser states, verifying wide choosers start in `Step::Full`, `Ctrl+B` steps only the chooser without overwriting saved browser settings, and normal browser windows still restore their saved step.
