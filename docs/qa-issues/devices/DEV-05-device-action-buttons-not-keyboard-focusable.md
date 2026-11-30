---
id: DEV-05
title: "Device row Eject/Unmount and Lock/Unlock buttons are not keyboard-focusable"
status: fixed
severity: P2
area: devices
source_pass: pass1
category: "Accessibility Bug"
feature_nodes: [devices/volumes, devices/volumes/encrypted, devices/volumes/release]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# DEV-05: Device row Eject/Unmount and Lock/Unlock buttons are not keyboard-focusable

## Summary

The inline Lock/Unlock and Eject/Unmount action buttons on sidebar device rows are explicitly marked `.focusable(false)` in `strata-components`. As a result, keyboard and assistive-technology users cannot reach or activate those buttons with `Tab` / `Shift+Tab`, regressing from `main` where each action button is a keyboard focus stop with a keyboard-only focus ring.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `ver-dev` session on Rune `81d3d067`:
    - Focused `button#sidebar-device-/dev/sdc1` (`Vault One`, which has both `Unlock` and `Eject` child buttons).
    - Pressed `{"key":"Tab"}`.
    - Focus jumped directly from `button role="button" name="Vault One"` to `list-box-option role="list item" name="open.txt"`, completely skipping both `sidebar-device-/dev/sdc1-lock` (`Unlock`) and `sidebar-device-/dev/sdc1-eject` (`Eject`).
  - Source verified at `crates/strata-components/src/sidebar/rows.rs:469`: `.focusable(false)`.

## Reproduction Steps

1. Start a QA session with `--bus` and a fake `RemoteVolumeMonitor` providing a locked encrypted volume (`Vault One`, with both `Unlock` and `Eject` buttons) and an unlocked volume (`Unlocked Secret`).
2. Focus the `Vault One` sidebar row via keyboard:
   ```json
   {"click":{"sidebar":"Unlocked Secret"},"button":3}
   {"key":"Escape"}
   {"key":"Down"}
   {"query":"tree"}
   ```
   Confirm line 0 is `focus: button role="button" name="Vault One"`.
3. Press Tab and inspect focus:
   ```json
   {"key":"Tab"}
   {"query":"tree"}
   ```
4. Observe focus skips `Unlock` and `Eject` and lands on `list-box-option role="list item" name="open.txt"`.

## Expected vs Actual

- **Expected**: Pressing `Tab` / `Shift+Tab` from a device row visits its inline Lock/Unlock and Eject/Unmount buttons (displaying a keyboard-only focus ring around the icon, with no focus ring on mouse click), and pressing `Space` / `Return` activates the focused button (matching `main` `src/ui/window/sidebar_devices.rs:570-586`).
- **Actual**: `Tab` skips all device row action buttons completely; they cannot receive keyboard focus.

## Root Cause

- `crates/strata-components/src/sidebar/rows.rs:447-474` (`device_actions`): constructs both the lock and eject buttons with `.focusable(false)` at line `469`.
- **`main` reference (`53fbf4034`)**: `src/ui/window/sidebar_devices.rs:570-586` keeps `.sidebar-device-action` buttons focusable with GTK `:focus-visible` ring styling.

## Proposed Fix

1. In `crates/strata-components/src/sidebar/rows.rs:469`, change `.focusable(false)` to `.focusable(true)` while keeping `.preserve_focus_on_press(true)` so pointer clicks do not steal focus or show a focus ring, and add `.press_on_return()` (or standard button key activation) so `Return` and `Space` activate the button when keyboard-focused.
2. Ensure the keyboard focus ring renders cleanly around the action icon (`focus_ring(...)`) and coordinates with sidebar arrow navigation (`Up`/`Down` in `sidebar/keys.rs` should continue stepping cleanly between rows even when focus is on a child action button).
3. Add a keyboard navigation test in `crates/strata-components/src/sidebar/` verifying `Tab` / `Shift+Tab` traverses `row -> lock -> eject -> next control` and that `Return`/`Space` emits `SidebarIntent::Unlock`/`Lock`/`Eject`.

## Resolution

Made sidebar device row inline Lock/Unlock and Eject/Unmount buttons keyboard-focusable (`.focusable(true)` + `.tab_index(-1)` + `.keyboard_focus_only()` + `.preserve_focus_on_press(true)` + `.press_on_return()` + semantic inset `.focus_ring(2.0, -2.0, look.kit.c.border_focus)`) in `crates/strata-components/src/sidebar/rows.rs`. Using `.tab_index(-1)` keeps `PlacesSidebar`'s `focus_group()` a single global Tab stop while device rows intercept unmodified `Tab` (combined with `tenxer_key` on the row) to visit their inline action buttons in order and action buttons handle `Tab`/`Shift+Tab`, `Up`/`Down`/`Home`/`End`, and tenxer keys via ordered focusable row keys computed in `crates/strata-components/src/sidebar/build.rs`. Added behavioral regression tests in `crates/strata-components/src/sidebar/tests.rs`.
