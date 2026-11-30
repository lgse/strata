---
id: OPS-DND-12
title: "size_in_background recursively walks directories for Kind::Trash confirmations and delays symlink sizing"
status: fixed
severity: P2
area: operations
source_pass: pass1
category: "Rune Bug"
feature_nodes: [operations/trash]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# OPS-DND-12: size_in_background recursively walks directories for Kind::Trash confirmations and delays symlink sizing

## Summary

When 10xer's `d` opens a `"Move N items to Trash?"` (`Kind::Trash`) confirmation for a selection containing both a file symlink (`FileSymbolicLink`) and one or more directories, `size_in_background` unconditionally runs `sizes::aggregate_directory_summary(&entries, ...)`, performing a full recursive tree walk (up to 64 levels / 5 minutes of I/O) even though `Kind::Trash` discards the resulting subtitle. Moreover, symlink sizes are buffered in a `Vec` and applied only after the entire recursive walk completes, leaving symlink rows stuck on `"—"` during the walk.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `crates/strata-app/src/trash/dialog.rs:62-69`: `Confirm::needs_size_task()` returns `true` for `Kind::Trash` whenever any of the first 50 entries is `EntryKind::FileSymbolicLink`.
  - `crates/strata-app/src/trash.rs:433-468`: `size_in_background` unconditionally calls `sizes::aggregate_directory_summary(&entries, |index, size| links.push((index, size_text(size))))` (line `442`), discards `subtitle` at line `456` (`if confirm.kind != Kind::Trash`), and only updates `confirm.metadata` from `links` at lines `460-464` after the full walk finishes.

## Reproduction Steps

1. Create a folder containing a large directory tree (e.g., tens of thousands of files) alongside a symbolic link pointing to a regular file (`ln -s target.txt link.txt`).
2. Enable 10xer mode (`Ctrl+Shift+M`), select both the large directory and `link.txt`, and press `d` to open `"Move 2 items to Trash?"` (`Kind::Trash`).
3. Observe unnecessary disk I/O walking the entire large directory even though `"Move 2 items to Trash?"` shows no total size subtitle, and observe `link.txt`'s size cell remains `"—"` until the entire directory walk completes.

## Expected vs Actual

- **Expected**: On `main` (`src/ui/browser/trash/delete_dialog.rs:475-504`, `size_visible_file_links`), `Kind::Trash` confirmations never recursively walk directories — they only `stat` up to 50 visible `FileSymbolicLink` entries and update each row incrementally as soon as its target size resolves.
- **Actual**: `size_in_background` runs `aggregate_directory_summary` over every selected directory and withholds all symlink sizes until the entire walk finishes.

## Root Cause

- `crates/strata-app/src/trash.rs:427,433-468`: `size_in_background` does not receive `kind: Kind`, always invokes `sizes::aggregate_directory_summary(&entries, ...)`, and buffers link sizes into `let mut links = Vec::new()` instead of publishing each resolved link size immediately through `later.then(...)`.

## Proposed Fix

1. Pass `kind: Kind` into `size_in_background` in `crates/strata-app/src/trash.rs:427,433`.
2. When `kind == Kind::Trash`, stat only `entries.iter().take(MAX_ROWS)` entries where `entry.kind == EntryKind::FileSymbolicLink` without walking any directories (mirroring `main`'s `size_visible_file_links`).
3. Publish each resolved file-symlink size incrementally via `later.then(...)` (checked against `confirm.generation`) in both `Kind::Trash` and permanent-delete paths so rows update immediately rather than waiting for directory walks to complete.
4. Add a unit test in `crates/strata-app/src/trash/tests.rs` selecting a file symlink + directory under `Kind::Trash` confirming symlink size resolves without walking the directory.

## Resolution

Passed `Kind` into `size_in_background` (via `SizeRequest`) in `crates/strata-app/src/trash.rs` and added `sizes::size_visible_file_links` in `crates/strata-app/src/trash/sizes.rs`. `Kind::Trash` confirmations now stat only visible `FileSymbolicLink` entries up to `MAX_ROWS` without walking directories, and both `Kind::Trash` and permanent-delete paths publish each resolved symlink size incrementally via `later.then(...)` guarded by the active confirmation's open state and generation. Added behavioral regression tests in `crates/strata-app/src/trash/tests.rs`.
