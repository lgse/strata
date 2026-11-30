---
id: APP-13
title: "Header Minimize, Maximize, and Close buttons ignore Return/Enter when keyboard-focused"
status: fixed
severity: P2
area: app
source_pass: pass1
category: "Rune Bug"
feature_nodes: [app/window, app/accessibility]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: ["anomalyco/rune#2850"]
consolidated_ids: []
---

# APP-13: Header Minimize, Maximize, and Close buttons ignore Return/Enter when keyboard-focused

## Summary

Keyboard users who Tab-focus the header **Minimize**, **Maximize**, or **Close** window buttons and press `Enter`/`Return` get no response. Unlike all other Strata buttons, `Header::window_buttons` omits `.press_on_return()` and explicitly exempts those three keys in `buttons/tests/guard.rs`.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live on `ver-app` (`XDG_CURRENT_DESKTOP=GNOME`, Rune `81d3d067`): focusing `button#header-maximize` via `ctrl+shift+b` → `shift+Tab` ×2 (`focus: button role="button" name="Maximize window"`) and pressing `Return` produces no action; `button#header-maximize` stays focused and unchanged (`name="Maximize window"`).
  - Source verified in `crates/strata-components/src/header/bar.rs:68-73` (no `.press_on_return()`) and `crates/strata-app/src/buttons/tests/guard.rs:22` (`const EXCEPTIONS: [&str; 3] = ["header-minimize", "header-maximize", "header-close"]`).
  - Related upstream ergonomics gap tracked in `anomalyco/rune#2850` (window-wide `Cx::press_on_return()` for internal `rune-kit` buttons), though Strata can fix these three header buttons immediately via `.press_on_return()`.

## Reproduction Steps

1. Launch Strata under a desktop showing window buttons (e.g., `XDG_CURRENT_DESKTOP=GNOME`) via `qa-drive.sh`:
   ```json
   {"key":"ctrl+shift+b"}
   {"key":"shift+Tab"}
   {"key":"shift+Tab"}
   {"query":"tree"}
   {"key":"Return"}
   {"query":"tree"}
   ```
2. Observe focus is on `button#header-maximize` (`name="Maximize window"`).
3. After pressing `Return`, observe the window does not maximize (whereas `Space` activates it).

## Expected vs Actual

- **Expected** (`main` `src/ui/window/composition/layout.rs`): Focused header Minimize, Maximize, and Close buttons activate on both `Space` and `Return`/`Enter`, matching every other button in Strata.
- **Actual**: Pressing `Return`/`Enter` on `header-minimize`, `header-maximize`, or `header-close` is ignored.

## Root Cause

- `crates/strata-components/src/header/bar.rs:68-73`: `Header::window_buttons` builds `header-minimize`, `header-maximize`, and `header-close` via `action(look, icon, label).on_press_tx(...).build(&accent_kit).key(...)` without chaining `.press_on_return()`.
- `crates/strata-app/src/buttons/tests/guard.rs:22`: explicitly exempts `"header-minimize"`, `"header-maximize"`, and `"header-close"` from the app-wide `press_on_return` guard test.
- Upstream `anomalyco/rune#2850` tracks a window-wide `Cx::press_on_return()` option (also covering internal `rune-kit` dialog/popover close buttons).

## Proposed Fix

- Chain `.press_on_return()` on the button built in `crates/strata-components/src/header/bar.rs:68-73`.
- Remove `"header-minimize"`, `"header-maximize"`, and `"header-close"` from `EXCEPTIONS` in `crates/strata-app/src/buttons/tests/guard.rs:22`.
- Add a unit test verifying `Return` invokes `Minimize`, `Maximize`, and `Close` callbacks when each header window button is focused.

## Resolution

- Chained `.press_on_return()` on the window buttons built in `Header::window_buttons` (`crates/strata-components/src/header/bar.rs`) so keyboard-focused Minimize, Maximize, and Close buttons activate on `Return`/`Enter`.
- Removed the now-empty `EXCEPTIONS` list in `crates/strata-app/src/buttons/tests/guard.rs` and moved `"header-close"`, `"header-maximize"`, and `"header-minimize"` into `IN_THEIR_COMPONENT` alongside the other component-owned buttons that handle `Return` directly.
- Added `header::tests::bar::return_activates_focused_window_buttons` in `crates/strata-components/src/header/tests.rs` verifying `Return` invokes `WindowAction::Minimize`, `WindowAction::ToggleMaximize`, and `WindowAction::Close` when each button is focused.
- Note: `anomalyco/rune#2850` remains an upstream ergonomics enhancement for internal `rune-kit` buttons.
