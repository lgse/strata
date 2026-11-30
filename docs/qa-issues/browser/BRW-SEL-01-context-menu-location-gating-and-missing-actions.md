---
id: BRW-SEL-01
title: "Item, multi-selection, chooser, and background context menus omit location gating and required actions"
status: fixed
severity: P1
area: browser
source_pass: pass1
category: "Parity Gap"
feature_nodes: [browser/context-menu, operations/trash, operations/trash/restore, operations/delete, operations/create, operations/archives, integration/portal-file-chooser]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: [OPS-DND-09, OPS-XFR-02, OPS-XFR-12, INT-DSK-16]
---

# BRW-SEL-01: Item, multi-selection, chooser, and background context menus omit location gating and required actions

## Summary

Context menus in `crates/strata-app/src/menus.rs` omit most location- and state-specific gating and several actions shipped in `main`. Trash, nested Trash, Recent, `admin://`, remote/non-native mounts, pinned/standard folders, filter/search results, and portal file choosers either expose invalid actions (such as `New Folder`/`New File`/`Paste` in Trash or `Compress…` on remote items) or omit required ones (`Restore`, `Remove from Recent`, `Open file location`, `Delete without Trash`, and `Send to…`).

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `ver-brw-sel` session on Rune `81d3d067`: right-clicking recursive `Ctrl+F` filter hit `note-b.md` produced `menu: ["Open", "Open With…", "Quick preview", "Cut", "Copy", "Duplicate", "Rename", "Move to…", "Copy to…", "Compress…", "Customize…", "Copy path", "Copy name", "Properties", "Move to Trash", "Permanently delete"]` — confirming `Open file location` is absent.
  - Verified directly in `crates/strata-app/src/menus.rs:90-213, 780-933` that `single()`, `several()`, `folder()`, `delete_rows()`, and `chooser_entry_menu()` still lack Trash, nested-Trash, Recent, `admin://`, remote, Pin-state, and `Send to…` rules.

## Reproduction Steps

1. Open Strata (`./scripts/qa-drive.sh`) in a folder containing a nested file `alpha-folder/note-b.md`:
   ```json
   {"key":"ctrl+f"}
   {"type":"note-b"}
   {"wait":{"matches":{"contains":["note-b.md"]}}}
   {"click":{"entry":"note-b.md"},"button":3}
   {"query":"state"}
   ```
   Observe `Open file location` is missing from `menu`.
2. Navigate to `trash:///` (with at least one trashed file/folder) and right-click both a trashed item and the pane background:
   - Item menu shows `Rename`, `Compress…`, `Customize…`, `Pin to sidebar`, and `Move to Trash`, and omits `Restore`.
   - Background menu shows enabled `New Folder`, `New File`, `Paste`, `Open With…`, `Open in Terminal`, and `Customize…`.
3. Navigate to `recent:///`, `admin:///etc`, or a remote `sftp://`/`smb://` mount and open item, chooser item, and background menus:
   - `recent:///` items omit `Remove from Recent` and background shows creation/Customize/Properties actions.
   - `admin://` menus include `Open With…` and `Move to Trash`.
   - Remote items show `Compress…`, `Customize…`, and `"Permanently delete"` instead of `"Delete without Trash"` (including in the portal file chooser).
4. Right-click a folder that is already pinned, Home, or a standard folder; observe `Pin to sidebar` is still enabled.

## Expected vs Actual

- **Expected**: Context menus match `main`'s `MenuTarget` and `FolderMenuOptions::apply_location` rules:
  - Missing actions present: `Restore` / `Restore items` (top-level Trash & interrupted-op leftovers), `Remove from Recent`, `Open file location` (single filter/search result outside shown folder), `"Delete without Trash"` replacing `"Permanently delete"` when all selected items are remote (in browser and chooser), and local `Send to…` submenu.
  - Trash and nested Trash hide creation, `Rename`, `Compress…`, `Customize…`, `Run`, `Pin to sidebar`, and `Move to Trash`, showing a single `Permanently delete` row (`OPS-DND-09`).
  - `admin://` omits `Open With…` and `Move to Trash`.
  - Non-native/remote entries omit `Compress…` (`OPS-XFR-02`) and `Customize…`, and use `"Delete without Trash"` (`OPS-DND-09`, `INT-DSK-16`).
  - `Pin to sidebar` is disabled when `app.sidebar.pin_state(&entry.location)` reports already pinned, Home, or a standard folder.
  - `New Folder with Selection` (`GROUP`) checks `can_remove_location`; `Quick preview` uses `crate::preview::entry_supports_quick_preview(entry)`; `chooser_entry_menu` hides `Rename` in Trash and requires all selected `entries` to have native paths for `Compress…`.
  - Background `folder()` menu omits `New Folder`, `New File`, `Paste`, `Open With…`, `Open in Terminal`, and `Customize…` in Trash and Recent (`OPS-XFR-12`), hides `Properties` in Recent, omits `Open With…` in `admin://`, and omits `Customize…` on non-native folders.
- **Actual**: `menus.rs` unconditionally renders creation, `Rename`, `Compress…`, `Customize…`, `Pin to sidebar`, `Open With…`, `Move to Trash`, and `"Permanently delete"` across these locations and omits `Restore`, `Remove from Recent`, `Open file location`, `Delete without Trash`, and `Send to…`.

## Root Cause

- `crates/strata-app/src/menus.rs:780-789` (`delete_rows`): always emits `TRASH` + `DELETE` (`"Permanently delete"`) using only `can_trash`/`can_delete`, without checking Trash, `admin://`, or all-remote `"Delete without Trash"` wording.
- `crates/strata-app/src/menus.rs:796-876` (`single`, `several`): `EntryTarget` does not carry location kind (`in_trash`, `nested_in_trash`, `in_recent`, `is_admin`, `all_remote`, `is_search_result`, `pin_state`, `can_remove`), so `OPEN_WITH`, `PREVIEW` (`is_file` at line 804 instead of `entry_supports_quick_preview`), `RUN`, `GROUP`, `RENAME`, `COMPRESS`, `CUSTOMIZE`, and `PIN` are emitted without location/state gating, and `RESTORE`, `REMOVE_FROM_RECENT`, `OPEN_FILE_LOCATION`, and `Send to…` are absent.
- `crates/strata-app/src/menus.rs:99-133` (`chooser_entry_menu`): line 103 unconditionally emits `RENAME` even when `in_trash` is true; line 108 checks only `entry.location.native_path().is_some()` instead of all `entries`; line 122 hardcodes `DELETE` (`"Permanently delete"`) instead of `"Delete without Trash"` for remote mounts (`INT-DSK-16`).
- `crates/strata-app/src/menus.rs:189-213, 897-933` (`folder_menu`, `FolderTarget`, `folder`): `FolderTarget` omits the folder `Location` and location flags, unconditionally rendering `NEW_FOLDER`, `NEW_FILE`, `PASTE`, `OPEN_WITH`, `TERMINAL`, `CUSTOMIZE`, and `FOLDER_PROPERTIES`.
- Reference in `main`: `src/ui/browser/context_menu/item_menu.rs:446-657`, `src/ui/browser/context_menu/folder_menu.rs:85-103`, `src/ui/browser/context_menu/actions/send_to.rs`.

## Proposed Fix

1. Extend `EntryTarget` and `FolderTarget` in `crates/strata-app/src/menus.rs` with full location/state descriptors ported from `main`'s `MenuTarget` and `FolderMenuOptions::apply_location` (Trash top-level vs nested Trash, Recent + all-have-`recent_uri`, `admin://`, all-native vs all-remote, search/filter result outside shown folder, `app.sidebar.pin_state(...)`, `can_remove_location`).
2. Add missing menu items and command wiring for `restore` (coordinating with `OPS-DND-01`), `remove-from-recent` (coordinating with `BRW-NAV-03`), `open-file-location`, `"Delete without Trash"` label variant, and `Send to…` submenu (coordinating with `OPS-XFR-10`).
3. Fix `chooser_entry_menu` to hide `Rename` in Trash, require `entries.iter().all(|e| e.location.native_path().is_some())` for `Compress…`, and use `"Delete without Trash"` on remote mounts.
4. Add unit tests in `crates/strata-app/src/menus/tests.rs` asserting exact menu contents for Trash, nested Trash, Recent, `admin://`, `sftp://`, already-pinned/standard folders, filter results, and chooser menus.

## Resolution

Fixed location and state gating across item (`single`, `several`), background (`folder`), and chooser (`chooser_entry`) context menus in `crates/strata-app/src/menus.rs` (building on `PinState` gating from #2903 and `Restore`/`Restore items` from #2918):

- **Trash & nested Trash (`OPS-DND-09`, `OPS-XFR-12`)**: Item menus hide creation, `New Folder with Selection`, `Rename`, `Compress…`, `Customize…`, `Run`, `Pin to sidebar`, `Open file location`, and `Move to Trash`; top-level Trash items show a single destructive `Permanently delete` row (`Delete` hint), while nested Trash items also hide `Cut`, `Move to…`, and delete rows because GVfs cannot remove nested Trash children independently. Background menus omit `New Folder`, `New File`, `Paste`, `Open With…`, `Open in Terminal`, and `Customize…`.
- **Recent (`OPS-XFR-12`)**: Background menus omit `New Folder`, `New File`, `Paste`, `Open With…`, `Open in Terminal`, `Customize…`, and `Properties`.
- **`admin://`**: Item menus omit `Open With…`, `Compress…`, `Customize…`, and `Move to Trash` (keeping `Permanently delete`), and `open_with::prepare_menu` skips `admin://` selections. Background menus omit `Open With…` and `Customize…`.
- **Remote / non-native mounts (`OPS-XFR-02`, `OPS-DND-09`, `INT-DSK-16`)**: Item menus require all selected entries to have native paths for `Compress…`, omit `Customize…`, and use `Delete without Trash` via `trash::deletion_reach` when all selected items are remote. Background menus omit `Customize…` on non-native folders.
- **Chooser (`INT-DSK-16`)**: `chooser_entry` hides `Rename` in Trash, requires all selected entries to have native paths for `Compress…`, and shares the same Trash/`admin://`/remote delete-row gating (including `Delete without Trash`).
- **Additional gating & actions**: `New Folder with Selection` checks `can_remove`, `Quick preview` uses `preview::entry_supports_quick_preview`, and `Open file location` (`open-file-location`) is wired and localized across all 13 `data/locales/` catalogs.
- **Separate open issues**: `Remove from Recent` remains tracked in `BRW-NAV-03` and `Send to…` remains tracked in `OPS-XFR-10`.
