---
id: DEV-10
title: "`--unlock-volume` lacks the `\"Waiting for encrypted volume…\"` status indicator and Cancel button"
status: fixed
severity: P2
area: devices
source_pass: pass1
category: "Parity Gap"
feature_nodes: [devices/volumes/udiskie-unlock]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# DEV-10: `--unlock-volume` lacks the `"Waiting for encrypted volume…"` status indicator and Cancel button

## Summary

When `strata --unlock-volume DEVICE` is invoked before GIO's `VolumeMonitor` sees the device, `strata-next` silently polls every 200 ms for 8 seconds with no waiting UI and no Cancel button. Users who plug in a slow USB/LUKS drive or pass an unattached device see an apparently idle window for 8 full seconds with no indication that Strata is waiting and no way to cancel before the `"The encrypted volume was not found"` error dialog fires.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `crates/strata-app/src/sidebar/devices/unlock_argument.rs:27-29,160-205`: `begin()` runs a bare `loop { find(&target); glib::timeout_future(APPEARANCE_POLL).await; }` up to `APPEARANCE_WAIT` (8 s) and then calls `apply(app, found)` -> `error_dialog::show(app, Error::new(tr("Unlock"), tr("The encrypted volume was not found")))`.
  - No `CONNECTING_DELAY` (1 s) waiting overlay/banner, no Cancel action, and no `VolumeMonitor` signal subscription (`volume-added` / `drive-connected`) exist in `unlock_argument.rs`.

## Reproduction Steps

1. Launch `strata --unlock-volume /dev/nonexistent_luks_dev` (or a valid LUKS UUID whose device will be attached 5 seconds later).
2. Wait 1–7 seconds and observe the Strata window: no `"Waiting for encrypted volume…"` status card or Cancel button appears.
3. At 8 seconds, the modal `"Unlock"` error dialog (`"The encrypted volume was not found"`) suddenly pops up.

## Expected vs Actual

- **Expected**: Per `features/devices/volumes/udiskie-unlock.md` and `main` (`src/ui/window/unlock_argument.rs:21,86-166`), `--unlock-volume` subscribes to `VolumeMonitor` `volume-added` / `drive-connected` signals, presents a `"Waiting for encrypted volume…"` status overlay/card with a **Cancel** button after 1 second (`CONNECTING_DELAY`), lets Cancel abort cleanly without showing any error dialog, and transitions to a dismissible `"The encrypted volume was not found"` card after 8 seconds if the device never appears.
- **Actual**: Strata polls silently every 200 ms for 8 seconds with zero visual or accessible feedback and no way to cancel, then displays a modal error dialog.

## Root Cause

- `crates/strata-app/src/sidebar/devices/unlock_argument.rs:181-205`: `begin()` was implemented as a minimal polling loop without porting `main`'s 1-second connecting delay, cancellable waiting overlay/card, or `VolumeMonitor` signal listeners.
- **`main` reference (`53fbf4034`)**: `src/ui/window/unlock_argument.rs:21,86-166`.

## Proposed Fix

1. In `crates/strata-app/src/sidebar/devices/unlock_argument.rs`:
   - Subscribe to `gio::VolumeMonitor` (`volume-added`, `volume-changed`, `drive-connected`, `drive-changed`) alongside the 8-second timeout so devices appearing mid-wait resolve immediately without waiting for a 200 ms poll tick.
   - Schedule a 1-second (`Duration::from_secs(1)`) timer that presents a cancellable `"Waiting for encrypted volume…"` overlay/card (`StrataDialog` with `.loading(Some(...))` and a **Cancel** button, or matching status card in `mount_prompts`).
   - Cancelling sets a cancellation flag, disconnects the monitor handlers, cancels both timers, and dismisses the waiting UI cleanly without showing `"The encrypted volume was not found"`.
   - When the device resolves before 8 seconds, dismiss the waiting UI and proceed to `apply(app, found)`.
2. Add hosted tests in `crates/strata-app/src/sidebar/devices/unlock_argument/tests.rs` covering: appearance before 1 s (no waiting UI), appearance after 1 s (waiting UI shown then dismissed), Cancel during wait (no error), and 8 s timeout (`"The encrypted volume was not found"`).

## Resolution

- Replaced the 200 ms polling loop in `crates/strata-app/src/sidebar/devices/unlock_argument.rs` with event-driven `gio::VolumeMonitor` subscriptions (`volume-added`, `volume-changed`, `drive-connected`, `drive-changed`) and window-scoped `UnlockArgument` state that disconnects monitor handlers and cancels timers on resolution, cancellation, timeout, or window drop.
- Added the non-modal top-center status overlay in `crates/strata-app/src/sidebar/devices/unlock_argument/view.rs` rendered over the files viewport: after `CONNECTING_DELAY` (1 s) it shows `"Waiting for encrypted volume…"` with a **Cancel** button (also cancellable with Escape), dismisses cleanly on Cancel or delayed device appearance, and transitions in place to a dismissible `"The encrypted volume was not found"` card after `APPEARANCE_WAIT` (8 s).
- Restored `"Waiting for encrypted volume…"` translations across all 13 `data/locales/messages/*.json` catalogs.
- Added behavioral regression tests in `crates/strata-app/src/sidebar/devices/unlock_argument/tests.rs`.
