---
id: DEV-03
title: "Drive group dividers in Sidebar Devices are missing"
status: fixed
severity: P2
area: devices
source_pass: pass1
category: "Parity Gap"
feature_nodes: [devices/volumes/drive-order, browser/sidebar]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: [BRW-NAV-14]
---

# DEV-03: Drive group dividers in Sidebar Devices are missing

## Summary

Although `sidebar/devices/listing.rs` properly groups volumes by physical drive (`Vec<Vec<Seen>>`) using `order::group_by_drive`, `Devices::dress()` immediately flattens all groups into a single `Vec<Device>`. As a result, `PlacesSidebar` renders zero divider lines between separate physical drives, drive-less rows, and network shares in both full sidebar and collapsed icon rail modes.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `ver-dev` session on Rune `81d3d067` with 11 visible rows spanning 7 separate drives (`Busy Proc Stick`, `Clone Stick` ×2, `Ephemeral Stick`, `Slow USB`, `Unlocked Secret`, `Vault One`), 2 drive-less mounts (`Canon Camera 2`, `Pixel Phone 2`), and 2 network shares (`Domain Alice`, `WebDAV NoUnmount`):
    - Every row in `query: tree` is uniformly spaced 26 px apart (`y=168, 194, 220, 246, 272, 298, 324, 350, 376, 402, 428`) with zero group divider elements in Full mode, and uniformly spaced 26 px apart (`y=183, 209, 235, 261, 287, 313, 339, 365, 391`) in Rail mode.
    - Visual confirmation in `hover-eject-81d3d067.png`: zero dividers between physical drives, drive-less mounts, and network shares.

## Reproduction Steps

1. Start a QA session with `--bus` and `GVFS_MONITOR_DIR=/workspace/tests/qa/volume_monitors` (with `GIO_USE_VFS` and `GIO_USE_VOLUME_MONITOR` unset).
2. Plug multiple drives (each with distinct `drive_id`), a drive-less mount (`drive: false`), and a network share (`smb://...` or `davs://...`) via the fake `RemoteVolumeMonitor`.
3. Run `{"query":"tree"}` and take a screenshot in both full sidebar and rail mode (`{"key":"ctrl+b"}`).
4. Inspect row vertical spacing under `group#sidebar-section-devices`.

## Expected vs Actual

- **Expected**: Consecutive physical drive groups, drive-less rows, and the network shares group are separated by subtle 1 px inset divider lines in both Full and Rail sidebar modes, with no divider above the first group, below the last group, or before unmatched pending-release stand-in rows (matching `main` `src/ui/window/sidebar_devices.rs:66-76`).
- **Actual**: All device rows are rendered as a single undifferentiated flat list with uniform 26 px row pitch and zero dividers in both Full and Rail modes.

## Root Cause

- `crates/strata-app/src/sidebar/devices.rs:82,117-145`: `Devices.seen` stores `Vec<Vec<Seen>>` from `listing::read` (`crates/strata-app/src/sidebar/devices/listing.rs:76`), but `Devices::dress()` flattens it via `self.seen.iter().flatten().map(...)` into `Vec<Device>`, discarding every group boundary.
- `crates/strata-components/src/sidebar/data.rs:228-244`: `Device` has no group-boundary field (e.g., `divider_before: bool`), and `SidebarData.devices` is a flat `&[Device]`.
- `crates/strata-components/src/sidebar/build.rs:476-500` (`devices()`): iterates `for d in data.devices` and pushes `device_row(...)` directly without inserting any divider element between groups.
- **`main` reference (`53fbf4034`)**: `src/ui/window/sidebar_devices.rs:66-76`.

## Proposed Fix

1. Add `pub divider_before: bool` (with builder `.divider_before(bool)`, defaulting to `false`) to `strata_components::sidebar::Device` in `crates/strata-components/src/sidebar/data.rs` (or represent grouped slices in `SidebarData`).
2. In `Devices::dress()` (`crates/strata-app/src/sidebar/devices.rs:117-145`), iterate over `self.seen` with group index and set `.divider_before(true)` on the first row of every non-empty group after the first (leaving unmatched `releasing-{index}` ghost rows without a leading divider unless preceded by a live group per spec).
3. In `crates/strata-components/src/sidebar/build.rs:496-499`, when `d.divider_before` is true, emit an inset 1 px divider (`slot::divider_color(look)`, `.a11y_hidden()`) in both Full and Rail modes.
4. Add component layout tests in `crates/strata-components/src/sidebar/` verifying divider placement (none before first, one between distinct groups, none after last, present in both Full and Rail modes).

## Resolution

- Added `pub divider_before: bool` (with `.divider_before(bool)` builder, defaulting to `false`) to `strata_components::sidebar::Device` in `crates/strata-components/src/sidebar/data.rs`.
- Updated `Devices::dress()` in `crates/strata-app/src/sidebar/devices.rs` to preserve non-empty drive group boundaries from `self.seen` by marking the first row of every subsequent group `.divider_before(true)` while leaving unmatched pending-release stand-in rows (`releasing-*`) without a leading divider (matching `main`).
- Updated `devices()` in `crates/strata-components/src/sidebar/build.rs` to render an `.a11y_hidden()` 1 px inset divider (`slot::divider_color(look)`) before subsequent rows marked `divider_before` in both Full and Rail modes without altering section item counts or keyboard navigation.
- Added behavioral tests in `crates/strata-components/src/sidebar/tests.rs` and `crates/strata-app/src/sidebar/devices/tests.rs`.
