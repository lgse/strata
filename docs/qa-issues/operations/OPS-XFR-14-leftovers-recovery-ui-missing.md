---
id: OPS-XFR-14
title: "Entire Leftovers recovery UI (header button, 15 s dock card, context-menu Restore, review dialog) is missing"
status: fixed
severity: P1
area: operations
source_pass: pass1
category: "Parity Gap"
feature_nodes: [operations/filesystem-compatibility/leftovers]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# OPS-XFR-14: Entire Leftovers recovery UI (header button, 15 s dock card, context-menu Restore, review dialog) is missing

## Summary

Although the `strata-fs` backend for interrupted-operation leftovers (`.strata-originals-*`, `.strata-merge-*`, `.strata-copy-*`, `.strata-extraction-*`) is present in `strata-next`, none of the user-facing recovery UI has been ported to `strata-app` or `strata-components`. Users who experience a crash, kill, or USB unplug during a non-Trash Replace or Merge have no pane-header indicator, no 15-second dock card, no context-menu `Restore` action, and no Leftovers Review dialog.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Reproduced live in `ver-ops-xfr` on Rune `81d3d067`: opening `fs_edge/` containing `.strata-originals-11111111-2222-3333-4444-555555555555/orig.txt` rendered only `Refresh (F5)`, `Ascending`, `Choose sort field`, `Filter this pane`, and `Close this pane` in the pane header (no `"Items left by an interrupted operation"` button) and no dock card. Showing hidden files (`Ctrl+H`) and right-clicking `.strata-originals-11111111-2222-3333-4444-555555555555` offered no `Restore` item.
  - Verified in source: `crates/strata-app/src/slots/inbox.rs:87` classifies `BrowserEvent::LeftoverReviewRequested` as an outcome event, but zero UI modules in `crates/strata-app/src/` handle it or render leftover indicators.

## Reproduction Steps

1. Create a folder `fs_edge` containing a leftover directory `.strata-originals-11111111-2222-3333-4444-555555555555/orig.txt`.
2. Open `fs_edge` in Strata and inspect the pane header and Progress Dock:
   ```json
   {"select":{"entry":"fs_edge"}}
   {"wait":{"entries":{"contains":["bad\ufffdname.txt"]},"dir":"fs_edge"},"message":"fs_edge loaded"}
   {"query":"tree"}
   ```
3. Toggle hidden files (`Ctrl+H`), select `.strata-originals-11111111-2222-3333-4444-555555555555`, and open its context menu:
   ```json
   {"key":"ctrl+h"}
   {"sleep":300}
   {"select":{"entry":".strata-originals-11111111-2222-3333-4444-555555555555","dir":"fs_edge"}}
   {"click":{"entry":".strata-originals-11111111-2222-3333-4444-555555555555","dir":"fs_edge"},"button":3}
   {"query":"state"}
   ```
4. Observe that no header leftovers button, no 15-second dock notice, and no `Restore` context-menu action exist.

## Expected vs Actual

- **Expected** (`main` `src/ui/browser/leftovers.rs`, `src/ui/browser/context_menu/item_menu.rs:529-534`, `crates/strata-fs/src/app/browser/leftovers.rs`):
  - Columns, List, and Icons pane headers display an `"Items left by an interrupted operation"` button whenever the displayed folder contains recoverable leftovers.
  - Entering a folder with recoverable originals posts a once-per-session 15-second Progress Dock card (`"“%{folder}” holds originals that an interrupted operation set aside."`) with a `Review` action.
  - With hidden files shown, right-clicking an eligible leftover row offers a `Restore` action.
  - Clicking the header button or dock `Review` opens the Leftovers Review dialog listing kind, contents, date, hidden name, and `Restore` / `Show` / `Delete…` buttons (and triggers `"Recovered item"` inline rename for flat legacy hidden names).
- **Actual**: `BrowserEvent::LeftoverReviewRequested` is classified in `slots/inbox.rs:87` and never handled; no header button, dock card, context-menu `Restore`, or review dialog exists anywhere in `strata-app` or `strata-components`.

## Root Cause

- `crates/strata-fs/src/adapters/local_operations/leftovers.rs` and `crates/strata-fs/src/app/browser/leftovers.rs` are already ported intact, and `crates/strata-app/src/slots/inbox.rs:87` routes `BrowserEvent::LeftoverReviewRequested` as an outcome event.
- However, `main`'s `src/ui/browser/leftovers.rs` was never ported to `crates/strata-app/src/`, `pane_header/actions.rs` has no leftover button slot, `menus.rs` has no leftover `Restore` entry, and `transfer::show_notice` is never invoked for folder leftovers.

## Proposed Fix

- Port `main`'s `src/ui/browser/leftovers.rs` to `crates/strata-app/src/leftovers.rs`, handling `BrowserEvent::LeftoverReviewRequested` and column leftover state.
- Add the `"Items left by an interrupted operation"` button to `crates/strata-app/src/pane_header/actions.rs` (for Columns, List, and Icons).
- Post the once-per-session 15-second dock card with a `Review` callback via `transfer::show_notice` when opening a folder with recoverable originals.
- Add `Restore` to `crates/strata-app/src/menus.rs` for eligible hidden leftover rows, and build the Leftovers Review `StrataDialog` with `Restore`, `Show`, and `Delete…` controls plus `"Recovered item"` inline-rename support.
- Verify against all probes in `qa/sweeps/operations.md` (`operations/filesystem-compatibility/leftovers`) and add unit/offscreen tests in `crates/strata-app/src/leftovers/tests.rs`.

## Resolution

- Added `crates/strata-app/src/leftovers/` (`mod.rs`, `dialog.rs`, `text.rs`, `tests.rs`) handling `BrowserEvent::LeftoverReviewRequested`, `BrowserEvent::LeftoversChanged`, the Leftovers Review `StrataDialog` (kind, full modified date, contents/status, hidden disk name, `Restore`, `Show`, `Delete…`), and `"Recovered item"` inline rename for legacy flat hidden names.
- Extended `strata-components::progress_dock` (`NoticeCard`, `DockIntent::Action`, and focus-pausing on ended cards) and `strata-app::transfer::show_notice_card` to post the once-per-session 15-second Progress Dock card with a working `Review` action button.
- Added the `"Items left by an interrupted operation"` pane-header button in `crates/strata-app/src/pane_header/` for Columns, List, and Icons (hidden in chooser mode, Trash, Recent, and while an operation touches the folder).
- Wired context-menu `Restore` in `crates/strata-app/src/menus.rs` and `crates/strata-app/src/trash/restore.rs` for eligible hidden leftover rows when hidden files are shown, and ported all 24 leftover UI strings across all 13 locales under `data/locales/`.
