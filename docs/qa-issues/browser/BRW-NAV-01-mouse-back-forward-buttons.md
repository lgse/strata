---
id: BRW-NAV-01
title: "Mouse buttons 8 and 9 (Back / Forward) are not implemented"
status: fixed
severity: P1
area: browser
source_pass: pass1
category: "Parity Gap"
feature_nodes: [browser/navigation]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# BRW-NAV-01: Mouse buttons 8 and 9 (Back / Forward) are not implemented

## Summary

Hardware mouse Back (button 8) and Forward (button 9) clicks perform no navigation anywhere in `strata-next`. Unlike `main`, which binds buttons 8 and 9 across the header, breadcrumbs, sidebar, file view, and preview while ignoring them over modals, `strata-app` installs no `.on_button` handler for `PointerButton::Back` or `PointerButton::Forward`.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Searching `crates/strata-app/src/` for `PointerButton::Back`, `PointerButton::Forward`, `.on_button`, and `mouse_history` returns zero matches. `crates/strata-app/src/shell/chrome.rs:467-484` attaches `.on_key`, `.on_layout`, `.on_wheel`, and `.on_window_focus` to the window root but no `.on_button` handler. Rune already supports `.on_button` with `PointerButton::Back` / `PointerButton::Forward` (demonstrated in `crates/strata-gallery/src/scenes/c24.rs:577-585`).

## Reproduction Steps

1. Launch Strata (`strata-next` @ `8c235cb5c`, Rune `81d3d067`) with a mouse that sends X11/Wayland buttons 8 (Back) and 9 (Forward).
2. Navigate into a subfolder so `can_go_back()` is true.
3. Hover over the file listing, sidebar, header, breadcrumbs, or preview drawer and press mouse button 8 (Back).
4. Navigate back via `Alt+Left`, then press mouse button 9 (Forward).

## Expected vs Actual

- **Expected**: Mouse button 8 navigates Back when `can_go_back()` is true and no modal overlay is open; mouse button 9 navigates Forward when `can_go_forward()` is true and no modal overlay is open. Both are inert over modal overlays or at history bounds.
- **Actual**: Both mouse buttons 8 and 9 are ignored everywhere in the window.

## Root Cause

- `strata-next`: `crates/strata-app/src/shell/chrome.rs:467-484` builds the top-level `rune_kit::root(window, layer)` without an `.on_button(...)` handler, and no other module in `crates/strata-app/src/` handles `PointerButton::Back` or `PointerButton::Forward`.
- `main` reference: `src/ui/window/composition/input.rs:11-28` (`install_mouse_history`) attaches a bubble-phase `gtk::GestureClick` on the window root handling buttons 8 and 9.

## Proposed Fix

1. Attach `.on_button(...)` to the window root (or content root beneath modal overlays) in `crates/strata-app/src/shell/chrome.rs:467-484`.
2. When `!shell::modal_open(app)`:
   - On `PointerButton::Back`: if `app.browser.can_go_back()`, call `app.browser.back()` and `shell::settle(app, tx)`.
   - On `PointerButton::Forward`: if `app.browser.can_go_forward()`, call `app.browser.forward()` and `shell::settle(app, tx)`.
3. Preserve the invariant that presses while any modal dialog, menu, or popover is open do not navigate underneath the modal.
4. Add an offscreen test sending `PointerButton::Back` and `PointerButton::Forward` over the sidebar, header, file listing, and while a modal dialog is open.

## Resolution

Attached `.on_button(mouse_history)` to the window root in `crates/strata-app/src/shell/chrome.rs` to route `PointerButton::Back` and `PointerButton::Forward` through the `"history-back"` and `"history-forward"` commands when history is available and no modal, popover, menu, inline edit, location bar edit, or prompt holds input. Added offscreen regression tests in `crates/strata-app/src/shell/chrome/tests.rs` covering Columns, List, and Icons across window regions, history bounds, and overlay/edit blocking.
