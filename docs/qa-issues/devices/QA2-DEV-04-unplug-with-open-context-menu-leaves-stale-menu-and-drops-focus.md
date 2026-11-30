---
id: QA2-DEV-04
title: "Unplugging a device while its sidebar context menu is open leaves a stale menu open, and pressing `Escape` drops all keyboard focus"
status: fixed
severity: P2
area: devices
source_pass: pass2
category: "Rune Bug"
feature_nodes: [devices/volumes, browser/sidebar]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-DEV-04: Unplugging a device while its sidebar context menu is open leaves a stale menu open, and pressing `Escape` drops all keyboard focus

## Summary

If a removable device is unplugged while its sidebar context menu is open, `devices::refresh` removes the device row from the sidebar without closing `app.sidebar.menu`, leaving a stale menu open on screen. When the user then presses `Escape` to close that stale menu, focus restoration targets the vanished `sidebar-device-<id>` element and drops keyboard focus completely (`focused: null`, `window_focused: false`, no `focus:` node in the accessibility tree), leaving the window unresponsive to keyboard navigation until clicked with a pointer.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `ver-dev` session on Rune `81d3d067`:
    1. Right-clicked `Ephemeral Stick` (`/dev/sdz1`) → opened `menu: ["Open in New Tab", "Eject", "Properties"]`.
    2. Unplugged `ephemeral` over D-Bus (`org.strata.QaVolumeMonitor.Remove "string:ephemeral"`).
    3. Queried state after 200 ms: `app.menu` was still `["Open in New Tab", "Eject", "Properties"]`.
    4. Pressed `{"key":"Escape"}` and queried state + tree:
       - `app` state: `{'focused': None, 'focused_pane': None, 'menu': None, 'window_focused': False}`.
       - `query: tree` line 0: `window role="frame" name="unlocked — Strata" (0,0 1200x760)` (no `focus:` line anywhere in the tree).

## Reproduction Steps

1. Start an isolated QA session with `--bus`, `GVFS_MONITOR_DIR=/workspace/tests/qa/volume_monitors` (with `GIO_USE_VFS` and `GIO_USE_VOLUME_MONITOR` unset), and a fake `RemoteVolumeMonitor`.
2. Add a mounted removable device `ephemeral` (`Ephemeral Stick`, `/dev/sdz1`).
3. Right-click `Ephemeral Stick` in the sidebar:
   ```json
   {"click":{"sidebar":"Ephemeral Stick"},"button":3}
   ```
4. Remove the device via D-Bus while the menu is open:
   ```bash
   dbus-send --session --print-reply --dest=org.strata.QaVolumeMonitor /org/strata/QaVolumeMonitor org.strata.QaVolumeMonitor.Remove string:ephemeral
   ```
5. Wait 200 ms and query state (`{"query":"state"}`): observe `app.menu` is still open.
6. Press Escape (`{"key":"Escape"}`) and run `{"query":"state"}` and `{"query":"tree"}`: observe `focused: null`, `window_focused: false`, and no `focus:` line in the tree.

## Expected vs Actual

- **Expected**: Unplugging a device whose sidebar context menu is open immediately dismisses the stale menu and restores keyboard focus to a valid target (another sidebar row or the active file listing), and dismissing any sidebar menu whose anchor row disappeared always falls back to a valid focus target rather than dropping focus to `None`.
- **Actual**: The stale context menu stays open after unplug, and pressing `Escape` leaves the application with zero keyboard focus (`window_focused: false`, no `focus:` in tree).

## Root Cause

- `crates/strata-app/src/sidebar/devices.rs:207-222` (`devices::refresh` / `devices::redress`): rebuilds `app.sidebar.devices.seen` and `shown`, removing `sidebar-device-/dev/sdz1`, without checking whether `app.sidebar.menu` is currently open for a `Target::Device` whose `id` no longer exists (or whose `device_rows` became empty, e.g., entering pending release).
- `crates/strata-app/src/sidebar/menu.rs:212-215`: when opening the menu, `menu::open` focuses the anchor row `item.key(super::KEY)` (`sidebar-device-/dev/sdz1`) and opens `ContextMenuState`. On dismissal (`Escape`), Rune attempts to restore focus to the pre-modal focused key (`sidebar-device-/dev/sdz1`), which is no longer mounted in the element tree, resulting in lost focus.

## Proposed Fix

1. Add a `menu::devices_changed(app: &mut App, tx: &mut Tx)` hook called from `devices::refresh` (or `redress` / `Watch` callback):
   - Inspect `app.sidebar.menu.target()` for `Target::Device { id, .. }`.
   - If `app.sidebar.devices.menu_info(id)` is `None` (device unplugged) or `device_rows(&info, ...).is_empty()` (device entered pending release), call `app.sidebar.menu.close()` and explicitly move focus to a live target (e.g., `app.sidebar.first_key()` or `shell::view_focus(app)` via `tx.focus(..., true)`).
   - If the device is still present but its state changed (e.g., mounted/unmounted/locked), rebuild and call `app.sidebar.menu.update_model(...)` (matching `menu::contents_changed` for Trash at `sidebar/menu.rs:226-241`).
2. Also guard `ContextMenu` dismissal in `sidebar/menu.rs` (or `Sidebar::poll`) so if a sidebar menu closes while focus is `None`, focus falls back to the active file listing (`shell::view_focus(app)`).
3. Add a hosted test in `crates/strata-app/src/sidebar/devices/tests.rs` that opens a device's context menu, removes the device from `seen`, invokes `refresh`/`redress`, and asserts `app.sidebar.menu.is_open() == false` and `tx.focused().is_some()`.

## Resolution

- Added `menu::devices_changed` and `menu::places_changed` in `crates/strata-app/src/sidebar/menu.rs`, invoked from `devices::redress` (reached by `devices::refresh`, `Watch` callbacks, pending release transitions, unlock/disconnect settlements, and preference sync) and `sidebar::relist`.
- When an open device context menu's device disappears, enters pending release, or loses all remaining actions (or a place/pin row vanishes), the menu closes immediately and keyboard focus moves to a live focusable target (a remaining live device row, the `DEVICES` heading, `Sidebar::first_key()`, or `shell::view_focus(app)`), preserving focus visibility (`tx.focus_visible() || tx.by_keys()`).
- When a device stays present with changed state (e.g., mounted/unmounted), `menu::devices_changed` updates the open menu model in place via `update_model`, and `chosen_device` resolves live `menu_info` on activation.
- Guarded sidebar menu dismissal via `ContextMenu::on_dismiss_tx`, post-action `return_focus`, and `Sidebar::poll` (`menu::sync_closed_focus`) so closing a sidebar menu over a vanished, pending, or renumbered anchor never drops keyboard focus to `None`.
- Added hosted regression tests in `crates/strata-app/src/sidebar/devices/tests.rs` and `crates/strata-app/src/sidebar/menu/tests.rs`.
