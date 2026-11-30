---
id: BRW-SEL-13
title: "Pane filter (Ctrl+F) is a complete no-op on non-local locations (trash:///, recent:///, sftp://, smb://, admin://, mtp://)"
status: fixed
severity: P1
area: browser
source_pass: pass1
category: "Parity Gap"
feature_nodes: [browser/search/filter, browser/search/filter/enter-target]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# BRW-SEL-13: Pane filter (`Ctrl+F`) is a complete no-op on non-local locations (`trash:///`, `recent:///`, `sftp://`, `smb://`, `admin://`, `mtp://`)

## Summary

Opening the pane filter (`Ctrl+F` or type-to-search) inside Trash, Recent, or any non-native/remote location (`sftp://`, `smb://`, `admin://`, `mtp://`) configures `FilterState` for `Shows::InPlace` but never filters the loaded listing. Both `searching()` and `search()` return early whenever `open.folder.native_path().is_none()`, and `FilterPattern` is never wired in `strata-app`, leaving typing into `Ctrl+F` a complete no-op on non-local locations (and also breaking `Enter`-target outlining and `Escape` dismissal from focused in-place results).

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `crates/strata-app/src/filter/mod.rs:246-250` sets `Shows::InPlace` when `opening.folder.native_path().is_none()`.
  - `crates/strata-app/src/filter/mod.rs:367` (`searching`) immediately returns when `open.folder.native_path().is_none()`.
  - `crates/strata-app/src/filter/mod.rs:439-441` (`search`) immediately returns when `open.folder.native_path()` is `None`.
  - `crates/strata-app/src/filter/mod.rs:965-970` (`on_results`) checks `open.place.shows_hits(app, open.depth)`, which is `false` for `Shows::InPlace`.
  - Searching `FilterPattern` across `crates/strata-app/src/` yields zero matches.

## Reproduction Steps

1. Navigate to `trash:///`, `recent:///`, `admin:///etc`, or a mounted `sftp://` / `smb://` directory containing multiple entries.
2. Press `Ctrl+F` (`{"key":"ctrl+f"}`) and type a partial filename (`{"type":"note"}`).
3. Observe the displayed entries do not narrow at all — every entry in the folder remains shown unchanged, and no `Enter`-target outline appears.

## Expected vs Actual

- **Expected**: Matching `main` (`lgse/strata#995`, `#1440`, `#1822`), typing in `Ctrl+F` on non-local locations narrows the already-loaded entries in place using `strata_fs::services::FilterPattern` (substring, multi-word, 4+-char typo tolerance, `*` wildcards) without walking subfolders, preserving listing sort order and selection, outlining the `Enter` target, and letting `Escape` from a focused result dismiss the filter.
- **Actual**: Typing in `Ctrl+F` on any non-local location does nothing to the displayed entries because `searching()` and `search()` bail out when `native_path().is_none()`.

## Root Cause

- `crates/strata-app/src/filter/mod.rs:246-250, 363-373, 435-441`: `prepare_open` switches `FilterState` to `Shows::InPlace`, but `searching()` (line 367) and `search()` (line 439) short-circuit on `native_path().is_none()` with no in-place filtering branch.
- `crates/strata-app/src/filter/mod.rs:965-970`: `on_results()` requires `open.place.shows_hits(app, open.depth)`, which only returns `true` for `Shows::Replace` hit lists, preventing `Escape` from dismissing an active in-place filter when focus is on a filtered row.
- Reference in `main`: `src/ui/browser/columns/append/query.rs`, `src/ui/browser/view_filter.rs`, `src/ui/browser_modes/filter.rs`.

## Proposed Fix

1. In `crates/strata-app/src/filter/mod.rs`, when `open.folder.native_path().is_none()`, apply `strata_fs::services::FilterPattern` directly over the active column's loaded rows in Columns, Icons, and List (preserving sort order and selection, showing `"No matching files"` when 0 rows match, and re-applying when the underlying column updates).
2. Update `on_results()` (`filter/mod.rs:965-970`) and `marks()` (`filter/mod.rs:748-758`) so `Shows::InPlace` active filters support `Enter`-target outlining and `Escape` dismissal from focused listing rows.
3. Add hosted tests in `crates/strata-app/src/filter/tests.rs` covering `trash:///`, `recent:///`, and a non-native mock `FileSource` across Columns, Icons, and List.

## Resolution

Implemented in-place filtering (`Shows::InPlace`) on non-local locations (`trash:///`, `recent:///`, `sftp://`, `smb://`, `admin://`, `mtp://`, and any `FileSource` where `native_path().is_none()`):

- Added `RowFilter` on `listing::Column` using `strata_fs::services::{filter_name_matches, fold_for_search}` (substring, multi-word, `*` wildcards, 4+-char typo tolerance) in normal mode and `PathMatcher` in 10xer mode, automatically re-applied across column edits, refreshes, refills, hidden-file toggles, grouping, and sorting while preserving listing sort order and matching selection.
- Wired `Filter` (`filter/mod.rs`, `place.rs`, `switch.rs`, `descent.rs`, `tenxer.rs`), `Columns`, `Pane`, and `Single` so non-local `Ctrl+F` and 10xer `f` narrow the targeted column/pane in place without walking subfolders, display `"No matching files"` when 0 rows match, draw the `Enter`-target outline on the top matching row, activate the `Enter` target on Enter, support `Down` into the narrowed rows and `Up` back to the field, allow `Escape` dismissal from focused filtered rows, and restore all rows on close/clear.
- Added hosted behavioral tests in `crates/strata-app/src/filter/tests/in_place.rs` covering `trash:///`, `recent:///`, and `sftp://` across Columns, Icons, and List.
