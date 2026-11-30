---
id: QA2-DEV-01
title: "Duplicate device IDs produce duplicate Rune keys and misroute clicks & ejects to the wrong device"
status: fixed
severity: P1
area: devices
source_pass: pass2
category: "Rune Bug"
feature_nodes: [devices/volumes, devices/volumes/release]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-DEV-01: Duplicate device IDs produce duplicate Rune keys and misroute clicks & ejects to the wrong device

## Summary

When two listed volumes produce the same `Seen.id` — for example, two `dd`-cloned drives sharing a UUID without distinct `unix-device` identifiers, multi-partition drives falling back to the parent drive identifier, or two unlabeled volumes with the same name — both rows emit the identical `Device.id` and Rune sibling key. Because `Devices::find(id)` returns the first matching `Seen`, clicking Row 2 opens Row 1's filesystem, and clicking **Eject** on Row 2 sends `DriveEject` to Row 1, silently ejecting the wrong device.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `ver-dev` session on Rune `81d3d067` with fake `RemoteVolumeMonitor` exposing `clone1` (`/tmp/qa-drive/media/usb1`) and `clone2` (`/tmp/qa-drive/media/usb2`), both with `"uuid": "SAME-UUID-1234"` and no `unix_device`:
    - `query: tree` shows duplicate Rune keys (second row suffixed `#dup1`, eject button key duplicated):
      ```text
      button#sidebar-device-SAME-UUID-1234 role="button" name="Clone Stick" description="/tmp/qa-drive/media/usb1" (4,194 193x24)
        button#sidebar-device-SAME-UUID-1234-eject role="button" name="Eject" (167,196 20x20)
      button#sidebar-device-SAME-UUID-1234#dup1 role="button" name="Clone Stick" description="/tmp/qa-drive/media/usb2" (4,220 193x24)
        button#sidebar-device-SAME-UUID-1234-eject role="button" name="Eject" (167,222 20x20)
      ```
    - Clicking Row 2 (`{"click":{"role":"button","name":"Clone Stick","description":"/tmp/qa-drive/media/usb2"}}`) navigated to `directory: "usb1"`, `matches: ["readme-usb1.txt"]` instead of `usb2`!
    - Clicking **Eject** inside Row 2 (`{"click":{"role":"button","name":"Eject","within":{"role":"button","name":"Clone Stick","description":"/tmp/qa-drive/media/usb2"}}}`) logged **`DriveEject clone1`** in `/tmp/qa-drive/vm.calls` and ejected Row 1 (`usb1`), leaving Row 2 (`usb2`) mounted!

## Reproduction Steps

1. Start an isolated QA session with `--bus`, `GVFS_MONITOR_DIR=/workspace/tests/qa/volume_monitors` (with `GIO_USE_VFS` and `GIO_USE_VOLUME_MONITOR` unset), and a fake `RemoteVolumeMonitor`.
2. Add two mounted volumes sharing the same UUID without `unix-device`:
   ```json
   {"id":"clone1","name":"Clone Stick","root":"/tmp/qa-drive/media/usb1","mounted":true,"uuid":"SAME-UUID-1234","can_eject":true}
   {"id":"clone2","name":"Clone Stick","root":"/tmp/qa-drive/media/usb2","mounted":true,"uuid":"SAME-UUID-1234","can_eject":true}
   ```
3. Click the second `Clone Stick` row (`usb2`):
   ```json
   {"click":{"role":"button","name":"Clone Stick","description":"/tmp/qa-drive/media/usb2"}}
   ```
   Observe Strata opens `usb1` (`readme-usb1.txt`) instead of `usb2` (`readme-usb2.txt`).
4. Click `Eject` inside the second `Clone Stick` row:
   ```json
   {"click":{"role":"button","name":"Eject","within":{"role":"button","name":"Clone Stick","description":"/tmp/qa-drive/media/usb2"}}}
   ```
   Observe `DriveEject clone1` is sent and Row 1 (`usb1`) is ejected instead of Row 2 (`usb2`).

## Expected vs Actual

- **Expected**: Every row in `DEVICES` has a guaranteed-unique `Seen.id` / `Device.id` (disambiguated by mount root URI, GIO object identity, or deterministic occurrence suffix) so clicking, opening context menus, locking, or ejecting row N always targets row N and never emits duplicate Rune sibling keys.
- **Actual**: Duplicate `Seen.id` values collide on both Rune keys and `Devices::find(id)` lookup, silently misrouting clicks, context menus, locks, and ejects from Row 2 onto Row 1.

## Root Cause

- `crates/strata-app/src/sidebar/devices/listing.rs:105,122,213-222,278-291`: `volume_row` computes `id: volume_identity(volume).unwrap_or_else(|| format!("volume:{}", volume.name()))`, where `volume_identity` picks the first present of `(unix_device, uuid, drive_identity)`. None of these are guaranteed unique across all volumes (e.g., `dd` clones without `unix-device`, multi-partition volumes without per-partition `unix-device`/`uuid`, or identical volume names), and `listing::read` (`listing.rs:51-77`) performs no post-pass deduplication/disambiguation of `Seen.id`.
- `crates/strata-app/src/sidebar/devices.rs:100-102` (`Devices::find`): runs `self.seen.iter().flatten().find(|seen| seen.id == id)`, which always matches the first `Seen` with that colliding `id` for `mount`, `unlock`, `lock`, `release`, `disconnect`, `menu_info`, and `place_row` navigation.

## Proposed Fix

1. In `crates/strata-app/src/sidebar/devices/listing.rs`:
   - Include mount root URI (`mount.root().uri()`) as a secondary differentiator when `unix_device` is absent (or build a richer base key combining `volume_identity` with mount root / activation root).
   - Add a mandatory uniqueness pass at the end of `listing::read` (after `group_by_drive` produces deterministic row order) that tracks seen `id` strings in a `HashMap<String, usize>` and appends a deterministic suffix (e.g., `#{n}`) whenever any two `Seen` entries collide, guaranteeing invariant: every `Seen.id` in `Devices.seen` is strictly unique.
2. Keep `label_id` separate (it already lives in `Seen.label_id`) so Strata user-label lookup semantics are unaffected.
3. Add unit tests in `crates/strata-app/src/sidebar/devices/tests.rs` with two `Seen` rows sharing identical UUIDs / names, verifying both distinct `Device.id` keys and that clicking/releasing/menu-opening the second row targets the second row's `Source`.

## Resolution

- Differentiated volume row IDs (`volume_row_id` / `row_id_for_volume`) with the mount or activation root URI whenever `unix-device` is absent, keeping `label_id` untouched so custom `device_labels` lookup is preserved and keeping sibling IDs stable across refreshes and removals.
- Added `finalize_rows` / `disambiguate_ids` at the end of `listing::read` so every `Seen.id` across all drive groups is strictly unique (suffixing collisions with `#2`, `#3`, … while skipping any already-used ID), and used the disambiguated ID in `volume_placement` for deterministic ordering.
- Tightened `release::device_matches` so disagreeing `unix_device`, `mount_root`, or `uuid` fields prevent a pending release on one cloned device from bleeding onto its sibling.
- Added unit and hosted sidebar regression tests in `crates/strata-app/src/sidebar/devices/tests.rs` verifying unique Rune keys, click navigation, eject/mount routing, context-menu inspection, custom `device_labels`, and isolated pending states for duplicate-UUID devices.
