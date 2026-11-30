---
id: OPS-XFR-10
title: "Entire Send to… removable devices and file-provider destinations feature is missing"
status: fixed
severity: P1
area: operations
source_pass: pass1
category: "Parity Gap"
feature_nodes: [operations/clipboard/send-to, devices/volumes, remote/file-providers/external, remote/file-providers/kde-connect, remote/file-providers/localsend, integration/portal-file-chooser]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: [DEV-02, REM-01, INT-DSK-08]
---

# OPS-XFR-10: Entire `Send to…` removable devices and file-provider destinations feature is missing

## Summary

None of the `Send to…` subsystem (`operations/clipboard/send-to`, `DEV-02`, `REM-01`, `INT-DSK-08`) has been ported to `strata-next`. Item context menus omit the `Send to…` submenu completely, removable-drive destination discovery and recent-folder caching are unimplemented, the device-confined `"Send to folder"` floating chooser is unwired, and external file providers declaring `placement: "send-to"` / `"send-to-entry"` (including bundled KDE Connect and LocalSend) dump their actions into top-level inline menu sections instead of under `Send to…`.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Reproduced live in `ver-ops-xfr` on Rune `81d3d067`: right-clicking `notes.txt` displays `["New Folder","New File","New Folder with Selection","Open","Open With…","Quick preview","Cut","Copy","Duplicate","Rename","Move to…","Copy to…","Compress…","Customize…","Copy path","Copy name","Properties","Move to Trash","Permanently delete"]` — no `"Send to…"` submenu exists.
  - Verified in `crates/strata-app/src/menus.rs:829, 869` (only `MOVE_TO` and `COPY_TO`), `crates/strata-app/src/file_providers/menus.rs:152-189` (ignores `action.placement`), and `crates/strata-app/src/chooser/floating.rs:91-192` (only `copy_to`, `move_to`, `extract_to`, all hardcoding `ChooserFileSource::new(None)` and `confined: false`).

## Reproduction Steps

1. Mount a writable removable drive (or enable the bundled KDE Connect / LocalSend file provider integration).
2. In Strata, right-click any local file or multi-file selection:
   ```json
   {"select":{"entry":"notes.txt"}}
   {"click":{"entry":"notes.txt"},"button":3}
   {"wait":{"menu_items":{"contains":["Compress…"]}},"message":"menu"}
   {"query":"state"}
   ```
3. Inspect the context menu entries and provider sections.

## Expected vs Actual

- **Expected** (`main` `src/ui/browser/destination.rs`, `src/ui/browser/context_menu/actions/send_to.rs`, `src/ui/browser/transfer/send_to.rs`, `src/ui/window/devices.rs:66-496`, `src/ui/file_providers/menus.rs:235-393`, `src/ui/chooser/destination.rs:49-117`, `src/ui/browser/progress/context.rs:362-368`):
  - Item context menus include a `Send to…` submenu whenever removable writable drives or `send-to` / `send-to-entry` file providers are available.
  - Removable drives are discovered off the UI thread (writable, non-shadowed, local-path, sorted case-insensitively, excluding ambiguous duplicate-UUID sticks), each with a submenu offering `Drive root`, up to 3 validated `<folder> (recent)` entries from `send_to_recent_destinations`, and `Choose folder…`.
  - `Choose folder…` opens a `"Send to folder"` confined floating chooser (`ChooserFileSource::new(Some(device_root))`, sidebar hidden, New Folder disabled, `Ctrl+K` blocked, off-device symlinks refused with `OUTSIDE_ROOT`).
  - File providers with `placement: "send-to"` render as `Send to… ▸ <provider> ▸ <item>` (e.g., KDE Connect devices), and single-leaf `placement: "send-to-entry"` renders directly as `Send to… ▸ <label>` (e.g., LocalSend).
  - Live mount/unmount and provider updates refresh the open `Send to…` menu, targets re-validate with `"Destination unavailable"` at activation/confirm, and fast completions post a 2-second `"Copied to <device>"` / `"N items copied to <device>"` dock notice.
- **Actual**:
  - `menus::single` and `menus::several` build no `Send to…` submenu.
  - `send_to_recent_destinations` (`crates/strata-desktop/src/settings.rs:322`) and `mount_is_removable` in `strata-fs` have zero consumers in `strata-app`.
  - `DestinationHost { confined, allow_create, validate }` (`crates/strata-app/src/chooser/state.rs`) is never called with `confined: true` or `Some(device_root)`.
  - `file_providers::menus` ignores `action.placement`, rendering KDE Connect devices and LocalSend directly in the top-level item menu.

## Root Cause

- `crates/strata-app/src/menus.rs:829, 869`: `single` and `several` include only `(MOVE_TO, true), (COPY_TO, true)` and never build a `Send to…` submenu.
- `crates/strata-app/src/file_providers/menus.rs:152-189`: `build_sections_and_leaves` / `build_item` never partition root provider actions by `Placement::SendTo` or `Placement::SendToEntry`.
- `crates/strata-app/src/chooser/floating.rs:91-192`: exposes only `copy_to`, `move_to`, and `extract_to`, hardcoding `ChooserFileSource::new(None)`, `allow_create: true`, and `confined: false`.
- `RemovableCache` (`main`'s `src/ui/window/devices.rs:66-496`), destination re-validation, and fast-completion dock notices were never ported to `crates/strata-app`. (Note: floating chooser window placement/app-id/modal parent parity is tracked separately in `INT-DSK-11`.)

## Proposed Fix

- Port `RemovableCache` (`removable_destinations`, `send_to_recent_folders`, `watch_removable_destinations`) to `crates/strata-app` with read-only filtering, duplicate-UUID ambiguity exclusion, case-insensitive sorting, and mount-lane validation of remembered `send_to_recent_destinations` folders.
- Add the `Send to…` submenu to `crates/strata-app/src/menus.rs` (`single` and `several`), merging removable device submenus (`Drive root`, recent folders, `Choose folder…`) and partitioned `Placement::SendTo` / `Placement::SendToEntry` file-provider entries from `crates/strata-app/src/file_providers/menus.rs` (stripping child placements and keeping inline fallback for background menus).
- Add `chooser::floating::send_to` in `crates/strata-app/src/chooser/floating.rs` using `ChooserFileSource::new(Some(device_root))` and `DestinationHost { allow_create: false, confined: true, validate }`.
- Wire live device/provider refresh while `Send to…` is open, `"Destination unavailable"` re-validation, and the 2-second `"Copied to <device>"` / `"N items copied to <device>"` notice via `transfer::show_notice`.
- Add unit tests covering `RemovableCache` filtering, provider placement partitioning (`SendTo` vs `SendToEntry` transitions), and confined chooser refusal of off-device targets.

## Resolution

Ported the full `Send to…` subsystem to `strata-next` with parity to `main`:

- Added `crates/strata-app/src/removable.rs` (`RemovableCache`, `removable_destinations`, `removable_destination_root`, `send_to_recent_folders`, `watch_removable_destinations`) for off-UI-thread writable removable-mount discovery, non-shadowed local-path filtering, duplicate-UUID ambiguity exclusion, case-insensitive sorting, and mount-lane validation of remembered `send_to_recent_destinations` folders (up to 3 per device), backed by `strata_desktop::settings` helpers (`SEND_TO_RECENT_DESTINATIONS_LIMIT`, `is_valid_send_to_relative_path`, `Preferences::send_to_recent_destinations`, `Preferences::remember_send_to_destination`).
- Added `crates/strata-app/src/menus/send_to.rs` and wired `Send to…` into item context menus (`single` and `several`, omitted in chooser and background menus), merging removable-device submenus (`Drive root`, validated `<folder> (recent)` entries, `Choose folder…`) with `file_providers::menus::build_menu(..., send_to_available)` (`Placement::SendTo` submenus and single-leaf `Placement::SendToEntry` items), keeping inline fallback on background menus and refreshing open menus live when removable devices, recent folders, or file providers change.
- Added `chooser::floating::send_to` in `crates/strata-app/src/chooser/floating.rs` opening the `"Send to folder"` / `"Copy here"` confined floating chooser (`ChooserFileSource::new(Some(device_root))`, `DestinationHost { allow_create: false, confined: true, validate }`) that hides the sidebar, disables New Folder, blocks `Ctrl+K`, refuses off-device targets/symlinks with `OUTSIDE_ROOT`, and records chosen subfolders without navigating or revealing.
- Added `crates/strata-app/src/transfer/send_to.rs` and wired re-validation (`"Destination unavailable"` dialog on missing/unmounted/read-only drives or escaping recent folders), canonical recent-folder recording, and 2-second fast-completion `"Copied to <device>"` / `"N items copied to <device>"` dock notices in `transfer::dock`.
- Restored and localized all `Send to…` UI and message strings across all 13 `data/locales/` catalogs, and added unit and offscreen tests covering `RemovableCache`, `Send to…` menu merging and live refresh, confined floating chooser validation/confinement, destination re-validation, and fast-completion notices.
