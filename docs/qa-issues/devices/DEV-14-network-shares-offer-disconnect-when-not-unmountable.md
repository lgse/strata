---
id: DEV-14
title: "Network share rows offer Disconnect even when the mount reports `can_unmount() == false`"
status: fixed
severity: P3
area: devices
source_pass: pass1
category: "Main Bug (Still Present)"
feature_nodes: [devices/volumes, devices/volumes/release]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# DEV-14: Network share rows offer Disconnect even when the mount reports `can_unmount() == false`

## Summary

Both `main` (`lgse/strata#62`) and `strata-next` unconditionally append the `Disconnect` item to every network share row's context menu without checking `mount.can_unmount()`. When GIO marks a network mount as non-unmountable, Strata still offers a `Disconnect` action that fails when invoked.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `ver-dev` session on Rune `81d3d067` with fake `RemoteVolumeMonitor`:
    - Added volume-less network mount `WebDAV NoUnmount` (`root: "davs://cloud.local/dav"`, `can_unmount: false`).
    - Right-clicked `WebDAV NoUnmount` (`{"click":{"sidebar":"WebDAV NoUnmount"},"button":3}`).
    - Observed `app.menu: ["Open in New Tab", "Properties", "Disconnect"]` despite `can_unmount == false`.
  - Verified in source at `crates/strata-app/src/sidebar/menu.rs:114-124`.

## Reproduction Steps

1. Start a QA session with `--bus` and `GVFS_MONITOR_DIR=/workspace/tests/qa/volume_monitors` (with `GIO_USE_VFS` and `GIO_USE_VOLUME_MONITOR` unset) and a fake `RemoteVolumeMonitor`.
2. Add a network share mount with `can_unmount: false`:
   ```json
   {"id":"dav_ro","kind":"mount_only","drive":false,"name":"WebDAV NoUnmount","root":"davs://cloud.local/dav","can_unmount":false}
   ```
3. Right-click `WebDAV NoUnmount` in the sidebar:
   ```json
   {"click":{"sidebar":"WebDAV NoUnmount"},"button":3}
   ```
4. Observe `app.menu` includes `"Disconnect"`.

## Expected vs Actual

- **Expected**: Network share rows only offer `Disconnect` when `mount.can_unmount()` is `true`; non-unmountable network mounts omit `Disconnect` from their context menu.
- **Actual**: `device_rows` unconditionally pushes `vec![DISCONNECT]` for every row with `info.network == true`.

## Root Cause

- `crates/strata-app/src/sidebar/devices/listing.rs:136-156` (`mount_row`): suppresses `release` for network mounts (`(!network).then(...)`) without recording `mount.can_unmount()` separately on `Seen`.
- `crates/strata-app/src/sidebar/devices.rs:52-60,104-115` (`DeviceMenuInfo`, `menu_info`): has no `can_unmount` / `can_disconnect` boolean field.
- `crates/strata-app/src/sidebar/menu.rs:114-124` (`device_rows`): unconditionally executes `sections.push(vec![DISCONNECT]);` whenever `info.network` is `true`.
- Identical bug in `main` (`src/ui/window/sidebar_devices.rs:385-400`, tracked as `lgse/strata#62`).

## Proposed Fix

1. Record `can_disconnect: bool` (set to `network && mount.can_unmount()` in `mount_row`, `false` elsewhere) on `Seen` (`listing.rs:34-49`) and `DeviceMenuInfo` (`devices.rs:52-60`).
2. In `crates/strata-app/src/sidebar/menu.rs:122`, guard `sections.push(vec![DISCONNECT]);` with `if info.can_disconnect`.
3. Add unit tests in `crates/strata-app/src/sidebar/devices/tests.rs` asserting `device_rows` includes `DISCONNECT` when `can_disconnect == true` and omits it when `can_disconnect == false`.

## Resolution

- Recorded `can_disconnect: bool` on `Seen` (`crates/strata-app/src/sidebar/devices/listing.rs`, derived via `mount_release_capabilities` as `network && mount.can_unmount()` in `mount_row` and `false` elsewhere) and propagated it through `DeviceMenuInfo` (`crates/strata-app/src/sidebar/devices.rs`).
- Guarded the `DISCONNECT` context-menu section in `device_rows` (`crates/strata-app/src/sidebar/menu.rs`) on `info.can_disconnect` without leaving empty sections, and guarded `chosen_device` and `devices::disconnect` (including a live `mount.can_unmount()` check) so non-unmountable shares cannot be disconnected via a stale menu or direct action call.
- Added unit and hosted regression tests in `crates/strata-app/src/sidebar/devices/tests.rs` covering `mount_release_capabilities`, `Devices::menu_info`, `device_rows` (browser, chooser, and unrooted shares), live open-menu updates, and `devices::disconnect` guarding.
