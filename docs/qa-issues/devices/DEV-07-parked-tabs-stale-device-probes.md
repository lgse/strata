---
id: DEV-07
title: "Background device probes (`HELD`, `CRYPTO_HINTS`) and cross-tab release updates leave parked tabs with stale device rows"
status: fixed
severity: P2
area: devices
source_pass: pass1
category: "Rune Bug"
feature_nodes: [devices/volumes, devices/volumes/encrypted, devices/volumes/release]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# DEV-07: Background device probes (`HELD`, `CRYPTO_HINTS`) and cross-tab release updates leave parked tabs with stale device rows

## Summary

Because `Sidebar` is tab-scoped (`Scope::Tab`), each tab caches its own `devices.seen: Vec<Vec<Seen>>`. However, `release::refresh_all_sidebars()` deduplicates by `window_id` and runs `devices::refresh(app)` only on the active tab, while switching back to a parked tab invokes `Sidebar::tab_shown` → `relist(app)` → `devices::redress(app)` without re-reading the monitor or probe caches. Any asynchronous `HELD` (system-held/live-ISO exclusion) or `CRYPTO_HINTS` (udev encryption / open-cleartext-mapping) probe result that settles while a tab is parked is never reflected when switching back to that tab.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `crates/strata-app/src/sidebar/devices/probes.rs:96-98` calls `refresh_all_sidebars()` when a background `HELD` or `CRYPTO_HINTS` probe changes its cached value.
  - `crates/strata-app/src/sidebar/devices/release.rs:186-203` (`refresh_all_sidebars`) filters `WATCHES` with `seen_windows.insert(entry.window_id)` and queues `super::refresh(app)` via `entry.window_later`, which mutates only the window's currently active tab.
  - `crates/strata-app/src/sidebar.rs:166-173` (`Sidebar::tab_shown`) calls `sync_preferences(app, tx)` and `relist(app)` (which only calls `devices::redress(app)` on the tab's stale `devices.seen`, never `devices::refresh(app)`).

## Reproduction Steps

1. Open a Strata window with two tabs (Tab 1 and Tab 2), starting the sidebar on both tabs.
2. With Tab 2 active (Tab 1 parked), plug a block device whose asynchronous `HELD` probe (e.g., an exclusively held live-ISO/system partition) or `CRYPTO_HINTS` udev probe completes *after* the initial `volume-added` signal (no further GIO `VolumeMonitor` signal fires).
3. Observe Tab 2 updates via `refresh_all_sidebars()` (hiding the held volume or adding the Lock/Unlock button).
4. Switch back to Tab 1 (`Ctrl+PageUp` / click Tab 1).
5. Observe Tab 1's sidebar still displays its stale `devices.seen` snapshot (still showing the held volume or missing the Lock/Unlock action) because `tab_shown` only calls `relist(app)` / `devices::redress(app)`.

## Expected vs Actual

- **Expected**: Switching to any previously started tab displays up-to-date device rows reflecting the latest `HELD`, `CRYPTO_HINTS`, and pending-release state (matching `main`, where `src/ui/window/devices/probe_cache.rs:83-85` and `device_release.rs:196-207` rebuilt every tab's sidebar hook).
- **Actual**: Parked tabs keep their stale `devices.seen` vector across tab switches until a new GIO `VolumeMonitor` signal happens to fire.

## Root Cause

- `crates/strata-app/src/sidebar/devices/release.rs:186-203`: `refresh_all_sidebars()` deduplicates by `entry.window_id` and dispatches via `window_later`, updating only the active tab per window.
- `crates/strata-app/src/sidebar.rs:166-173`: `Sidebar::tab_shown()` checks `if !app.sidebar.started { start(app); return; }`, then calls `sync_preferences(app, tx); relist(app);` without calling `devices::refresh(app)`.
- `crates/strata-app/src/sidebar/devices/probes.rs:96-98`: async probe completions rely solely on `refresh_all_sidebars()` to propagate changes.

## Proposed Fix

1. Call `devices::refresh(app)` inside `Sidebar::tab_shown` (`crates/strata-app/src/sidebar.rs:166-173`) right after `relist(app)` (or replace `devices::redress` inside `tab_shown` with `devices::refresh(app)` so `seen`, `shown`, `rows`, and `follow` are all refreshed when a parked tab becomes active).
2. Alternatively (or additionally), store each tab's `app.sidebar.later` in `WatchEntry` so `refresh_all_sidebars()` refreshes active windows immediately while `tab_shown` guarantees every parked tab catches up lazily on activation without burning work while hidden.
3. Add a multi-tab unit test in `crates/strata-app/src/sidebar/devices/tests.rs` verifying that updating probe/device state while Tab 1 is parked and switching back to Tab 1 refreshes Tab 1's `devices.shown()`.

## Resolution

Tracked a thread-local monotonic device-state generation bumped by `release::refresh_all_sidebars()` (used by `HELD` / `CRYPTO_HINTS` probe completions, cross-tab releases, share disconnects, and unlocks) and by `VolumeMonitor` watch signals. Each tab's `Devices` records the generation last read into `seen`, and `Sidebar::tab_shown()` calls `devices::refresh_if_stale(app, Some(tx))` so parked tabs lazily re-read device rows (and keep `follow` and any open device context menu synchronized) whenever device state changed while hidden, without re-reading the monitor on unchanged tab switches. Added multi-tab regression tests in `crates/strata-app/src/sidebar/devices/tests.rs` covering `HELD` / `CRYPTO_HINTS` probe updates, cross-tab release and device removal, unstarted background tabs, and unchanged tab switches.
