---
id: INT-10X-23
title: "Folder reload silently cancels pending ' bookmark jump with no feedback; , U produces (SortKey::Unsorted, Descending)"
status: fixed
severity: P3
area: integration
source_pass: pass1
category: "Main Bug (Still Present)"
feature_nodes: [integration/10xer-mode/places/letter-bookmarks, integration/10xer-mode/file-verbs]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# INT-10X-23: Folder reload silently cancels pending `'` bookmark jump with no feedback; `, U` produces `(SortKey::Unsorted, Descending)`

## Summary

Two minor `main` edge-case bugs are reproduced identically in `strata-next`: (1) an armed or pending `'` letter-bookmark jump is silently cancelled with no footer feedback whenever a folder load or rescan emits `NavigationStarting` / `FocusChanged` / `SelectionSetChanged` (`lgse/strata#1469`); and (2) pressing `, U` (`Shift+u`) sets `(SortKey::Unsorted, SortDirection::Descending)` even though Unsorted has no reverse order.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live QA (`ver-int-10x`, Columns view, `tenxer_mode = true`): sending `{"key":"comma"}`, `{"key":"U"}` reordered the listing to `['very-deep-directory-name-01', 'documents', 'alpha_folder', 'binary.bin', 'pic.png', 'sample.zip', 'readme.md', 'beta.txt', 'alpha.txt']` (confirming `SortKey::Unsorted` with `SortDirection::Descending`).
  - Source verified at `crates/strata-app/src/tenxer/bookmarks.rs:21-29` (`cancels_pending_bookmark`) and `crates/strata-app/src/tenxer/chords.rs:55-83` (`sort_choice`).

## Reproduction Steps

1. **`, U` produces Unsorted Descending**:
   1. Start `strata --qa` in 10xer mode (`--pref tenxer_mode=true`).
   2. Send `{"key":"comma"}` then `{"key":"U"}` (`Shift+u`).
   3. Observe that the listing reverses into `(SortKey::Unsorted, SortDirection::Descending)` instead of ignoring `Shift+u` or applying ascending `Unsorted`.
2. **Silent `'` cancellation on reload (`lgse/strata#1469`)**:
   1. Trigger an asynchronous `'<letter>` bookmark jump while a folder reload/rescan fires `BrowserEvent::NavigationStarting` or a non-external selection event.
   2. Observe `cancel_chord(app)` runs silently at `crates/strata-app/src/tenxer.rs:187-190` without flashing any cancellation feedback.

## Expected vs Actual

- **Expected**:
  1. `, U` either treats `Unsorted` as non-reversible (rejecting `, U` as unknown or clamping direction to `SortDirection::Ascending`), matching `integration/10xer-mode/file-verbs` ("Shift with a reversible sort key reverses direction").
  2. Background rescans of the same folder do not silently abort a pending `'` bookmark jump (or navigating away flashes cancellation feedback).
- **Actual**: Both `main` (`src/ui/window/keyboard/chords.rs:106-114`, `src/ui/window/keyboard/files.rs:47-75`) and `strata-next` (`tenxer/bookmarks.rs:21-29`, `tenxer/chords.rs:55-83`) silently cancel pending `'` jumps on folder reload and map `, U` to `(SortKey::Unsorted, SortDirection::Descending)`.

## Root Cause

- `crates/strata-app/src/tenxer/chords.rs:55-83` (`sort_choice`) includes `(SORT_BY_UNSORTED, SortKey::Unsorted)` in the same `STEPS` array searched by `reversed(*step)` at lines `78-82`, returning `(SortKey::Unsorted, SortDirection::Descending)`.
- `crates/strata-app/src/tenxer/bookmarks.rs:21-29` (`cancels_pending_bookmark`) returns `true` on any `NavigationStarting` (including reloads/rescans of the same directory) and `tenxer.rs:187-190` cancels without showing any flash.
- Reference `main`: `src/ui/window/keyboard/chords.rs:106-114`, `src/ui/window/keyboard/files.rs:47-75` (`lgse/strata#1469`).

## Proposed Fix

- In `crates/strata-app/src/tenxer/chords.rs::sort_choice`, exclude `SortKey::Unsorted` from the `reversed(*step)` branch (so `, U` is refused like `, F`/`, N`/`, L`/`, C` or normalized to `SortDirection::Ascending`).
- In `crates/strata-app/src/tenxer/bookmarks.rs::cancels_pending_bookmark`, ignore background reloads/rescans of the unchanged active folder (matching `pending.origin`), or flash a brief cancellation notice when user navigation cancels a pending jump.
- Add unit tests asserting `, U` does not produce `(SortKey::Unsorted, SortDirection::Descending)` and verifying reload behavior on pending `'` jumps.

## Resolution

- Excluded `SortKey::Unsorted` from the Shift-reversed branch of `sort_choice` in `crates/strata-app/src/tenxer/chords.rs`, so `, U` flashes `Unknown chord` and leaves the active sort unchanged while `, u` still selects `SortKey::Unsorted` and reversible sort keys still reverse on Shift.
- Flagged directory load, reload/rescan, background metadata-sort, and view-restored selection publications on `Browser` with `background_load_focus`, and updated `cancels_pending_bookmark` in `crates/strata-app/src/tenxer/bookmarks.rs` to ignore events with `focus_follows_background_load()` so same-directory reloads do not silently cancel an in-flight `'` bookmark jump while user navigation and selection changes still cancel it.
- Added behavioral tests in `crates/strata-app/src/tenxer/chords/tests.rs`, `crates/strata-app/src/tenxer/bookmarks/tests.rs`, and `crates/strata-fs/src/app/browser/publication/tests.rs`.
