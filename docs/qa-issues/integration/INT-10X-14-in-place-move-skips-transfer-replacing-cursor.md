---
id: INT-10X-14
title: "M (in-place move) does not use Browser::transfer_replacing_cursor"
status: fixed
severity: P2
area: integration
source_pass: pass1
category: "Parity Gap"
feature_nodes: [integration/10xer-mode/file-verbs]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# INT-10X-14: `M` (in-place move) does not use `Browser::transfer_replacing_cursor`

## Summary

In `main`, executing an in-place move via 10xer `M` (`move to ›`) uses `Browser::transfer_replacing_cursor` so that once the moved item(s) leave the listing, the adjacent item receives cursor-only focus without accidentally joining the selection fill. In `strata-next`, `transfer/tenxer.rs` routes `M` through `begin_transfer_request` → `app.browser.transfer(...)`, leaving `Browser::transfer_replacing_cursor` with zero callers in `strata-app`.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `crates/strata-app/src/transfer/tenxer.rs:32-43` (`start_in_place_transfer`) constructs a plain `TransferRequest::new(destination, sources, move_sources).revealing(false).focusing(ConflictFocus::KeepBoth)` with no `replace_cursor` option.
  - `crates/strata-app/src/transfer/collisions.rs:203` always invokes `app.browser.transfer(...)`; `Browser::transfer_replacing_cursor` in `strata-fs` has zero callers across `crates/strata-app/src/`.

## Reproduction Steps

1. Open a folder with multiple files (`alpha.txt`, `beta.txt`, `gamma.txt`) and a subfolder `dest/` in 10xer mode with cursor-only focus on `alpha.txt` (`selected = []`).
2. Press `M`, type `dest/`, and press `Return` to move `alpha.txt` into `dest/`.
3. Observe how cursor and selection settle on `beta.txt` after `alpha.txt` is removed from the source listing (uses generic `Browser::transfer` instead of `Browser::transfer_replacing_cursor`).

## Expected vs Actual

- **Expected**: Matching `main` (`src/ui/browser/file_commands.rs:768`), 10xer `M` moves invoke `Browser::transfer_replacing_cursor` so the surviving neighbor cleanly takes cursor-only focus without entering the selection fill.
- **Actual**: `M` calls `Browser::transfer`, bypassing `Browser::transfer_replacing_cursor` entirely.

## Root Cause

- `crates/strata-app/src/transfer/tenxer.rs:32-43` (`start_in_place_transfer`) passes a standard `TransferRequest` into `begin_transfer_request`.
- `TransferRequest` carries no `replace_cursor: bool` flag, and `crates/strata-app/src/transfer/collisions.rs:203` unconditionally calls `app.browser.transfer(...)`.
- Reference `main`: `src/ui/browser/file_commands.rs:768`.

## Proposed Fix

- Add a `replace_cursor: bool` field (default `false`, builder `.replacing_cursor(bool)`) to `TransferRequest` in `crates/strata-app/src/transfer/`.
- Set `.replacing_cursor(move_sources)` in `crates/strata-app/src/transfer/tenxer.rs::start_in_place_transfer`.
- In `crates/strata-app/src/transfer/collisions.rs:203`, dispatch to `app.browser.transfer_replacing_cursor(...)` when `request.replace_cursor` is true.
- Add an offscreen test moving the focused entry with `M` and verifying the replacement item receives cursor-only focus (not selected into fill).

## Resolution

- Added `replace_cursor: bool` (default `false`, builder `.replacing_cursor(bool)`) to `TransferRequest` and threaded it through `PreparingKey` and `TransferPlan` in `crates/strata-app/src/transfer.rs` and `crates/strata-app/src/transfer/collisions.rs`.
- Set `.replacing_cursor(move_sources)` in `crates/strata-app/src/transfer/tenxer.rs::start_in_place_transfer` and dispatched to `Browser::transfer_replacing_cursor` in `collisions::start_resolved_transfer` when `plan.replace_cursor` is true.
- Wired `Browser::set_preserve_fill_on_removal(tenxer_mode)` at browser creation and on live 10xer mode changes (`shell.rs`, `shell/preferences.rs`, `tenxer.rs`), matching `main` so surviving neighbors receive cursor-only focus without entering the selection fill.
- Added offscreen regression tests in `crates/strata-app/src/transfer/tests/tenxer_move.rs` covering single-item `M` across Columns/Icons/List, multi-selection `M`, in-place `C`, and live-toggled 10xer mode.
