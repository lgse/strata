---
id: QA2-APP-01
title: "Opening F1, Search (Ctrl+K), or Folder Jump (Ctrl+Shift+K) from Location Bar and pressing Escape drops all focus"
status: fixed
severity: P1
area: app
source_pass: pass2
category: "Rune Bug"
feature_nodes: [app/shortcut-reference, app/dialogs, app/window/key-dispatch, browser/search, browser/navigation/location-bar]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: ["QA2-BRW-NAV-03"]
---

# QA2-APP-01: Opening F1, Search (Ctrl+K), or Folder Jump (Ctrl+Shift+K) from Location Bar and pressing Escape drops all focus

## Summary

Opening the F1 Shortcut Reference, Search Palette (`Ctrl+K`), or Folder Jump (`Ctrl+Shift+K`) while the Location bar (`Ctrl+L`) is focused and then dismissing with `Escape` leaves zero widget focused in the entire window (`focus: None`). Immediately pressing `Down` or `Return` does nothing, breaking keyboard navigation until the user manually Tabs back from the top-left of the header.

*(Consolidates `QA2-BRW-NAV-03`.)*

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live on `ver-app` against repinned Rune `81d3d067` (confirmed Rune `r520` `TextInput` focus changes did NOT resolve this):
    - `Ctrl+L` → `F1` → `Escape` → `query: tree` starts directly at `window role="frame" name="strata-qa-fixture-jr2PhV — Strata" (0,0 1200x760)` with **no `focus:` line**.
    - `Ctrl+L` → `Ctrl+K` → `Escape` → `query: tree` likewise has **no `focus:` line**.
    - `Ctrl+L` → `Ctrl+Shift+K` → `Escape` → `query: tree` likewise has **no `focus:` line**.
  - Pressing `Down` or `Return` afterward does nothing (`focused = None`), and `Tab` restarts focus at `Toggle sidebar (Ctrl+B)`.

## Reproduction Steps

1. Run via `qa-drive.sh`:
   ```json
   {"select":{"entry":"todo.txt"}}
   {"key":"ctrl+l"}
   {"key":"F1"}
   {"key":"Escape"}
   {"query":"tree"}
   ```
2. Repeat substituting `{"key":"ctrl+k"}` and `{"key":"ctrl+shift+k"}` for `{"key":"F1"}`.
3. Observe the returned AccessKit tree has no `focus:` line, and subsequent `{"key":"Down"}` / `{"key":"Return"}` presses have no effect.

## Expected vs Actual

- **Expected** (`features/app/shortcut-reference.md`, `features/app/dialogs.md` `#1533`): Dismissing F1, `Ctrl+K`, or `Ctrl+Shift+K` restores focus to the opener if still mounted, or falls back to the active tab's file-list cursor row (`shell::view_focus(app)`) when the transient Location input unmounted — never leaving the window with zero focused widget.
- **Actual**: Opening the overlay blurs `location-entry`, causing `LocationBarState::tick` to close and unmount `location-entry`. On `Escape`, Rune tries to return focus to the now-unmounted `location-entry` key and falls back to `None`.

## Root Cause

- `crates/strata-components/src/location_bar/entry.rs:31-36` + `crates/strata-components/src/location_bar/state.rs:294-306`: when a modal opens and steals focus from `location-entry`, `on_focus_change(false)` schedules `tick`, which sees `!self.edit.focused && self.seen_focus && !self.held` and calls `self.close()`, unmounting `location-entry`.
- `crates/strata-app/src/palette/mod.rs:153-155` sets `.return_focus_on_open(return_to)` on `SearchPalette`, which is only applied when opening a search result, NOT on `Escape` dismissal.
- `crates/strata-app/src/shortcuts.rs:154-163` builds `ShortcutReference` without a fallback return-focus target when the modal's saved opener is no longer mounted.

## Proposed Fix

- On dismissal of `ShortcutReference` (`crates/strata-app/src/shortcuts.rs`) and `SearchPalette` (`crates/strata-app/src/palette/mod.rs` / `crates/strata-components/src/search_palette/`), if the saved opener key is no longer present (e.g., `location-entry` unmounted on blur), explicitly restore focus to `shell::view_focus(app)` (the active browser view) — or pass a fallback focus key to `DialogShell` that Rune/Strata uses whenever the modal's saved opener key is absent.
- Alternatively, also consider whether opening an overlay from the Location bar should keep `LocationBarState::hold(true)` or cleanly cancel editing and capture `shell::view_focus(app)` as the return-focus target before opening the modal.
- Add regression tests in `crates/strata-app/src/shortcuts/tests.rs` and `crates/strata-app/src/palette/` for `Ctrl+L` → `F1`/`Ctrl+K`/`Ctrl+Shift+K` → `Escape` asserting non-empty focus on the active file list.

## Resolution

- Ended active Location Bar editing cleanly and moved focus to `shell::view_focus(app)` before opening `SearchPalette` (`Ctrl+K`), `FolderJump` (`Ctrl+Shift+K`), or `ShortcutReference` (`F1`) in `crates/strata-app/src/palette/mod.rs` and `crates/strata-app/src/shortcuts.rs`, so Rune captures the active file view as the modal's return-focus target while preserving return-focus for persistent openers (sidebar, header buttons, listing).
- Added a post-commit close-focus fallback in both `Palette::poll` and `Shortcuts::poll` keyed on commit build generation so dismissing either overlay after any unmounted opener restores focus to `shell::view_focus(app)` instead of leaving `focus: None`.
- Added behavioral regression tests in `crates/strata-app/src/palette/tests.rs` and `crates/strata-app/src/shortcuts/tests.rs` covering `Ctrl+L` → `Ctrl+K`/`Ctrl+Shift+K`/`F1` → `Escape`, sidebar persistent-opener preservation, and unmounted-opener fallback.
