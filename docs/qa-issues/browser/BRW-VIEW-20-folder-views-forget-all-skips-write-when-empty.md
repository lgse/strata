---
id: BRW-VIEW-20
title: "folder_views::forget_all skips writing to disk when in-memory views are empty"
status: fixed
severity: P2
area: browser
source_pass: pass1
category: "Rune Bug"
feature_nodes: [browser/view-modes/folder-views]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# BRW-VIEW-20: `folder_views::forget_all` skips writing to disk when in-memory views are empty

## Summary

In `main`, resetting/forgetting all saved per-folder views explicitly clears entries written by other Strata processes (such as a portal file chooser or another instance) that the current process has not merged into memory yet by returning `true` unconditionally so the `cleared` marker is always persisted to `folder-views.toml`. In `strata-next`, `folder_views::forget_all` returns `!views.is_empty()`, so if the current process's in-memory map is empty, no disk write is ever scheduled and unmerged entries on disk survive.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified in `crates/strata-app/src/folder_views.rs:282-294` at `8c235cb5c`:
  ```rust
  pub(crate) fn forget_all(app: &mut App, tx: &mut Tx) {
      change_sorts(
          app,
          |views| {
              let had = !views.is_empty();
              views.clear();
              had
          },
          tx,
      );
      ...
  }
  ```
  When `views` is empty in memory, `had == false`, causing `change_inner` to skip persisting `views.clear()`'s `cleared` marker to `folder-views.toml`.

## Reproduction Steps

1. Start Strata with an empty `folder-views.toml` (so this process has `views.is_empty() == true` in memory).
2. From another Strata process (e.g., portal file chooser or second instance), save a per-folder sort or thumbnail size to `folder-views.toml` on disk.
3. In the first process (before it merges disk changes), trigger **Forget all folder views** / reset all saved folder views.
4. Inspect `folder-views.toml` on disk: the entry written by the other process is still present because no write occurred.

## Expected vs Actual

- **Expected** (`main` `src/ui/preferences/folder_view_settings.rs:312-318`): `forget_all` always returns `true` after `views.clear()` so `FolderViews`'s `cleared` marker is written to disk, clearing unmerged entries saved by other processes.
- **Actual**: `forget_all` returns `had` (`!views.is_empty()`), skipping the disk write whenever the local in-memory `FolderViews` map is empty.

## Root Cause

- `crates/strata-app/src/folder_views.rs:285-289`: returns `had` instead of `true` from the `change_sorts` mutation closure.
- Reference in `main`: `src/ui/preferences/folder_view_settings.rs:312-318` (explicitly comments *"Also clears what another Strata process saved and this one has not merged yet"*).

## Proposed Fix

- In `crates/strata-app/src/folder_views.rs:285-289`, change the closure to:
  ```rust
  |views| {
      views.clear();
      true
  }
  ```
- Add a unit test in `crates/strata-app/src/folder_views/tests.rs` where an external write populates `folder-views.toml` while an empty store calls `forget_all`, asserting the disk file is cleared.

## Resolution

Updated `crates/strata-app/src/folder_views.rs::forget_all` to return `true` unconditionally after `views.clear()` (matching `main` and removing the redundant `sorts_moved()` call now covered by `change_sorts`), so `FolderViews`'s `cleared` marker is always scheduled and persisted to `folder-views.toml` even when the local in-memory map is empty. Added regression tests in `crates/strata-app/src/folder_views/tests.rs` covering both empty-in-memory external-write clearing and non-empty clearing.
