---
id: DEV-08
title: "Cross-window Eject/Unmount/Disconnect misses unvisited restored background tabs in other windows"
status: fixed
severity: P2
area: devices
source_pass: pass1
category: "Rune Bug"
feature_nodes: [devices/volumes/release]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# DEV-08: Cross-window Eject/Unmount/Disconnect misses unvisited restored background tabs in other windows

## Summary

When releasing (Eject, Unmount, or Lock) a volume or disconnecting a network share from Window 2, `release::collect_all_browsers()` discovers other windows' tabs exclusively through `WATCHES`, which is only populated once a tab's `Sidebar` runs `devices::start()`. Unvisited background tabs restored from `tabs.toml` in Window 1 already have an active `Browser` navigated into the device folder (holding directory monitors open) without ever running `Sidebar::poll`/`tab_shown`, so they are missed — leaving monitors open and triggering `EBUSY` failures or stale tabs.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `crates/strata-app/src/sidebar/devices/release.rs:756-777` (`collect_all_browsers`): collects all tabs of the initiating window via `shell::tabs::tabs(app)`, but collects other windows' browsers solely by iterating `WATCHES` (`release.rs:769-775`).
  - `crates/strata-app/src/sidebar/devices.rs:198-204` (`devices::start`): registers into `WATCHES` only when `Sidebar` starts.
  - `crates/strata-app/src/shell/tabs/session.rs:71-85` (`restore_session`): navigates every restored tab via `reopen_tab(app, key, location, tx)`, then switches to `active` (`show(app, chosen, tx)`); non-active tabs (including tab 0 when `active != 0`) are parked before their `Sidebar` ever starts.
  - `crates/strata-app/src/shell/siblings.rs:18-23,72-83,100-102`: `OPEN` already tracks `browsers: Vec<Weak<Browser>>` for **every** tab in **every** window on creation via `register` and `register_tab_browser`, yet `release.rs` does not query it.

## Reproduction Steps

1. Enable `restore_tabs = true`, open Window 1 with Tab 0 navigated to a removable mount `/run/media/$USER/USB` and Tab 1 at `$HOME` (with Tab 1 active), and quit Strata so `tabs.toml` records `[USB, HOME]` with `active = 1`.
2. Relaunch Strata: Window 1 restores both tabs with Tab 1 active; do **not** click Tab 0 (so Tab 0's `Sidebar` stays unstarted while its `Browser` is navigated to `/run/media/$USER/USB`).
3. Open a second window (Window 2, `Ctrl+N`) and click **Eject** / **Unmount** on `USB` from Window 2.
4. Observe Window 1's unvisited Tab 0 is not included in `collect_all_browsers()`, is not moved to Home, and keeps its directory monitor open on the device (potentially causing `EBUSY` on unmount or leaving Tab 0 stranded on the unmounted path).

## Expected vs Actual

- **Expected**: Ejecting, unmounting, locking, or disconnecting a device from any window moves **every** tab in **every** window (including unvisited restored background tabs) off the device to Home before flushing and unmounting (matching `main` `src/ui/window/device_release/run.rs:291-312`).
- **Actual**: Unvisited restored background tabs in other windows are absent from `WATCHES`, so `leave_device_across_all` skips them.

## Root Cause

- `crates/strata-app/src/sidebar/devices/release.rs:756-777`: `collect_all_browsers` consults `WATCHES` (lazy sidebar registrations) rather than `shell::siblings::OPEN` (eager per-tab `Rc<Browser>` registrations created at `crates/strata-app/src/shell/siblings.rs:72-83,100-102`).
- **`main` reference (`53fbf4034`)**: `src/ui/window/device_release/run.rs:291-312` iterated all browsers because GTK constructed each restored tab's sidebar immediately on restore.

## Proposed Fix

1. Expose `pub(crate) fn all_browsers() -> Vec<Rc<Browser>>` in `crates/strata-app/src/shell/siblings.rs`, upgrading all live `Weak<Browser>` entries across `OPEN` (and pruning dropped ones).
2. In `crates/strata-app/src/sidebar/devices/release.rs:756-777` (`collect_all_browsers`), collect from `shell::siblings::all_browsers()` (in addition to `app.browser` and `shell::tabs::tabs(app)` for unit tests without registered windows), deduplicating by `Rc::ptr_eq`.
3. Add a two-window multi-tab test in `crates/strata-app/src/sidebar/devices/tests.rs` verifying that an unvisited restored background tab in Window 1 is moved to Home when Window 2 invokes `leave_device_across_all`.

## Resolution

- Exposed `shell::siblings::all_browsers()` (re-exported as `shell::all_browsers`) to upgrade all live `Weak<Browser>` entries across open windows and tabs in `OPEN`, deduplicating by `Rc::ptr_eq` and pruning dropped tabs and closed windows.
- Updated `sidebar::devices::release::collect_all_browsers` to collect browsers via `shell::all_browsers()` in addition to the initiating window's tabs (removing the redundant `WatchEntry::browser` field), and woke sibling window queues when cross-window release or `WayBack::restore` navigates another window's browser.
- Added unit tests in `crates/strata-app/src/shell/siblings/tests.rs` and a two-window multi-tab regression test in `crates/strata-app/src/sidebar/devices/tests.rs`.
