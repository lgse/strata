---
id: QA2-OPS-XFR-03
title: "Non-UTF-8 files created by Duplicate/Paste carry a spurious \" (invalid encoding)\" suffix until F5, and F2 pre-fills it into the extension"
status: fixed
severity: P2
area: operations
source_pass: pass2
category: "Main Bug (Still Present)"
feature_nodes: [operations/filesystem-compatibility, operations/rename, operations/clipboard]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-OPS-XFR-03: Non-UTF-8 files created by Duplicate/Paste carry a spurious `" (invalid encoding)"` suffix until `F5`, and `F2` pre-fills it into the extension

## Summary

Duplicating (`Ctrl+D`) or pasting a file with non-UTF-8 bytes in its filename inserts the newly created entry through GIO (`g_filename_display_name`), which appends `" (invalid encoding)"` to `display_name`, whereas native directory listings use `native_name.to_string_lossy()`. Pressing `F2` before refreshing (`F5`) pre-fills `" (invalid encoding)"` into the inline rename editor outside the selected stem, causing users who type a clean name and press `Enter` to silently corrupt the file's extension on disk to `.txt (invalid encoding)`.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Reproduced live in `ver-ops-xfr` on Rune `81d3d067` with `fs_edge/bad\xffname.txt`:
    - Initial native listing displays `"bad\ufffdname.txt"`.
    - After `Ctrl+D`: `"focused": "bad\ufffdname (1).txt (invalid encoding)"`.
    - After `F2`: `{"caret":12,"focused":true,"name":"Rename","selection":[0,12],"text":"bad\ufffdname (1).txt (invalid encoding)"}` (leaving `".txt (invalid encoding)"` unselected!).
    - After `Escape` + `F5`: `"focused": "bad\ufffdname (1).txt"`.
  - Verified in both `strata-next` (`8c235cb5c`) and `main` (`53fbf4034`): `crates/strata-fs/src/adapters/local_files/native.rs:39` (`native_name.to_string_lossy().into_owned()`) vs `crates/strata-fs/src/adapters/local_files.rs:270` (`info.display_name().to_string()`).

## Reproduction Steps

1. Create a non-UTF-8 filename in a directory `fs_edge/`:
   ```bash
   mkdir -p fs_edge && python3 -c 'open(b"fs_edge/bad\xffname.txt", "wb").write(b"x")'
   ```
2. Open `fs_edge`, duplicate `bad\ufffdname.txt` with `Ctrl+D`, press `F2`, then press `Escape` and `F5`:
   ```json
   {"select":{"entry":"fs_edge"}}
   {"wait":{"entries":{"contains":["bad\ufffdname.txt"]},"dir":"fs_edge"},"message":"fs_edge loaded"}
   {"select":{"entry":"bad\ufffdname.txt","dir":"fs_edge"}}
   {"key":"ctrl+d"}
   {"sleep":400}
   {"query":"state"}
   {"key":"F2"}
   {"wait":{"field":{"focused":true}},"message":"rename opened"}
   {"query":"state"}
   {"key":"Escape"}
   {"key":"F5"}
   {"sleep":400}
   {"query":"state"}
   ```
3. Observe `"bad\ufffdname (1).txt (invalid encoding)"` in the listing and rename editor before `F5`, and `"bad\ufffdname (1).txt"` after `F5`.

## Expected vs Actual

- **Expected**: Native directory loads and GIO-derived entry updates compute `display_name` consistently (without GLib's `" (invalid encoding)"` suffix leaking into the editable filename), and `F2` inline rename never pre-fills `" (invalid encoding)"` into the text field.
- **Actual**: GIO-backed incremental inserts (`local_files.rs:270`) populate `display_name` via `gio::FileInfo::display_name()` (`g_filename_display_name`), appending `" (invalid encoding)"` until the next full native reload (`F5`). Opening `F2` before `F5` leaves `".txt (invalid encoding)"` unselected, so typing a valid name renames the file on disk to `<typed>.txt (invalid encoding)`.

## Root Cause

- `crates/strata-fs/src/adapters/local_files/native.rs:36-41` constructs native directory entries with `display_name: native_name.to_string_lossy().into_owned()`.
- `crates/strata-fs/src/adapters/local_files.rs:266-271` constructs GIO-queried entries (used for incremental creation/monitor/transfer updates) with `display_name: info.display_name().to_string()`, which on Linux calls GLib's `g_filename_display_name()` and appends the localized `" (invalid encoding)"` suffix to non-UTF-8 basenames.
- Inline rename (`crates/strata-app/src/rename.rs` / `columns/editing.rs:38` / `single/mod.rs:704, 715`) pre-fills the editor from `entry.display_name` (the same mismatch exists in `main`'s `src/ui/collection_edit.rs:229`).

## Proposed Fix

- For local native entries in `crates/strata-fs/src/adapters/local_files.rs:270`, derive `display_name` from `native_name.to_string_lossy().into_owned()` when `location.native_path().is_some()` (keeping `info.display_name()` only for virtual/non-native locations like Trash or remote GVfs mounts where `display_name` is a virtual label).
- Ensure inline rename on local entries always initializes from `native_name.to_string_lossy()` rather than any synthetic display annotation.
- Add a unit test in `crates/strata-fs/src/adapters/local_files/tests.rs` asserting that `query_entry` and native directory enumeration produce identical `display_name` values (without `" (invalid encoding)"`) for a non-UTF-8 filename `bad\xffname.txt`.

## Resolution

- Updated `entry_from_info` in `crates/strata-fs/src/adapters/local_files.rs` to derive `display_name` from `native_name.to_string_lossy().into_owned()` for local native entries when `native_name` is non-empty, matching `local_files/native.rs` and avoiding GLib's `" (invalid encoding)"` suffix while preserving virtual `info.display_name()` values for non-native entries (such as Trash, remote GVfs shares, and virtual shortcuts).
- Updated inline rename initialization (`crates/strata-app/src/rename.rs`, `slots.rs`, `columns/editing.rs`, `columns/part.rs`, and `single/mod.rs`) to initialize local entries from `native_name.to_string_lossy()` while keeping `display_name` for virtual/remote entries.
- Added behavioral regression tests in `crates/strata-fs/src/adapters/local_files/tests/enumeration.rs` and `crates/strata-app/src/rename/tests.rs` covering non-UTF-8 `query_file_entry` parity, `Ctrl+D` -> `F2` -> `Enter` end-to-end rename, empty-name fallback, and virtual display-name preservation.
