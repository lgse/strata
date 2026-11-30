---
id: INT-10X-12
title: "Header keyboard handling (tenxer_header) is missing and sidebar Shift+F10 context menu is swallowed in 10xer mode"
status: fixed
severity: P1
area: integration
source_pass: pass1
category: "Parity Gap"
feature_nodes: [integration/10xer-mode]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# INT-10X-12: Header keyboard handling (`tenxer_header`) is missing and sidebar `Shift+F10` context menu is swallowed in 10xer mode

## Summary

Two non-listing chrome focus areas diverge from `main` in 10xer mode: (1) window/pane header keyboard handling (`tenxer_header`) is missing, so pressing `h` or `j` while a header button has focus immediately focuses the file listing AND executes the listing navigation action (`h` navigates to the parent folder, `j` moves the cursor down) instead of only returning focus, and `Shift+<key>` / `Delete` are not swallowed; and (2) while focus is in the sidebar, `Shift+F10` (`CONTEXT_MENU`) is swallowed by the `SHIFT_MASK` guard in `tenxer_sidebar` instead of opening the sidebar context menu. (Live verification confirmed the dedicated `Menu` key does open the sidebar menu, while `Shift+F10` fails.)

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live QA (`ver-int-10x`, Columns view, `tenxer_mode = true`):
    - With `alpha_folder` focused, tabbing to `button#header-sidebar-toggle` (`Toggle sidebar (Ctrl+N)`) and pressing `{"key":"j"}` moved focus to `documents` (`app.focused: "documents"`) instead of merely returning focus to `alpha_folder`.
    - With `button#sidebar-place-home` (`Home`) focused in the sidebar, sending `{"key":"shift+F10"}` produced `menu: None` (swallowed). Sending `{"key":"Menu"}` opened `['Open in New Tab', 'Unpin', 'Customize…', 'Properties']`.
  - Source verified: `crates/strata-app/src/sidebar/header.rs:32-34` disables header arrow handling when `tenxer_mode` is true; `crates/strata-app/src/tenxer/keys.rs:136-171, 224-239` has no `tenxer_header` branch and swallows `held.contains(Modifiers::SHIFT_MASK)` at line `162` before checking `CONTEXT_MENU`.

## Reproduction Steps

1. Start `strata --qa` in 10xer mode (`--pref tenxer_mode=true --pref view_mode=columns`) with `alpha_folder` focused as the first row.
2. Focus the window header (`{"key":"Tab"}`, `{"key":"Tab"}` → `Toggle sidebar (Ctrl+N)`).
3. Press `{"key":"j"}` (or `{"key":"h"}`) and inspect `app.focused` and `app.directory`. Observe `j` steps the cursor down to `documents` (and `h` navigates up to the parent directory) instead of simply returning focus to `alpha_folder`.
4. Focus a sidebar place (`{"key":"Shift+Tab"}` → `Home`) and press `{"key":"shift+F10"}`. Observe `app.menu` remains `null`.

## Expected vs Actual

- **Expected**: Matching `main` (`src/ui/window/keyboard/tenxer.rs:164-227`):
  - When focus is in the window header or pane header controls under 10xer mode, `h`/`j` return focus to the file listing *without* executing a listing action, `Enter`/`Space` activate the focused control, and `Shift+<key>` (except `Shift+Tab`) and default `Delete` are swallowed.
  - When focus is in the sidebar under 10xer mode, both `Menu` and `Shift+F10` (`CONTEXT_MENU`) open the sidebar row's context menu and cancel any armed chord.
- **Actual**:
  - `h` and `j` from the header hit `routes_typing_to_listing` (`tenxer/keys.rs:225-232`), focusing the listing and immediately running `rows_keys` (`navigate-up` or stepping the cursor down), and `Shift+<key>`/`Delete` in the header are not swallowed.
  - `Shift+F10` in the sidebar is swallowed at `tenxer/keys.rs:162` (`if held.contains(Modifiers::SHIFT_MASK)`).

## Root Cause

- `crates/strata-app/src/sidebar/header.rs:32-34` gates header keys on `!shell::preferences(app).tenxer_mode`.
- `crates/strata-app/src/tenxer/keys.rs:136-152` (`chrome_or_escape`) checks `at.within("sidebar")` but has no `at.in_top_bar()` / pane-header `tenxer_header` branch. Unhandled printable keys in the header therefore fall through to `listing_or_unbound` (`lines 224-232`), where `routes_typing_to_listing` focuses `shell::view_focus(app)`, sets `in_view = true`, and immediately executes `listing_keys`.
- `crates/strata-app/src/tenxer/keys.rs:154-167` (`tenxer_sidebar`) never checks `press.is(CONTEXT_MENU)` before `if held.contains(Modifiers::SHIFT_MASK) { return Some(Outcome::Ran); }` (`line 162`), swallowing `Shift+F10` before the sidebar's own context-menu handler can run.
- Reference `main`: `src/ui/window/keyboard/tenxer.rs:164-227`.

## Proposed Fix

- Add `tenxer_header` inside `crates/strata-app/src/tenxer/keys.rs::chrome_or_escape` for `at.in_top_bar()` (and pane-header buttons):
  - Yield on `Ctrl`/`Alt`/`Super` shortcuts (`return None`).
  - Swallow `SHIFT_MASK` except `FOCUS_PREVIOUS` (`Shift+Tab`).
  - On `LEFT.alternates()` (`h`) or `DOWN.alternates()` (`j`), focus `shell::view_focus(app)` and return `Some(Outcome::Ran)` without running `listing_keys`.
  - Yield `ENTER` / `SPACE` (`Some(Outcome::Declined)`) so the focused header button activates, and swallow `MOVE_TO_TRASH.in_map(Map::Default)`.
- In `tenxer_sidebar` (`tenxer/keys.rs:154-167`), check `if press.is(CONTEXT_MENU)` *before* the `SHIFT_MASK` swallow (either returning `Some(Outcome::Declined)` so the sidebar row's context-menu handler runs, or invoking the sidebar context menu directly and cancelling any chord).
- Add offscreen tests covering `h`/`j`/`Shift+A`/`Delete` from top-bar buttons and `Shift+F10`/`Menu` in the sidebar under 10xer mode.

## Resolution

- Added `tenxer_header` handling in `crates/strata-app/src/tenxer/keys.rs` for top-bar, location bar, tab strip, and non-listing pane controls (`in_tenxer_header`): yields on `Ctrl`/`Alt`/`Super` shortcuts and `Shift+Tab` (`FOCUS_PREVIOUS`), swallows other `Shift`-held keys and default `Delete` (`MOVE_TO_TRASH`), returns focus to `shell::view_focus(app)` on `h`/`j` (`LEFT`/`DOWN` alternates) without executing listing commands, and yields `Enter`/`Space` (`Outcome::Left`) so the focused control activates.
- Added `sidebar::open_focused_context_menu` (`crates/strata-app/src/sidebar/menu.rs`) and handled `CONTEXT_MENU` in `tenxer_sidebar` (and when a chord is armed while focus is in the sidebar) before modifier guards, so `Shift+F10`, `Menu`, and remapped `[keymap.tenxer] context_menu` bindings open the focused sidebar row's context menu and cancel any armed chord. Also allowed `Shift+Tab` (`FOCUS_PREVIOUS`) in `tenxer_sidebar` and swallowed unbound default `menu_chord` presses when `context_menu` is remapped.
- Added offscreen behavioral tests in `crates/strata-app/src/tenxer/keys/tests.rs` covering top-bar, location bar, tab strip, and sidebar context menu behavior in 10xer mode.
