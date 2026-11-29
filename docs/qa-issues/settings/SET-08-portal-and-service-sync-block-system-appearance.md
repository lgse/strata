---
id: SET-08
title: "Portal FileChooser and D-Bus service synchronously block up to 500 ms on `org.freedesktop.portal.Settings` when `mode = \"system\"`"
status: open
severity: P1
area: settings
source_pass: pass1
category: "Rune Bug"
feature_nodes: [settings/themes/follow-system]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# SET-08: Portal FileChooser and D-Bus service synchronously block up to 500 ms on `org.freedesktop.portal.Settings` when `mode = "system"`

## Summary

When `mode = "system"` is saved in `settings.toml`, `Saved::system_appearance()` unconditionally derives `StartupMode::WaitForInitial`, causing both the `--portal` FileChooser backend and `--gapplication-service` D-Bus service launches to block the UI thread synchronously for up to 500 ms (`PORTAL_STARTUP_BUDGET`) waiting for `org.freedesktop.portal.Settings`. In `main`, service and FileChooser processes always use non-blocking async startup to avoid D-Bus activation stalls (`lgse/strata#2113`).

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `crates/strata-app/src/settings.rs:199-211`: `Saved::system_appearance()` calls `SystemAppearanceStartup::from_saved_mode(&self.preferences.mode)` with no chooser/service parameter, unconditionally returning `StartupMode::WaitForInitial` when `mode == "system"`.
  - `crates/strata-app/src/theme/system_appearance.rs:439-469`: `StartupMode::WaitForInitial` runs `connect_portal_sync()`, which performs `gio::bus_get_sync` and `read_portal_color_scheme_sync(connection, PORTAL_STARTUP_BUDGET)` (up to 500 ms synchronously on the UI thread).
  - `crates/strata-app/src/host/portal.rs:330-334` (`App::new_chooser`) and `crates/strata-app/src/launch.rs:201-231` (`open(..., service: true)`) never pass an `AsyncOnly` flag to `ThemeEngine::load()` / `Saved::system_appearance()`.

## Reproduction Steps

1. Set `mode = "system"` in `$XDG_CONFIG_HOME/strata/settings.toml`.
2. Start a session bus where `org.freedesktop.portal.Desktop` stalls or does not reply promptly.
3. Launch `strata --portal` and trigger an `OpenFile` request, or launch `strata --gapplication-service` and trigger D-Bus activation.
4. Observe `connect_portal_sync` blocking the main thread for up to `PORTAL_STARTUP_BUDGET` (500 ms) before opening the chooser/service window (note: on debug builds with a fast D-Bus error reply, this also hits `QA2-SET-15`'s `to_gerror` panic synchronously).

## Expected vs Actual

- **Expected**: `--portal` FileChooser windows and `--gapplication-service` D-Bus service processes always initialize `SystemAppearance` with `StartupMode::AsyncOnly` so they never synchronously stall the main thread or D-Bus activation (`main`: `src/ui/theme/system_appearance.rs`, `lgse/strata#2113`).
- **Actual**: Both `--portal` and `--gapplication-service` use `StartupMode::WaitForInitial` whenever `mode = "system"`, blocking the UI thread for up to 500 ms synchronously.

## Root Cause

- `crates/strata-app/src/settings.rs:199-211` (`Saved::system_appearance`): accepts only `later: WeakLater<App>` and unconditionally computes `SystemAppearanceStartup::from_saved_mode(&self.preferences.mode)`.
- `crates/strata-app/src/theme.rs:113, 129` (`ThemeEngine::load`): calls `settings.system_appearance(later.downgrade())` without knowing whether the process/window is in chooser or service mode.
- `crates/strata-app/src/host/portal.rs:330-334` and `crates/strata-app/src/launch.rs:201-231`: neither passes chooser/service launch context down into `ThemeEngine::load`.
- `main` reference: `src/ui/theme/system_appearance.rs` (`lgse/strata#2113`).

## Proposed Fix

1. Pass a startup context (`async_only: bool`, true for `App::new_chooser` and `--gapplication-service` launches) through `ThemeEngine::load()` into `Saved::system_appearance()`.
2. When `async_only` is `true`, always select `StartupMode::AsyncOnly` regardless of `preferences.mode`.
3. Add unit tests verifying `SystemAppearance::startup_mode()` chooses `WaitForInitial` only for interactive browser launches under `mode = "system"`, and `AsyncOnly` for `--portal` chooser and `--gapplication-service` launches.
