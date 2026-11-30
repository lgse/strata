---
id: QA2-APP-03
title: "Closing Settings unconditionally steals focus to the file list instead of returning to its opener"
status: wontfix
severity: P2
area: app
source_pass: pass2
category: "Rune Bug"
feature_nodes: [app/dialogs, app/window, settings/preferences]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-APP-03: Closing Settings unconditionally steals focus to the file list instead of returning to its opener

## Summary

Opening Settings (`Ctrl+,` or activating the header **Settings** button) from the Sidebar or Header and then closing Settings with `Escape` always forces focus onto the active file list instead of returning focus to the opener widget. This breaks keyboard focus restoration parity (`features/app/dialogs.md` `#1331`, `#1533`) and broadens Pass 1 `SET-12`.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live on `ver-app` (Rune `81d3d067`):
    ```text
    before Settings: focus: button role="button" name="Home"
    after Settings Escape: focus: list-box-option role="list item" name="sole_dir"
    ```
  - Same behavior when focusing `button#header-settings`, opening Settings with `Return`, and closing with `Escape`: focus lands on the file list instead of `button#header-settings`.
  - Source verified in `crates/strata-app/src/settings_dialog/mod.rs:693-695`.

## Reproduction Steps

1. Run via `qa-drive.sh`:
   ```json
   {"key":"ctrl+shift+b"}
   {"query":"tree"}
   {"key":"ctrl+comma"}
   {"key":"Escape"}
   {"query":"tree"}
   ```
2. Observe focus before Settings is `button role="button" name="Home"`, and after pressing `Escape` focus is stolen to `list-box-option` in the file list.
3. Repeat by focusing `button#header-settings` via `Shift+Tab`, pressing `Return`, and pressing `Escape`; observe focus again jumps to the file list instead of `Settings`.

## Expected vs Actual

- **Expected** (`features/app/dialogs.md` `#1331`, `#1533`): Closing Settings returns focus to whichever control held focus before Settings opened (Sidebar `Home`, Header `Settings`, etc.) when still mounted — matching F1 Shortcut Reference and `Ctrl+K` — and only falls back to `shell::view_focus(app)` if the opener is gone.
- **Actual**: Settings unconditionally overwrites Rune's saved opener focus with `shell::view_focus(app)`, stealing focus to the file list every time.

## Root Cause

- `crates/strata-app/src/settings_dialog/mod.rs:693-695`:
  ```rust
  if let Some(view) = shell::view_focus(app) {
      shell = shell.return_focus(view);
  }
  ```
  Calling `.return_focus(view)` unconditionally overrides Rune's automatic modal focus-return to the opener control.

## Proposed Fix

- Remove the unconditional `shell.return_focus(view)` override in `crates/strata-app/src/settings_dialog/mod.rs:693-695` so Rune restores focus to the real opener control when still mounted, falling back to `shell::view_focus(app)` only if the opener was unmounted (e.g., if Settings was opened while a transient input such as the Location bar was focused, or if a preference toggled during Settings unmounted the opener).
- Add unit tests in `crates/strata-app/src/settings_dialog/` asserting closing Settings restores focus to Sidebar `Home` and Header `Settings` when opened from those controls, and falls back to the file list when the opener disappears.

## Resolution

- Closed as `wontfix` (not a parity bug): `upstream/main` intentionally returns focus to the file list cursor when Settings closes—never to Sidebar chrome or the Header **Settings** gear button (whether activated by pointer or keyboard).
- Ground truth on `upstream/main` (`lgse/strata#1430`, `lgse/strata#1533`):
  - `src/ui/window/composition/settings.rs:183-195`: *"Closing Settings returns focus to the file list, not to the gear or other chrome that opened it; only a focused filter session gets its field or results back."*
  - `docs/keyboard-navigation.md` ("Closing dialogs and overlays"): *"Closing Settings always returns focus to the file list cursor, even when Settings was opened with the gear button. The one exception is a filter field or filter result that had focus when Settings opened, for example with **Ctrl+,**: it gets focus back."*
  - `src/ui/window/tests/keyboard_dispatch/overlay_focus.rs` (`closing_settings_returns_focus_to_the_file_list_cursor`) explicitly asserts that opening Settings from the focused header gear button returns focus to the file list cursor.
- The one intentional exception—restoring focus to a focused pane-filter field or filter result—is fixed and covered in `SET-12` (`crates/strata-app/src/settings_dialog/tests/focus_return.rs`), which also pins the Sidebar and Header gear return-to-file-list behavior.
