---
id: SET-01
title: "Desktop text scaling (`text-scaling-factor`) is unwired in `strata-app`"
status: fixed
severity: P1
area: settings
source_pass: pass1
category: "Parity Gap"
feature_nodes: [settings/themes/portal-text-scaling, browser/view-modes/text-size, settings/preferences]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: [BRW-VIEW-23]
---

# SET-01: Desktop text scaling (`text-scaling-factor`) is unwired in `strata-app`

## Summary

`strata-app` never reads the desktop `text-scaling-factor` preference and always leaves `LookParams.text_scale` at `1.0`, so every Rune window (normal browser, D-Bus FileManager1 activation, and `--portal` chooser) ignores system text scaling (e.g., `1.25×` on GNOME/KDE/Wayland). `ResponsiveLayout::from_dimensions` likewise scales Settings breakpoints only by Strata's own `text_size`, ignoring desktop text scaling.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source` — **UNBLOCKED by Rune `81d3d067` repin**
- **Evidence**:
  - **Newly available Rune API (`81d3d067`, PR `#2575` / `#2522`)**: Rune now ships `Cx::system_text_scale(&self) -> f32` (`crates/rune/src/runtime/cx.rs:699`), backed by Linux XDG Settings portal `org.gnome.desktop.interface` `text-scaling-factor` + off-UI-thread fallback (`crates/rune/src/platform/portal_appearance.rs:255-326`, `crates/rune/src/platform/text_scale.rs:4-321`), automatically re-running the view and memos on live changes (and overridable in headless captures via `RUNE_TEXT_SCALE=<factor>`). Rune also exposes `rune::desktop_setting("org.gnome.desktop.interface", "text-scaling-factor", ...)` (`crates/rune/src/platform/desktop_settings.rs:63-85`).
  - **Still unwired in `strata-app`**: `ThemeEngine::build_look()` (`crates/strata-app/src/theme.rs:280-292`) constructs `LookParams { ..LookParams::default() }` without passing `text_scale`, leaving it hardcoded at `1.0`. `ResponsiveLayout::from_dimensions()` (`crates/strata-app/src/settings_dialog/responsive.rs:43-62`) computes `scale` solely from `text_size.root_font_px() / TextSize::DEFAULT.root_font_px()`.

## Reproduction Steps

1. Set desktop text scaling to `1.25`:
   ```bash
   gsettings set org.gnome.desktop.interface text-scaling-factor 1.25
   ```
2. Launch `strata` (normal browser window, D-Bus FileManager1 activation, or `--portal` chooser) and open Settings (`Ctrl+,`).
3. Alternatively, inspect `crates/strata-app/src/theme.rs:280-292` and `crates/strata-app/src/settings_dialog/responsive.rs:52-54` — `LookParams.text_scale` is never set and `Cx::system_text_scale()` is never read.

## Expected vs Actual

- **Expected**: Every Strata window reads desktop `text-scaling-factor` (via Rune's `Cx::system_text_scale()` or XDG Settings portal / GSettings fallback, rejecting `<= 0.0`, NaN, or infinite values), threads it into `LookParams.text_scale` and `ResponsiveLayout`, and updates typography live when the desktop factor changes (`main`: `src/ui/theme/portal_text_scale.rs`, `src/ui/preferences/desktop_scale.rs`).
- **Actual**: `LookParams.text_scale` stays `1.0` permanently, and `ResponsiveLayout` ignores desktop text scaling.

## Root Cause

- `crates/strata-app/src/theme.rs:105-110` (`LookContext`) has no `text_scale: f32` field.
- `crates/strata-app/src/theme.rs:280-292` (`ThemeEngine::build_look`) omits `text_scale` from `LookParams`, defaulting to `1.0` via `..LookParams::default()` even though `strata-kit` already applies `params.text_scale` in `typography::root_px(params.text_size, params.text_scale)`.
- `crates/strata-app/src/settings_dialog/responsive.rs:36-62` (`ResponsiveLayout::for_app` and `from_dimensions`) divides `dialog_width` only by `text_size.root_font_px() / TextSize::DEFAULT.root_font_px()`, ignoring `text_scale`.
- `main` reference: `src/ui/theme/portal_text_scale.rs:1-140`, `src/ui/preferences/desktop_scale.rs:1-60`.
- Rune `81d3d067` API: `crates/rune/src/runtime/cx.rs:690-699` (`Cx::system_text_scale(&self) -> f32`).

## Proposed Fix

1. Wire Rune `81d3d067`'s built-in `Cx::system_text_scale()` (validated with `scale.is_finite() && scale > 0.0`, fallback `1.0`) — or subscribe once via `rune::desktop_setting("org.gnome.desktop.interface", "text-scaling-factor", ...)` so non-view rebuilds (`follow_look_tx`) also react immediately.
2. Add `text_scale: f32` to `LookContext` (`crates/strata-app/src/theme.rs:105-110`) and store the active factor on `App` / `WindowState`, passing it into `LookParams.text_scale` in `ThemeEngine::build_look()`.
3. Multiply `ResponsiveLayout`'s scale factor (`crates/strata-app/src/settings_dialog/responsive.rs:52-54`) by `text_scale` so Settings compact breakpoints respond accurately when desktop scaling is increased.
4. Add unit tests for valid/invalid factors (`0.0`, `-1.0`, `NaN`, `1.25`, `1.5`), live updates across normal/D-Bus/`--portal` windows, and a headless `--rune` verification using `RUNE_TEXT_SCALE=1.25`.

## Resolution

Wired Rune `81d3d067`'s `Cx::system_text_scale()` into `strata-app`:

- Added `sanitize_text_scale` (`scale.is_finite() && scale > 0.0`, fallback `1.0`), `parse_text_scale_preset` / `initial_text_scale` (honoring `RUNE_TEXT_SCALE` from frame 0), and `LookContext::text_scale` in `crates/strata-app/src/theme.rs`, passing the sanitized factor into `LookParams::text_scale` in `ThemeEngine::build_look()`.
- Stored the active `text_scale` on `shell::Window`, synced live changes from `Cx::system_text_scale()` inside `shell::view` via `sync_text_scale_from_cx` (waking every registered browser, D-Bus, floating chooser, and `--portal` chooser window to rebuild `Look` via `follow_look_tx`), and exposed `shell::text_scale(app)`.
- Updated `ResponsiveLayout::for_app` and `ResponsiveLayout::from_dimensions` (`crates/strata-app/src/settings_dialog/responsive.rs`) to scale Settings dialog breakpoints using `strata_kit::typography::root_px` / `factor` with `text_scale`.
- Added behavioral and offscreen hosted tests in `crates/strata-app/src/theme/tests.rs` and `crates/strata-app/src/settings_dialog/responsive/tests.rs`.
