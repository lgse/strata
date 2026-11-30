---
id: BRW-VIEW-19
title: "Per-folder sort & icon-size settings are completely unwired from file operations"
status: fixed
severity: P1
area: browser
source_pass: pass1
category: "Parity Gap"
feature_nodes: [browser/view-modes/folder-views]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# BRW-VIEW-19: Per-folder sort & icon-size settings are completely unwired from file operations

## Summary

In `main`, per-folder sort orders and Icons thumbnail sizes stored in `folder-views.toml` automatically follow folder renames, moves, undo/redo, and merges, are removed on Trash or permanent deletion, are restored on Put back / undo (using session trash identity tracking), and are pruned when opening a deleted local folder. In `strata-next`, although `strata-desktop` already implements `FolderViews::relocate`, `take_within`, `put_back`, and `may_forget`, `strata-app` wires only `item_customizations` and has zero callers for any of those `FolderViews` lifecycle methods — causing every rename, move, trash, restore, or delete to silently lose or orphan per-folder view settings.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified at `8c235cb5c`:
  - `crates/strata-app/src/shell.rs:166-226` (`follow_item_customizations`): handles `BrowserEvent::ItemRelocated`, `ItemRemoved`, and `ItemRestored`, updating ONLY `item_customizations` and `trashed_customizations`.
  - `crates/strata-desktop/src/settings/folder_views.rs:156, 259-319` defines `relocate`, `take_within`, `put_back`, and `may_forget`, yet searching `crates/strata-app/src/` confirms zero production calls to any of them (and no `TrashedFolderViews` session cache on `Window`).

## Reproduction Steps

1. Open a local folder `alpha/`, change its per-folder sort order (e.g., **Size** descending) and Icons thumbnail size (e.g., `128 px`).
2. Navigate to its parent and rename `alpha` → `beta` (or move `alpha` into another folder).
3. Enter `beta/`.
4. Observe that `beta/` resets to the default sort order and thumbnail size, while the orphaned `alpha/` entry remains behind in `folder-views.toml`.
5. Repeat with Trash → Put back / Undo: the trashed folder's sort and thumbnail size are never restored.

## Expected vs Actual

- **Expected** (`main` `src/ui/browser/events.rs:169-184`, `src/ui/preferences/folder_view_settings.rs:323-402`):
  - Renames, moves, merges, and undo/redo relocate `FolderViews` entries from `from` to `to`.
  - Trash / permanent deletion drops entries (parking trashed entries in a session cache keyed by `TrashIdentity` for vfat/exFAT support).
  - Put back / undo restores parked `FolderViews` entries.
  - Opening a deleted local folder prunes its stale `folder-views.toml` entry.
- **Actual**: None of these file-operation events touch `FolderViews`; per-folder sorts and icon sizes are silently lost or orphaned on every rename, move, merge, trash, restore, or delete.

## Root Cause

- `crates/strata-app/src/shell.rs:166-226`: `follow_item_customizations` only updates `settings` (`item_customizations`) and omits parallel `folder_views` updates.
- `crates/strata-app/src/folder_views.rs`: lacks wrappers calling `FolderViews::relocate`, `take_within`, `put_back`, and `may_forget` (and `Window` lacks a `TrashedFolderViews` session map).
- Reference in `main`: `src/ui/browser/events.rs:169-184`, `src/ui/preferences/folder_view_settings.rs:323-402`.

## Proposed Fix

- Add a `trashed_folder_views` session table on `Window` alongside `trashed_customizations`.
- In `crates/strata-app/src/shell.rs` (and `folder_views.rs`), wire `BrowserEvent::ItemRelocated`, `ItemRemoved`, `ItemRestored`, and missing-local-folder `LoadFailed` events to `FolderViews::relocate`, `take_within` + trash cache, `put_back`, and `may_forget` + `probes::folder_was_deleted`, bumping `folder_views` revision and persisting changes.
- Port `main`'s `relocations.rs` tests into `crates/strata-app/src/folder_views/tests.rs`.

## Resolution

- Added process-shared `TrashedValues<TakenViews>` session storage to `folder_views::Shared` (`crates/strata-app/src/folder_views.rs`) with `ItemIdentity` matching (including `InodeNumbers::Renewed` mounts) and bounded eviction.
- Added `folder_views::relocate`, `forget_within`, `restore`, and `forget_missing_folder` (running `probes::folder_was_deleted` off the UI thread after `FolderViews::may_forget`), bumping sort and view revisions, waking sibling windows, re-syncing open tabs/columns and live Icons thumbnail sizes, and scheduling `folder-views.toml` persistence.
- Wired `BrowserEvent::ItemRelocated`, `ItemRemoved`, `ItemRestored`, and `LoadFailed` into `folder_views` alongside `item_customizations` in `crates/strata-app/src/shell.rs`.
- Ported `main`'s `relocations.rs` coverage and added end-to-end rename, move, undo/redo, trash/restore across windows, permanent delete, and `LoadFailed` deleted-folder pruning tests in `crates/strata-app/src/folder_views/tests/relocations.rs`.
