---
id: OPS-XFR-06
title: "Copy and cut row marks and cut-matching are not shared across Strata windows"
status: fixed
severity: P1
area: operations
source_pass: pass1
category: "Parity Gap"
feature_nodes: [operations/clipboard]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# OPS-XFR-06: Copy and cut row marks and cut-matching are not shared across Strata windows

## Summary

Cutting or copying files in one Strata window only marks rows (scissors + 65% opacity for cut, copy badge for copy) inside that window. Sibling Strata windows render no copy/cut marks on matching rows or `Ctrl+F` search results, `clipboard::is_cut_match` checks only the local window's empty `cut` vector, and `clipboard::unyank` in another window fails to clear the originating window's marks or clipboard offer.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified in `crates/strata-app/src/clipboard.rs:53-66, 82-100, 317-340, 408-411, 577-601` and `crates/strata-app/src/clipboard/peers.rs:14-121`. `Clipboard` is `Scope::Window` with per-window `copied`/`cut`/`copied_ids`/`cut_ids`; `Change::Holding` at lines `331-340` updates only `has_files` and `has_image`, never syncing marks to sibling windows.

## Reproduction Steps

1. Open two Strata windows (Window A and Window B) viewing the same directory containing `notes.txt`.
2. In Window A, select `notes.txt` and press `Ctrl+X` (Cut) or `Ctrl+C` (Copy).
3. Observe `notes.txt` in Window B (and in `Ctrl+F` search results in Window B).
4. In 10xer mode, press `u` (unyank) in Window B and observe whether Window A's cut/copy marks and clipboard offer clear.

## Expected vs Actual

- **Expected**: In `main` (`src/ui/browser/clipboard.rs:949-1085`), `shared_copy_locations` and `shared_cut_locations` are process-wide and broadcast to every open Strata window, so copy/cut row marks appear immediately in all windows, `is_cut_match` consults the process-wide cut list, and clearing/pasting clears marks across every window.
- **Actual**:
  1. Window B never displays scissors/dimming or copy icons for items cut/copied in Window A.
  2. `clipboard::is_cut_match` (`crates/strata-app/src/clipboard.rs:409-411`) reads only `app.clipboard.cut`, returning `false` in Window B when Window A owns the cut.
  3. `clipboard::unyank` (`crates/strata-app/src/clipboard.rs:577-580`) only clears the invoking window's local marks and offer, leaving Window A's owned offer and marks intact.

## Root Cause

- `crates/strata-app/src/clipboard.rs:53-66, 84` stores `copied`, `cut`, `copied_ids`, and `cut_ids` per-window (`Scope::Window`).
- `copy_entries` (`clipboard.rs:582-589`) and `cut_entries` (`clipboard.rs:591-601`) call `app.clipboard.set_marks(...)` only on the originating window without broadcasting to sibling windows registered in `peers::WINDOWS` (`crates/strata-app/src/clipboard/peers.rs:14-19`).
- When sibling windows receive `Change::Holding` (`clipboard.rs:331-340`), they only update `has_files` and `has_image`.

## Proposed Fix

- Move the active process-wide `(CopyId, copied: Vec<Location>, cut: Vec<Location>)` state into thread-local storage in `crates/strata-app/src/clipboard/peers.rs` (alongside existing `WINDOWS` and `ORPHANED_CUT`).
- Broadcast mark sync updates through `WINDOWS` whenever copy, cut, unyank, external clipboard loss, or cut reconciliation runs, recomputing each window's `copied_ids` / `cut_ids` via its own `Ids`.
- Have `clipboard::is_cut_match` read the shared process-wide cut list and have `clipboard::unyank` clear the active shared offer across all windows.
- Add a two-window regression test in `crates/strata-app/src/clipboard/tests.rs` verifying cut/copy in Window A sets `clipboard::marks` in Window B, `is_cut_match` returns `true` in Window B, and pasting or unyanking in Window B clears marks in both windows.

## Resolution

- Moved the active process-wide `(Option<CopyId>, copied, cut)` clipboard state and unattached fallback file offer into thread-local storage in `crates/strata-app/src/clipboard/peers.rs`, replacing per-window `copied`/`cut` vectors and separate `ORPHANED_CUT` tracking.
- Broadcast mark and offer updates across all live windows registered in `peers::WINDOWS` on copy, cut, unyank, text write, external clipboard loss, and cut reconciliation, recomputing each window's `copied_ids`/`cut_ids` via its own `Ids` and initializing newly opened windows from the shared state.
- Updated `clipboard::is_cut_match` to consult the shared cut list and `clipboard::unyank` to clear the active shared file offer and marks across every open window, resetting shared state when the last window closes.
- Added multi-window headless regression tests in `crates/strata-app/src/clipboard/tests.rs` covering cross-window copy/cut marks, `Ctrl+F` search result marks, newly opened windows, `is_cut_match`, cross-window `unyank`, pasting after the originating window closes, external clipboard loss/replacement, and last-window cleanup.
