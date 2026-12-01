---
id: OPS-XFR-20
title: "Ctrl+Z / Ctrl+Shift+Z blocked in 10xer-mode file chooser"
status: wontfix
severity: P3
area: operations
source_pass: pass1
category: "Parity Gap"
feature_nodes: [operations/undo]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# OPS-XFR-20: `Ctrl+Z` / `Ctrl+Shift+Z` blocked in 10xer-mode file chooser

## Summary

`Ctrl+Z` (Undo) and `Ctrl+Shift+Z` (Redo) are unconditionally refused inside file choosers in `strata-next` — including 10xer-mode choosers where `main` permits Undo/Redo. Users who create a New Folder, rename a file, or trash an item inside a 10xer-mode file chooser cannot undo or redo that action.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified in `crates/strata-app/src/chooser/keys.rs:30-81` (`UNDO` and `REDO` are listed in `NOT_IN_CHOOSER` at lines `35-36`, and `declines_key` at lines `67-73` blocks them because `undo::ACTIONS` in `crates/strata-app/src/undo.rs:52-63` is not registered in a stage allowed by `reached_from_chooser`).

## Reproduction Steps

1. Enable 10xer mode (`tenxer_mode = true`) and open a Strata file chooser (portal `OpenFile` / `SaveFile` or floating destination chooser).
2. Create a folder (`Ctrl+Shift+N`) or rename an entry (`F2`) inside the chooser.
3. Press `Ctrl+Z` (or 10xer undo shortcut) to undo the operation.
4. Observe that `chooser::keys::declines_key` blocks `UNDO` / `REDO` and nothing happens.

## Expected vs Actual

- **Expected**: In `main` (`src/ui/window/keyboard/chooser.rs:27-46`, `src/ui/window/keyboard/commands.rs:179-184`), 10xer-mode file choosers route through `Dispatcher` where `chooser.rs` does **not** refuse `UNDO`/`REDO`, so `undo_last_operation`/`redo_last_operation` executes (and `qa/sweeps/operations.md:392` expects Undo/Redo recovery inside choosers after New Folder/Rename/Trash).
- **Actual**: `crates/strata-app/src/chooser/keys.rs:35-36` puts `UNDO` and `REDO` in `NOT_IN_CHOOSER`, blocking them in both default and 10xer file choosers.

## Root Cause

- `crates/strata-app/src/chooser/keys.rs:30-65` includes `UNDO` (line `35`) and `REDO` (line `36`) in `NOT_IN_CHOOSER`.
- `crates/strata-app/src/chooser/keys.rs:67-81` (`declines_key` / `reached_from_chooser`) only exempts `Stage::RenameTab`, `Stage::TenxerKeys`, and (in 10xer mode) `Stage::InputOwner`, so `undo::ACTIONS` (`crates/strata-app/src/undo.rs:52-63`) is rejected whenever `app.chooser.is_active()`.

## Proposed Fix

- Remove `UNDO` and `REDO` from `NOT_IN_CHOOSER` in `crates/strata-app/src/chooser/keys.rs:35-36` (allowing Undo/Redo in file choosers after Rename, New Folder, or Trash, or at minimum permitting them in 10xer mode to match `main` while confirming policy for default-mode choosers per `qa/sweeps/operations.md:392`).
- Note that when focus is in the chooser's `Name` text input, standard text-input undo must continue to take precedence over filesystem undo.
- Add a chooser unit test in `crates/strata-app/src/chooser/tests.rs` verifying `UNDO` / `REDO` works after renaming or creating a folder inside a 10xer-mode chooser.

## Resolution

- Closed as `wontfix` (not a parity bug): `upstream/main` intentionally keeps window-wide `UNDO` / `REDO` stages out of file choosers in both default mode and 10xer mode (`lgse/strata#1311`).
- Ground truth on `upstream/main`:
  - `src/ui/chooser/shortcuts.rs:18-75` (`PRESSED_STAGES` and `NAVIGATION_STAGES`) has no undo or redo stage; remaining `Ctrl` shortcuts fall through `control_keeps_key` (`src/ui/chooser/shortcuts/commands.rs:263-273`) to GTK widgets rather than filesystem undo/redo.
  - `src/ui/window/keyboard.rs:387-409` (`Dispatcher::handle_chooser_key`) only invokes `rename_tab`, `input_owner` (in 10xer mode), and `tenxer_keys`; it never reaches `Dispatcher::text_input` (`src/ui/window/keyboard/commands.rs:179-184`), where `UNDO` and `REDO` live, and `tenxer_keys` does not handle `UNDO` or `REDO`.
  - `src/ui/shortcut_reference.rs:1150-1190` (`chooser_files`) intentionally omits `UNDO` and `REDO` from the chooser's F1 shortcut reference in 10xer mode (mirrored by `crates/strata-app/src/shortcuts/tenxer.rs:575-615`).
- `strata-next` matches `upstream/main` intentionally: commit `48d8a3d13` (*"fix(chooser): hold a 10xer chooser's keys to gtk's chooser handling"*) aligned chooser stage filtering (`crates/strata-app/src/chooser/keys.rs:30-82`) to `Dispatcher::handle_chooser_key` and pinned it in `crates/strata-app/src/qa/tests/floating/tenxer.rs:126-148` (`the_window_s_commands_leave_a_tenxer_chooser_open`).
