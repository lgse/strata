---
id: APP-27
title: "Portal file chooser allows Ctrl+Shift+wheel thumbnail zooming and Ctrl+wheel text-size zooming"
status: fixed
severity: P2
area: app
source_pass: pass1
category: "Rune Bug"
feature_nodes: [app/window/key-dispatch]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# APP-27: Portal file chooser allows Ctrl+Shift+wheel thumbnail zooming and Ctrl+wheel text-size zooming

## Summary

Inside the XDG Desktop Portal file chooser on `strata-next`, `Ctrl+Shift+wheel` still steps Icons-view thumbnail sizes and `Ctrl+wheel` still zooms UI text size because `appearance/wheel.rs::claims` never checks `app.browser.is_chooser_mode()`. In `main` (`lgse/strata#1721`), the portal file chooser installs no wheel zoom controller at all.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `crates/strata-app/src/host/chooser_window.rs:31` renders the chooser window via `shell::view`.
  - `crates/strata-app/src/shell/chrome.rs:471` attaches `.on_wheel(crate::appearance::wheel::heard)` unconditionally to the root.
  - `crates/strata-app/src/appearance/wheel.rs:32-41` (`claims`) inspects only `e.mods` and `shell::shown_view(app)` without checking `app.browser.is_chooser_mode()`.

## Reproduction Steps

1. Open a portal file chooser window (`strata --portal` or in-process chooser).
2. Switch to Icons view and scroll with `Ctrl+Shift+wheel`.
3. Scroll anywhere in the chooser with `Ctrl+wheel`.
4. Observe that thumbnail tile size and global UI text size mutate inside the chooser window.

## Expected vs Actual

- **Expected** (`main` `src/ui/window/keyboard/wheel_zoom.rs`, `lgse/strata#1721`): Neither `Ctrl+Shift+wheel` nor `Ctrl+wheel` zooms thumbnails or text inside the portal file chooser.
- **Actual**: Both `Ctrl+Shift+wheel` and `Ctrl+wheel` are claimed by `appearance::wheel::heard` and modify `Sizes::Tiles` / `Sizes::Text` in chooser mode.

## Root Cause

- `crates/strata-app/src/appearance/wheel.rs:32-41` (`claims`) omits an early return when `app.browser.is_chooser_mode()` is `true`.

## Proposed Fix

- At the start of `claims(app: &App, e: &WheelEvent)` in `crates/strata-app/src/appearance/wheel.rs:32`, add:
  ```rust
  if app.browser.is_chooser_mode() {
      return None;
  }
  ```
- Add a chooser-mode regression test in `crates/strata-app/src/appearance/tests/wheel.rs` asserting both `Ctrl+wheel` and `Ctrl+Shift+wheel` return `false` and leave text size and icon size unchanged.

## Resolution

- Returned `None` early in `crates/strata-app/src/appearance/wheel.rs::claims` when `app.browser.is_chooser_mode()` is `true`, leaving wheel events unclaimed without mutating text or thumbnail sizes.
- Added `IconsGrid::wheel_zoom(bool)` in `crates/strata-components/src/icons_grid/mod.rs` and passed `.wheel_zoom(!app.browser.is_chooser_mode())` in `crates/strata-app/src/icons/view.rs` so the grid's own `Ctrl+Shift+wheel` tile-zoom handler is also disabled in chooser mode.
- Added behavioral regression tests in `crates/strata-app/src/appearance/tests/wheel.rs` (Icons, Columns, and List chooser modes) and `crates/strata-components/src/icons_grid/tests/runtime.rs`.
