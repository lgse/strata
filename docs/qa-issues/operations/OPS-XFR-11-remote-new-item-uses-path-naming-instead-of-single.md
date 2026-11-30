---
id: OPS-XFR-11
title: "New Folder / New File in remote folders uses Naming::NewItem instead of Naming::Single"
status: fixed
severity: P2
area: operations
source_pass: pass1
category: "Rune Bug"
feature_nodes: [operations/create, operations/rename/typed-paths]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# OPS-XFR-11: New Folder / New File in remote folders uses `Naming::NewItem` instead of `Naming::Single`

## Summary

Creating a New Folder or New File inside a remote directory (`smb://`, `sftp://`, `admin://`) opens the inline rename editor with `Naming::NewItem` instead of clamping to `Naming::Single`. Typing a slash such as `a/b` or `docs/` displays no inline `"Names cannot contain /"` error; pressing `Enter` instead dispatches the local-only `place_entry` path and fails with an error dialog.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified in `crates/strata-app/src/new_item.rs:264-268` (sets `Naming::NewItem` whenever `move_sources.is_empty()` without checking `parent.native_path()`) and `crates/strata-app/src/rename.rs:215-232, 276-284, 293-313` (`open` stores the caller-provided `naming` verbatim without clamping non-native locations to `Naming::Single`, unlike `naming_of` at lines `208-213`).

## Reproduction Steps

1. Open a writable remote folder (`sftp://` or `smb://`) in Strata.
2. Trigger **New Folder** (`Ctrl+Shift+N`) or **New File**.
3. While the inline rename field is open on the newly created item, type `a/b` or `docs/`.
4. Observe that no inline validation message (`"Names cannot contain /"`) appears, and pressing `Enter` attempts a typed-path placement that fails with an error dialog.

## Expected vs Actual

- **Expected**: In `main` (`src/ui/collection_edit.rs:233-237`), even though `new_entry.rs:282-286` passes `Naming::NewItem`, `collection_edit.rs` clamps `naming` to `Naming::Single` whenever `entry.location.native_path().is_none()`. Typing `/` immediately shows `"Names cannot contain /"` inline and refuses submission (keeping the default name on Enter).
- **Actual**: `crates/strata-app/src/rename.rs:215-232` stores `Naming::NewItem` directly on remote entries; `wanted()` (`rename.rs:299`) parses `TypedPath` and dispatches `Wanted::Path` → `app.browser.place_entry(...)`, which fails on non-local locations.

## Root Cause

- `crates/strata-app/src/new_item.rs:264-268` chooses `Naming::NewItem` based only on `move_sources.is_empty()`, ignoring whether `parent.native_path().is_some()`.
- `crates/strata-app/src/rename.rs:215-232` (`open`) accepts `naming: Naming` from `begin_new_item` (`rename.rs:276-284`) and stores it directly in `Editing { naming, .. }` without clamping non-native entries to `Naming::Single` (in contrast to `main/src/ui/collection_edit.rs:233-237`).

## Proposed Fix

- Clamp `naming` inside `rename::open` at `crates/strata-app/src/rename.rs:215-232`:
  ```rust
  let naming = if entry.location.native_path().is_some() {
      naming
  } else {
      Naming::Single
  };
  ```
- Add a unit test in `crates/strata-app/src/rename/tests.rs` verifying that `begin_new_item` with `Naming::NewItem` on an `smb://` or `sftp://` entry flags `a/b` and `docs/` inline with `"Names cannot contain /"` and does not dispatch `place_entry`.

## Resolution

- Clamped `naming` to `Naming::Single` inside `rename::open` (`crates/strata-app/src/rename.rs`) whenever `entry.location.native_path().is_none()`, matching `main`'s `src/ui/collection_edit.rs` so remote (`sftp://`, `smb://`, `admin://`) new items and recovered leftovers validate as single basenames and never dispatch local-only `place_entry`.
- Added offscreen behavioral tests in `crates/strata-app/src/rename/tests.rs` verifying that `begin_new_item` on `sftp://`, `smb://`, and `admin://` entries flags `a/b` and `docs/` inline with `"Names cannot contain /"`, refuses submission on `Enter` without dispatching `place_entry`, still renames valid single basenames, and preserves typed-path placement (`a/b`, `docs/`) for local new items.
