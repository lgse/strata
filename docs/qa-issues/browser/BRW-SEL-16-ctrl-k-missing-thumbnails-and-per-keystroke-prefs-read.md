---
id: BRW-SEL-16
title: "Ctrl+K global search results never show image thumbnails, and exclusions/limits are re-read per keystroke instead of snapshotted on open"
status: fixed
severity: P2
area: browser
source_pass: pass1
category: "Parity Gap"
feature_nodes: [browser/search, browser/search/exclusions]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# BRW-SEL-16: Ctrl+K global search results never show image thumbnails, and exclusions/limits are re-read per keystroke instead of snapshotted on open

## Summary

`Ctrl+K` global search has two parity gaps relative to `main`:
1. Image results always display a generic file icon instead of image thumbnails (also cross-tracked with Folder Peek in `BRW-VIEW-03`), even though `strata_components::search_palette::SearchPalette` already provides `.thumbnails(...)`, `.on_visible(...)`, and `PaletteItem::thumb(...)`.
2. Search exclusions (`search_exclusions`) and limits (`search_time_limit`, `search_entry_limit`) are re-read from live preferences on every keystroke inside `asked()` instead of being snapshotted once when `Ctrl+K` opens.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Verified live in Pass 2 (`qa2-brw-sel`, `ctrl-k-png-thumb.png`): `red-photo.png` in `Ctrl+K` renders a generic image file icon rather than its thumbnail.
  - Verified in `crates/strata-app/src/palette/mod.rs:143-158`: `SearchPalette::new(...)` never calls `.thumbnails(...)` or `.on_visible(...)` (though `crates/strata-components/src/search_palette/view.rs:105-113` implements both).
  - Verified in `crates/strata-app/src/palette/search.rs:90-116, 146-159`: `item()` never calls `.thumb(...)`, and `asked()`/`input()` reads live `shell::preferences(app).search_exclusions` and `limits(shell::preferences(app))` on every query edit instead of snapshotting in `palette/mod.rs:160-174` (`toggle`).

## Reproduction Steps

1. Place a valid PNG image (`red-photo.png`) inside a searchable folder under `$HOME` (with thumbnails enabled).
2. Press `Ctrl+K` (`{"key":"ctrl+k"}`) and type `red-photo`.
3. Observe the `red-photo.png` result row displays a static image icon instead of a rendered red thumbnail.
4. While `Ctrl+K` remains open, modify `search_exclusions` or `search_entry_limit` from another Strata window and type another character in `Ctrl+K`; observe the open session switches to the newly edited exclusions/limits mid-session instead of keeping the snapshot taken on open.

## Expected vs Actual

- **Expected**:
  1. Image results in `Ctrl+K` render thumbnails when `show_thumbnails` is enabled (matching `main`, `lgse/strata#493`, `#548`).
  2. `Ctrl+K` snapshots `search_exclusions`, `search_time_limit`, and `search_entry_limit` when opened and keeps that snapshot until closed and reopened (`features/browser/search/exclusions.md`, `lgse/strata#1064`, `#1667`).
- **Actual**:
  1. `Ctrl+K` never loads or renders thumbnails for image matches.
  2. `Ctrl+K` re-reads live `shell::preferences(app)` on every keystroke.

## Root Cause

- `crates/strata-app/src/palette/mod.rs:143-158`: builds `SearchPalette` without attaching `.thumbnails(...)` or `.on_visible(...)`.
- `crates/strata-app/src/palette/search.rs:146-159`: `item()` sets `.icon(...)` and `.icon_key(...)` only, never calling `PaletteItem::thumb(...)`.
- `crates/strata-app/src/palette/search.rs:91-104`: `input()` and `asked()` read live `shell::preferences(app)` instead of a snapshot captured in `palette/mod.rs:160-174` (`toggle()`).
- Reference in `main`: `src/ui/search/results.rs`, `src/ui/search.rs`.

## Proposed Fix

1. Wire `thumbnails::Viewer` / `ThumbnailStore` into `palette/mod.rs` via `SearchPalette::thumbnails(...)` and `.on_visible(...)`, and populate `PaletteItem::thumb(...)` for eligible image entries in `palette/search.rs::item` when `show_thumbnails` is enabled (coordinating with `BRW-VIEW-03`).
2. Snapshot `search_exclusions` and `SearchLimits` onto `Palette` when `toggle()` transitions from closed to open (`palette/mod.rs:164-169`), and read from that snapshot inside `search::input()` and `search::asked()`.
3. Add unit/hosted tests in `crates/strata-app/src/palette/tests.rs` verifying thumbnail attachment on image matches and verifying that mutating `search_exclusions` / limits while `Ctrl+K` is open does not alter results until reopened.

## Resolution

- **Thumbnails in `Ctrl+K`**: Already wired as part of `BRW-VIEW-03` (`crates/strata-app/src/palette/thumbs.rs`, `palette/mod.rs`, `palette/search.rs`), attaching `SearchPalette::thumbnails` and `.on_visible(...)`, populating `PaletteItem::thumb(...)`, honoring `show_thumbnails` / `stl_thumbnails`, and dropping the thumbnail viewer on close/clear/tab-hide. Added cold-open `show_thumbnails = false` regression coverage in `crates/strata-app/src/palette/tests.rs`.
- **Snapshot exclusions, limits, and hidden-file visibility on open**: Replaced `Palette.roots` with `search::Snapshot` (`crates/strata-app/src/palette/search.rs`) captured once when `Ctrl+K` opens in `palette/mod.rs::toggle`, snapshotting search roots, `search_exclusions`, `show_hidden`, and `SearchLimits` (`search_time_limit`, `search_entry_limit`). `search::asked` reads only from that snapshot so live preference edits do not restart or alter an open search session and take effect on the next open.
- **Tests**: Added offscreen behavioral tests in `crates/strata-app/src/palette/tests.rs` covering `search_exclusions`, `search_entry_limit`/`search_time_limit`, `show_hidden` snapshotting across open/reopen, and opening `Ctrl+K` with `show_thumbnails = false`.
