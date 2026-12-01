---
id: OPS-XFR-13
title: "New-item inline rename uses Initial::Stem instead of Initial::All"
status: fixed
severity: P3
area: operations
source_pass: pass1
category: "Parity Gap"
feature_nodes: [operations/create]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# OPS-XFR-13: New-item inline rename uses `Initial::Stem` instead of `Initial::All`

## Summary

When creating a New Folder, New File, or New Folder with Selection, `strata-app` opens the inline rename editor with `Initial::Stem` rather than `Initial::All`, even though `strata-components` explicitly provides `Initial::All` for newly created items. If a localized default filename (or future default template) contains a `.`, only the prefix before `.` is selected instead of the entire default name.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified in `crates/strata-app/src/columns/editing.rs:38`, `crates/strata-app/src/single/mod.rs:704, 715` (all three call `RenameState::begin(..., Initial::Stem)` unconditionally) and `crates/strata-app/src/rename.rs:215-232, 276-284` (`view.editing.begin` accepts only `(depth, id)` and has no `Initial` parameter). `Initial::All` (`crates/strata-components/src/rename/stem.rs:8-24`) has zero callers in `crates/strata-app`.

## Reproduction Steps

1. Run Strata in a locale whose translated default new-file or new-folder name contains a period (or test `rename::begin_new_item` with a newly created file named `untitled.txt`).
2. Create a new item (`Ctrl+Shift+N` or **New File**).
3. Inspect the initial selection range in `app.rename.state.edit`.
4. Observe that only the stem before `.` is selected rather than the full default name.

## Expected vs Actual

- **Expected**: Per `operations/create` (`main` `src/ui/browser/inline_edit/new_entry.rs`), the inline rename editor for a newly created item opens with the entire default name selected (`Initial::All`) so typing replaces it completely, while renaming an existing file (`F2`) selects only the stem (`Initial::Stem`).
- **Actual**: All view hosts (`columns/editing.rs:38` and `single/mod.rs:704, 715`) hardcode `Initial::Stem` for every rename, including newly created items.

## Root Cause

- `crates/strata-app/src/columns/editing.rs:28-44` (`Columns::begin_rename`) hardcodes `Initial::Stem` at line `38`.
- `crates/strata-app/src/single/mod.rs:695-718` (`begin_rename`) hardcodes `Initial::Stem` at lines `704` and `715`.
- `crates/strata-app/src/rename.rs:215-232, 276-284` never passes `Initial` (`Initial::All` for `begin_new_item`, `Initial::Stem` for existing items) through `view.editing.begin`.

## Proposed Fix

- Add an `initial: Initial` parameter to `view.editing.begin` (`Columns::begin_rename` and `single::begin_rename`), passing `Initial::All` from `rename::begin_new_item` (`crates/strata-app/src/rename.rs:276-284`) and `Initial::Stem` from `begin_focused` / `begin_on` / `advance`.
- Add a unit test in `crates/strata-app/src/new_item/tests.rs` or `crates/strata-app/src/rename/tests.rs` verifying that `begin_new_item` on a dotted default name selects the entire name (`0..len`) while `begin_focused` selects only the stem.

## Resolution

- Added `RenameStart<'a>` carrying `initial: Initial` to `slots::Editing::begin` and plumbed it through `Columns::begin_rename` (`crates/strata-app/src/columns/editing.rs`) and `single::begin_rename` (`crates/strata-app/src/single/mod.rs`, covering both normal and filtered panes for List and Icons views).
- Updated `crates/strata-app/src/rename.rs` so `begin_new_item` passes `Initial::All` while `begin_focused`, `begin_on`, and `advance` pass `Initial::Stem`.
- Added behavioral regression coverage in `crates/strata-app/src/rename/tests.rs` verifying full-name selection for `begin_new_item` and stem-only selection for `F2` across Columns, List, and Icons in both normal and filtered listings.
