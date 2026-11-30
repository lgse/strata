---
id: DEV-06
title: "Missing global header activity indicators (`\"Writing to device…\"` on release and `\"Connecting…\"` on foreign-mount/remote mount)"
status: fixed
severity: P2
area: devices
source_pass: pass1
category: "Parity Gap"
feature_nodes: [devices/volumes, devices/volumes/release, remote/network-locations]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: [REM-05]
---

# DEV-06: Missing global header activity indicators (`"Writing to device…"` on release and `"Connecting…"` on foreign-mount/remote mount)

## Summary

`strata-next` has no global header/location-bar activity spinner slot for background device releases or mount operations. Consequently, three workflows lose their `main` activity feedback: (1) device Eject/Unmount/Lock releases never show `"Writing to device…"` when the sidebar is hidden/collapsed or the release overlay is dismissed, (2) waiting up to 8 seconds for a foreign process (such as `udiskie`) to finish mounting never shows `"Connecting…"`, and (3) non-dialog remote mounts (location bar, folder descent, or sidebar pin — consolidated from `REM-05`) never show `"Connecting…"`.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `ver-dev` session on Rune `81d3d067`:
    - Triggered held Eject on `Slow USB`, waited 500 ms for `"Ejecting"` overlay, clicked `Hide`.
    - Inspected `group#header` in `query: tree` and visually in `hover-eject-81d3d067.png`: `group#header` contains only `header-sidebar-toggle`, `location`, `header-new-tab`, `header-search`, `header-appearance`, `header-settings`, `header-minimize`, `header-maximize`, `header-close` — zero spinner or `"Writing to device…"` element.
  - Verified in source at `8c235cb5c`:
    - `crates/strata-app/src/sidebar/devices/release.rs:419-459` (`begin_release_with`), `crates/strata-app/src/sidebar/devices/unlock.rs:536-566` (`await_foreign_mount`), and `crates/strata-app/src/open_failed/mounting.rs:141-176` (`start_mount`) acquire no header activity guard.
    - Only `connect_server/view.rs` and `chooser/download.rs` render `"Connecting…"`; `"Writing to device…"` appears nowhere in `crates/`.

## Reproduction Steps

1. Start a QA session with `--bus` and a fake `RemoteVolumeMonitor` containing a mounted removable volume `Slow USB` with a held eject (`hold_release: true`).
2. Click `Eject` on `Slow USB`, wait for `"Ejecting"`, and click `Hide`:
   ```json
   {"click":{"role":"button","name":"Eject","within":{"sidebar":"Slow USB"}}}
   {"sleep":500}
   {"click":{"role":"button","name":"Hide"}}
   {"query":"tree"}
   ```
3. Inspect `group#header` in the tree output (and toggle sidebar to Rail or Hidden with `{"key":"ctrl+b"}`).
4. Observe there is no header spinner or accessible `"Writing to device…"` status indicator.
5. Similarly, submit an unmounted `sftp://` or `smb://` URI in the location bar (outside the Connect to Server dialog) or click a volume mid-foreign-mount and observe no `"Connecting…"` header spinner.

## Expected vs Actual

- **Expected**:
  - While any device release (Eject, Unmount, or Lock) is pending, the header displays a subtle activity spinner with accessible description `"Writing to device…"`, remaining visible even if the overlay is hidden or the sidebar is collapsed/hidden (`main` `src/ui/window/device_release/run.rs:198-200`).
  - While waiting on a foreign mount (`volumes.rs:336-341`) or mounting a remote location outside the Connect to Server dialog (`location/mounting.rs:532-535`, `REM-05`), the header displays the activity spinner with accessible description `"Connecting…"`.
- **Actual**: No global header activity indicator exists; hiding the release overlay (especially with the sidebar collapsed or hidden) or waiting on a foreign/remote mount gives zero header feedback.

## Root Cause

- `crates/strata-app/src/sidebar/devices/release.rs:419-459` (`begin_release_with`): spawns the flush/GIO release future without acquiring any header activity guard.
- `crates/strata-app/src/sidebar/devices/unlock.rs:536-566` (`await_foreign_mount`): awaits `wait_for_foreign_mount` up to 8 seconds without acquiring any `"Connecting…"` activity guard.
- `crates/strata-app/src/open_failed/mounting.rs:141-176` (`start_mount`, consolidated `REM-05`): runs GIO `mount_enclosing_volume_future` / `mount_mountable_future` without acquiring a `"Connecting…"` activity guard.
- **`main` reference (`53fbf4034`)**: `src/ui/browser/view_state.rs:62-93`, `src/ui/browser/view_setup.rs:278-290`, `src/ui/window/device_release/run.rs:198-200`, `src/ui/browser/location/volumes.rs:336-341`, `src/ui/browser/location/mounting.rs:532-535`.

## Proposed Fix

1. Add a reference-counted / RAII global activity slot on `App` (window-scoped or shared across tabs) rendered inside the header bar / location bar trailing cluster (`Spinner` with `role("progressbar")` / `description(label)`), showing the latest active description (`"Writing to device…"` or `"Connecting…"`).
2. Acquire an RAII activity guard inside:
   - `release::begin_release_with` (`tr("Writing to device…")`), held until `finish_release` completes.
   - `unlock::await_foreign_mount` (`tr("Connecting…")`), held across `wait_for_foreign_mount`.
   - `open_failed::mounting::start_mount` (`tr("Connecting…")`) when not already owned by Connect to Server's own dialog loading indicator.
3. Add hosted tests in `crates/strata-app/src/sidebar/devices/tests.rs` and `crates/strata-app/src/open_failed/tests.rs` asserting the header spinner appears with the expected accessible description while in flight and clears on completion, cancellation, or error.

## Resolution

Added a window-scoped RAII global activity stack (`shell::activity`) rendered as a `header-activity` accent `Spinner` (`role="progressbar"`, localized accessible name/description, and hover tooltip) next to the location bar in `shell::chrome`, staying visible across release-overlay dismissal, sidebar collapse/hiding, and tab switches. Acquired RAII guards in `release::begin_release_with` (`"Writing to device…"`), `unlock::spawn_device_mount` and `unlock::await_foreign_mount` (`"Connecting…"`), and non-Connect-to-Server mounts in `open_failed::mounting::start_mount` (`"Connecting…"`, resolving consolidated `REM-05`). Covered with hosted tests in `sidebar::devices::tests` and `open_failed::tests`.
