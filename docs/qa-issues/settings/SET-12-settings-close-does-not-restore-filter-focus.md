---
id: SET-12
title: "Closing Settings does not restore focus to a pane-filter field or filter result"
status: fixed
severity: P2
area: settings
source_pass: pass1
category: "Parity Gap"
feature_nodes: [settings/preferences]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# SET-12: Closing Settings does not restore focus to a pane-filter field or filter result

## Summary

When a user opens Settings (`Ctrl+,`) while a pane-filter input (`Ctrl+F`) or a filter result has keyboard focus, closing Settings (`Escape`) unconditionally moves focus back to the main file view (`list-box`) instead of returning focus to the filter input or filter result.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `qa-agent.sh ver-set`:
    ```text
    # Opened Ctrl+F, typed "read" (filter-1-field focused), pressed Ctrl+, then Escape:
    focus: list-box role="list" name="strata-qa-fixture-kQzO82"
      text-input#filter-1-field role="text" name="Filter this pane (Ctrl+F)" text="read" (229,80 260x16)
    ```
    Focus landed on `list-box` instead of returning to `text-input#filter-1-field`.
  - Verified in `crates/strata-app/src/settings_dialog/mod.rs:693-695` and `crates/strata-app/src/shell.rs:865-867`.

## Reproduction Steps

1. Launch Strata via `qa-drive.sh` or `qa-agent.sh`:
   ```json
   {"key":"ctrl+f"}
   {"type":"read"}
   {"key":"ctrl+comma"}
   {"wait":{"dialog":"Settings"}}
   {"key":"Escape"}
   {"query":"tree"}
   ```
2. Inspect the `focus:` line — focus is on the file-list `list-box` rather than `text-input#filter-1-field`.

## Expected vs Actual

- **Expected**: When Settings opens while a pane-filter field or filter result has focus, closing Settings returns focus to that filter field or filter result; otherwise it returns focus to the file-list cursor row (never the header gear button) (`main`: `src/ui/window/composition/settings.rs:183-195`, `lgse/strata#1430`, `lgse/strata#1533`).
- **Actual**: `settings_dialog::build()` always passes `shell::view_focus(app)` to `DialogShell::return_focus(...)`, discarding any prior pane-filter or filter-result focus.

## Root Cause

- `crates/strata-app/src/settings_dialog/mod.rs:693-695`: unconditionally calls:
  ```rust
  if let Some(view) = shell::view_focus(app) {
      shell = shell.return_focus(view);
  }
  ```
- `crates/strata-app/src/shell.rs:865-867`: `shell::view_focus(app)` always returns `shown_view(app).map(|view| view.focus)` (the main file view focus key) and never records whether a pane-filter input or filter result held focus before Settings opened.
- `main` reference: `src/ui/window/composition/settings.rs:183-195`.

## Proposed Fix

1. In `open_settings_tx()` (`crates/strata-app/src/settings_dialog/mod.rs`), inspect `tx.focused()` and store the return focus key on `SettingsDialog` when the currently focused element belongs to an active pane-filter input or filter result (ignoring header chrome such as the gear button).
2. In `settings_dialog::build()` (`mod.rs:693-695`), pass the captured filter focus key to `DialogShell::return_focus(...)` if that filter is still open on close, falling back to `shell::view_focus(app)` otherwise.
3. Add offscreen tests opening Settings via `Ctrl+,` from a focused filter input and a focused filter result, closing with `Escape`, and asserting focus returns to the filter control (and still returns to the file list when opened from the header gear button).

## Resolution

- Added `filter::shown_field_key` and `filter::focused_field_key` (`crates/strata-app/src/filter/mod.rs`) to identify a mounted, focused pane-filter field (`Ctrl+F`) across Columns, List, and Icons.
- Updated `SettingsDialog` (`crates/strata-app/src/settings_dialog/mod.rs`) to capture the focused pane-filter field key in `open_settings_tx()`, pass it to `DialogShell::return_focus(...)` in `build()` while that filter field remains mounted, and fall back to `shell::view_focus(app)` otherwise (matching `upstream/main`: filter results already share the view focus key, and Sidebar/Header chrome always returns focus to the file list).
- Kept `filter::blur::follow` (`crates/strata-app/src/filter/blur.rs`) from closing an open Columns filter while `SettingsDialog` is still mounted in Rune's last built tree awaiting its unmount commit (fixing Close-button and outside-click dismissal).
- Added offscreen regression coverage in `crates/strata-app/src/settings_dialog/tests/focus_return.rs` across Columns, List, and Icons covering filter fields, filter results, Escape/Close-button/backdrop-click dismissal, Sidebar/Header gear openers, and fallback when the filter unmounts while Settings is open.
