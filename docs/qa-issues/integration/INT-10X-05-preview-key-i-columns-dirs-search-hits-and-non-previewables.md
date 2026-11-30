---
id: INT-10X-05
title: "i (PREVIEW) fails on Columns directories, directory search hits, and non-previewable files"
status: fixed
severity: P1
area: integration
source_pass: pass1
category: "Parity Gap"
feature_nodes: [integration/10xer-mode, integration/10xer-mode/preview-keys, integration/10xer-mode/search]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# INT-10X-05: `i` (`PREVIEW`) fails on Columns directories, directory search hits, and non-previewable files

## Summary

Pressing `i` (`PREVIEW`) in 10xer mode diverges from `main` in three common cases: on a directory in Columns it is a no-op instead of opening the next Miller column; on a directory hit in `f`/`s` filter results in Icons or List it fails to open a folder peek; and on a non-previewable file (e.g. `application/octet-stream`) it opens the preview drawer showing `"No visual preview"` instead of flashing `"Nothing to preview"`.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live QA (`ver-int-10x`, Columns view, `tenxer_mode = true`):
    - On `alpha_folder`, pressing `{"key":"i"}` left `panes: 1, preview: None` (did not open the child Miller column).
    - On `binary.bin` (`application/octet-stream`), pressing `{"key":"i"}` opened `region#preview-drawer` containing `label name="No visual preview"` instead of flashing `"Nothing to preview"` without opening the drawer.
  - Source verified: `crates/strata-app/src/tenxer/keys.rs:280`, `crates/strata-app/src/peek.rs:393-407`, and `crates/strata-app/src/preview/keys.rs:65-66, 230-269, 291-308`.

## Reproduction Steps

1. Start `strata --qa` in 10xer mode (`--pref tenxer_mode=true --pref view_mode=columns`) in a directory with a folder `alpha_folder` and a binary file `binary.bin` (`application/octet-stream`).
2. Focus `alpha_folder` (`{"key":"g"}`, `{"key":"g"}`) and send `{"key":"i"}`. Observe `panes` stays length 1 instead of opening `alpha_folder` in column 2.
3. Move focus to `binary.bin` and send `{"key":"i"}`. Observe the preview drawer opens showing `"No visual preview"` instead of staying closed with a `"Nothing to preview"` footer flash.
4. Switch to List (`{"key":"ctrl+2"}`) or Icons (`{"key":"ctrl+3"}`), run `f` matching `alpha_folder`, press `Return`, and send `{"key":"i"}`. Observe no folder peek opens.

## Expected vs Actual

- **Expected**: Matching `main` (`src/ui/window/keyboard/items/tenxer_items.rs:304-317`, `tenxer_cursor.rs:154-171`, `preview.rs:266-285`):
  - `i` on a directory in Columns opens the next Miller column (including on directory search hits).
  - `i` on a directory search hit in Icons or List opens the folder peek card.
  - `i` on a non-previewable file flashes `"Nothing to preview"` and does not open an empty/fallback preview drawer.
- **Actual**:
  - `i` on a directory in Columns does nothing (or closes an open preview).
  - `i` on a directory search hit in Icons/List does not open a folder peek.
  - `i` on a non-previewable file opens the preview drawer with `"No visual preview"`.

## Root Cause

- `crates/strata-app/src/tenxer/keys.rs:280` checks `if press.is(PREVIEW) && crate::peek::toggle_at_cursor(app)`.
- `crates/strata-app/src/peek.rs:393-407` (`cursor_spot`) returns `None` whenever `app.filter.pane.shows()` is true (line `394`) or when Columns is active (line `405`).
- Because `toggle_at_cursor` returns `false`, `i` falls through to `crates/strata-app/src/preview/keys.rs:65-66, 221-269` (`space_preview`), where `plain_space` is `false` (line `230-232`, since the key is `PREVIEW.in_map(Map::Tenxer)` rather than `Map::Default`).
- In `toggle_focused_from_space` (`preview/keys.rs:248-255`) and `preview_or_enter_filtered` (`297-303`), `plain_space == false` skips `enter_folder_from_space` / `navigate` on directories.
- On a file, `toggle_file_from_space` (`preview/keys.rs:268`) calls `session::toggle(app, Some(entry), ...)` directly without filtering through `preview::preview_target(entry)` (unlike `enter_or_open_folder` at `tenxer/keys.rs:390-393`), so non-previewable files open the drawer instead of flashing `"Nothing to preview"`.

## Proposed Fix

- Handle `PREVIEW` explicitly in `crates/strata-app/src/tenxer/keys.rs::listing_keys`:
  - On a directory: in Columns open the next column (`app.browser.activate_focused()`, or `app.browser.navigate(entry.location)` on a search hit); in Icons/List call `peek::toggle_at_cursor(app)` after teaching `peek::cursor_spot` (`crates/strata-app/src/peek.rs:393-407`) to resolve item rects from `app.filter.pane` when `app.filter.pane.shows()` is true.
  - On a file: check `preview::preview_target(Some(entry))`; if `None` and the preview is closed, flash `tr("Nothing to preview")` without opening the drawer.
- Add offscreen tests covering `i` on directories in Columns, directory `f`/`s` hits in Icons/List, and `application/octet-stream` files.

## Resolution

- Handled `PREVIEW` (`i`) explicitly in `crates/strata-app/src/tenxer/keys.rs` (`preview_at_cursor`, resolving the active listing or filter/search hit cursor via `cursor_for_preview`) and removed the superseded `Map::Tenxer` fallback route in `crates/strata-app/src/preview/keys.rs`:
  - On directories (including directory symlinks) in Columns, `i` calls `app.browser.show_child(depth, entry.location)` so the child Miller column opens without moving focus and while keeping active `f`/`s` filter/search hits visible.
  - On directories in Icons and List, `i` toggles the folder peek via `crate::peek::toggle_at_cursor(app)`.
  - On files, `i` calls `crate::preview::toggle_file_without_focus`, which closes an already-enabled preview, opens a previewable file without moving focus from the listing, or flashes `tr("Nothing to preview")` without opening the drawer when `preview::preview_target` is `None`.
- Updated `crates/strata-app/src/peek.rs`, `crates/strata-app/src/icons/view.rs`, `crates/strata-app/src/list/view.rs`, and `crates/strata-app/src/single/mod.rs` so folder peeks resolve cursor entries, row rects, anchors, marks, and cursor-movement dismissal against `app.filter.pane` when filter/search results replace the listing in Icons and List.
- Added offscreen tests in `crates/strata-app/src/tenxer/keys/tests.rs` and `crates/strata-app/src/peek/tests.rs` covering Columns directories and `f`/`s` hits, Icons/List `f`/`s` directory peeks, non-previewable files (`package.deb`, broken symlink), closing an already-open preview from a non-previewable file, and `Space` in 10xer mode.
