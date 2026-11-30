---
id: DEV-01
title: "Entire Drive Dialogs UI (Format Drive, Missing tools, Set label…, Drive Properties) is missing"
status: fixed
severity: P1
area: devices
source_pass: pass1
category: "Parity Gap"
feature_nodes: [devices/volumes/drive-dialogs]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# DEV-01: Entire Drive Dialogs UI (Format Drive, Missing tools, Set label…, Drive Properties) is missing

## Summary

Only the UDisks2 `Encrypted.Lock` backend and the `Mount` context-menu entry were ported to `strata-next`. All user-facing drive dialogs from `main` — **Format… / Format Drive** (including Missing tools, formatting progress card, and window-close guard), **Set label…**, and **Drive Properties** — are completely missing. Mounted devices open the generic file Properties dialog instead of Drive Properties, unmounted devices have no Properties entry at all, and users have no UI to set or clear Strata display labels even though saved `Preferences::device_labels` render in the sidebar.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `ver-dev` session on Rune `81d3d067` with fake `RemoteVolumeMonitor`:
    - Right-clicking mounted removable `Unlocked Secret` returned `menu: ["Open in New Tab", "Lock", "Eject", "Properties"]` — no `Format…` and no `Set label…`.
    - `crates/strata-app/src/sidebar/menu.rs:284-288` routes `Properties` directly to `commands::run(app, PROPERTIES.id, On::Place(root.clone()), tx)` (generic file/folder Properties).
    - `crates/strata-app/src/sidebar/menu.rs:145-147` gates `PROPERTIES` on `info.root.is_some()`, leaving unmounted devices without any `Properties` entry.
  - Source search across `crates/` confirms zero occurrences of `Format Drive`, `Set label`, `Block.Format`, `missing_tools`, `ntfsprogs`, or `lsblk`.

## Reproduction Steps

1. Start an isolated QA session with `--bus` and `GVFS_MONITOR_DIR=/workspace/tests/qa/volume_monitors` (with `GIO_USE_VFS` and `GIO_USE_VOLUME_MONITOR` unset) and a fake GVfs `RemoteVolumeMonitor` exposing a mounted removable volume (`Unlocked Secret`) and an unmounted removable volume (`Vault One`).
2. Right-click `Unlocked Secret` in the sidebar:
   ```json
   {"click":{"sidebar":"Unlocked Secret"},"button":3}
   ```
3. Observe `app.menu` in the reply: only `["Open in New Tab", "Lock", "Eject", "Properties"]` appear.
4. Click `Properties` on the mounted volume and observe the generic file/folder Properties dialog rather than Drive Properties.
5. Right-click an unmounted removable volume and observe no `Properties`, `Set label…`, or `Format…` items.

## Expected vs Actual

- **Expected**:
  - Removable volumes offer `Format…`, opening async preflight → Missing tools dialog (with distro-specific install commands including `ntfsprogs` on Arch/Omarchy) or Format Drive dialog (FAT32/NTFS/exFAT with `(current)` preselection, Quick format checkbox, filesystem-specific label length limits and forbidden-character validation, two-step confirmation, UDisks2 `Block.Format`, `"Formatting drive"` / `"Format complete"` progress card, and `"Drive formatting is still active"` window close guard).
  - Volumes/mounts with a label identity offer `Set label…` to set or clear Strata-only display labels (up to 255 characters, rejecting control characters).
  - Both mounted and unmounted volumes offer Drive `Properties` showing System name, Strata label, Device, Filesystem (with `fstab` fallback), Status, Mount point, Capacity, Used, Free, and footer actions (`Set label…`, `Unmount`/`Eject`, `Format…`) with safe initial focus.
- **Actual**:
  - `sidebar/menu.rs:110-152` builds only `Open in New Tab`, `Unlock`/`Lock`, `Eject`/`Unmount`, `Mount`, `Properties` (mounted only), and `Disconnect`.
  - No Format Drive, Missing tools, Set label…, or Drive Properties dialogs exist in `strata-app` or `strata-components`.

## Root Cause

- **Strata `strata-next` (`8c235cb5c`)**:
  - `crates/strata-app/src/sidebar/menu.rs:110-152` (`device_rows`): omits `FORMAT` and `SET_LABEL` rows and restricts `PROPERTIES` to `info.root.is_some()`.
  - `crates/strata-app/src/sidebar/menu.rs:277-296` (`chosen_device`): dispatches `PROPERTIES` to `commands::run(app, PROPERTIES.id, On::Place(root.clone()), tx)` instead of a Drive Properties dialog.
  - `crates/strata-app/src/sidebar/devices.rs:172-182` (`display_name`, `is_shown_label`): consumes `Preferences::device_labels`, but no editor dialog exists to mutate it.
- **`main` reference (`53fbf4034`)**:
  - `src/ui/window/device_menu.rs:89-106,184-211`
  - `src/ui/window/drive_dialogs.rs:1-1168`, `src/ui/window/drive_dialogs/format_progress.rs:1-105`
  - `src/ui/window/drive_ops.rs:15-429`, `src/ui/window/device_labels.rs:1-71`, `src/ui/missing_tools.rs`

## Proposed Fix

1. Port `drive_ops` (storage facts, `lsblk`/fstab filesystem probe, UDisks2 `Block.Format` call, filesystem label limits: 11 bytes FAT32, 11 UTF-16 units exFAT, 32 UTF-16 units NTFS, and forbidden-character rules) and `missing_tools` into `strata-app` (or shared `strata-desktop`/`strata-fs`).
2. Build Rune `StrataDialog`-based views for **Drive Properties**, **Set label…**, **Missing tools**, **Format Drive** (two-step confirmation), and **Formatting drive / Format complete** progress overlay.
3. Wire `"Drive formatting is still active"` into the window close guard (`shell::tabs` / `shell::siblings`).
4. Update `crates/strata-app/src/sidebar/menu.rs` (`device_rows` and `chosen_device`) to expose `Set label…`, `Format…`, and Drive `Properties` (for both mounted and unmounted volumes).
5. Add unit tests for filesystem label validation/truncation and `device_rows` gating, plus live QEMU guest probes from `qa/sweeps/devices.md#devices/volumes/drive-dialogs`.

## Resolution

Ported the complete Drive Dialogs suite to `strata-next` on Rune (`StrataDialog` + `ProgressDock`):
- Added `drive_ops`, `device_labels`, `missing_tools`, and `drive_dialogs` (`properties`, `label`, `format`, `format_progress`, `facts`) in `strata-app`, plus `IconName::Shredder` in `strata-kit`, `filesystem_usage` in `strata-fs`, and non-cancellable/danger-action support in `strata-components`.
- Updated `sidebar/menu.rs` and `sidebar/devices.rs` (`device_rows` / `chosen_device`) to expose `Format…`, `Set label…`, and Drive `Properties` (for both mounted and unmounted volumes), matching `main`'s gating rules while keeping network share `Properties` on generic location properties.
- Wired `Refusal::Formatting` into `shell::close_guard` and `shell::siblings` so closing a window or restarting while drive formatting is active displays `"Drive formatting is still active"`.
- Ported all 54 missing Drive Dialogs / Missing tools / Format progress / Close guard localization keys across all 13 `data/locales/` catalogs from `main`.
- Added unit and offscreen Rune behavioral tests covering `drive_ops`, `device_labels`, `missing_tools`, `sidebar::devices`, and `drive_dialogs`.
