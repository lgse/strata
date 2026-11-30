---
id: SET-05
title: "Desktop animation preference (`enable-animations` / `reduced-motion`) is never read"
status: fixed
severity: P2
area: settings
source_pass: pass1
category: "Parity Gap"
feature_nodes: [settings/themes]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# SET-05: Desktop animation preference (`enable-animations` / `reduced-motion`) is never read

## Summary

In `main`, disabling desktop animations (`gtk-enable-animations = false` / `org.gnome.desktop.interface` `enable-animations`) turns off Strata's animations even when Strata's own `Reduce motion` switch is off. In `strata-next`, `window.animations_allowed` is initialized to `true` and only ever flipped to `false` by QA test hooks (`shell::disable_animations`), so desktop animation and portal reduced-motion settings are never read into `Look.animations`.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `crates/strata-app/src/shell.rs:105, 456-469`: `window.animations_allowed` is only mutated under `#[cfg(feature = "qa")]` / `#[cfg(any(test, feature = "qa"))]`.
  - `crates/strata-app/src/theme.rs:287-289`: `LookParams.animations` computes `ctx.animations_allowed && !saved.reduce_motion`, never consulting `Cx::system_reduced_motion()` or `rune::desktop_setting`. (Only `DialogShell` passes `.reduced_motion(frame.cx.is_reduced_motion())` at `settings_dialog/mod.rs:686`.)
  - Verified in Rune `81d3d067`: `Cx::system_reduced_motion(&self) -> bool` (`crates/rune/src/runtime/cx.rs:689`), `Cx::is_reduced_motion(&self) -> bool` (`cx.rs:793`), and `rune::desktop_setting("org.gnome.desktop.interface", "enable-animations", ...)` (`crates/rune/src/platform/desktop_settings.rs:63`) are already available in Rune.

## Reproduction Steps

1. Disable desktop animations while Strata's `Reduce motion` preference is `false`:
   ```bash
   gsettings set org.gnome.desktop.interface enable-animations false
   ```
2. Launch `strata-next` and trigger animated UI transitions (sidebar collapse, hover highlights, tab/preview transitions).
3. Observe that `Look.animations` remains `true` because `window.animations_allowed` is never updated from desktop settings.

## Expected vs Actual

- **Expected**: Strata reads and watches desktop `enable-animations` (`org.gnome.desktop.interface`) and XDG portal `reduced-motion` (`org.freedesktop.appearance`), disabling `Look.animations` live whenever the desktop disables animations or enables reduced motion even when Strata's `reduce_motion` is `false` (`main`: `src/ui/motion.rs`, `src/ui/theme/gtk_settings.rs`, `lgse/strata#458`, `lgse/strata#2116`).
- **Actual**: `window.animations_allowed` stays permanently `true` in production builds; `Look.animations` ignores desktop animation/reduced-motion settings.

## Root Cause

- `crates/strata-app/src/shell.rs:105, 456-469`: `window.animations_allowed` is never wired to desktop settings outside QA/test hooks.
- `crates/strata-app/src/theme.rs:287-289`: `ThemeEngine::build_look()` sets `animations: self.animations_override().unwrap_or(ctx.animations_allowed && !saved.reduce_motion)` without incorporating `Cx::system_reduced_motion()` or `org.gnome.desktop.interface` `enable-animations`.
- `main` reference: `src/ui/motion.rs`, `src/ui/theme/gtk_settings.rs`.

## Proposed Fix

1. Wire Rune's `Cx::system_reduced_motion()` and/or `rune::desktop_setting` subscriptions for `org.gnome.desktop.interface` `enable-animations` and `org.freedesktop.appearance` `reduced-motion` into `WindowState` (updating `window.animations_allowed` and triggering `shell::follow_look_tx` on live changes).
2. Keep QA overrides (`animations_override`) taking precedence when explicitly set in tests/QA.
3. Add unit tests verifying that toggling desktop `enable-animations = false` or `reduced-motion = 1` disables `Look.animations` live while `saved.reduce_motion == false`, and re-enables it when restored.

## Resolution

Wired both desktop animation and reduced-motion preferences into `Look.animations` at startup and live across browser and chooser windows:

- Extended `SystemAppearance` (`crates/strata-app/src/theme/system_appearance.rs`) to read and watch `org.gnome.desktop.interface` `enable-animations` on its existing `gio::Settings` handle without blocking or opening duplicate D-Bus subscriptions, propagating live changes to all registered windows via `shell::follow_look_tx` regardless of active theme mode.
- Added `system_reduced_motion` tracking on `shell::Window` and `LookContext`, syncing Rune `81d3d067`'s `Cx::system_reduced_motion()` (which already reads and watches XDG Settings portal `org.freedesktop.appearance` `reduced-motion` and `org.gnome.desktop.interface` `enable-animations`) inside `shell::view` via `sync_reduced_motion_from_cx` and rebuilding `Look` live via `shell::follow_look_tx`.
- Combined host motion gating (`animations_allowed`), desktop preferences (`!ctx.system_reduced_motion && self.system.animations_enabled()`), and Strata's `saved.reduce_motion` inside `ThemeEngine::build_look()` while preserving precedence for explicit QA/test `animations_override`.
- Added behavioral and offscreen multi-window tests in `crates/strata-app/src/theme/tests.rs` covering `enable-animations`, portal `reduced-motion`, `saved.reduce_motion`, chooser windows, and QA/test overrides.
