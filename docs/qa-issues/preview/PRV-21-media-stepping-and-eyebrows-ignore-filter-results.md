---
id: PRV-21
title: "Media stepping and position eyebrows ignore active filter/search results (results: false hardcoded)"
status: fixed
severity: P2
area: preview
source_pass: pass1
category: "Parity Gap"
feature_nodes: [preview/preview-panel/media/audio, preview/preview-panel/media/video, preview/preview-panel/model-views, preview/preview-panel/routes]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# PRV-21: Media stepping and position eyebrows ignore active filter/search results (results: false hardcoded)

## Summary

When previewing an audio, video, 3D model, or GPX/KML route file from an active `Ctrl+F` filter/search result list, the preview eyebrow never formats as `"N of M in results"`, and clicking Previous/Next on audio or video previews steps through the entire unfiltered folder instead of the filtered results.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified directly in source:
  - `crates/strata-app/src/preview/labels.rs:171-190` (`listing_position`, called by `preview/model.rs:79` and `preview/route.rs:111`): iterates `app.browser.entry_at(depth, position)` unconditionally and hardcodes `results: false` (line `188`).
  - `crates/strata-app/src/preview/media/sequence.rs:162-182` (`listing`): iterates `app.browser.entry_at(depth, position)` unconditionally without checking `filter::search_active(app)`.
  - `crates/strata-app/src/preview/media/mod.rs:253-258` (`place`): hardcodes `results: false` (line `256`).

## Reproduction Steps

1. Open a folder containing several audio, video, `.stl`, or `.gpx` files with distinct names (e.g., `alpha_1.mp4`, `alpha_2.mp4`, `beta_1.mp4`).
2. Press `Ctrl+F` and filter the pane by `alpha` so only 2 matching items are shown.
3. Preview `alpha_1.mp4` (or a filtered `.stl` / `.gpx` file) and inspect the position eyebrow label.
4. Click **Next video** (`Ctrl+Alt+>`) past `alpha_2.mp4` (or inspect total count `M`).

## Expected vs Actual

- **Expected**: Matching `main` (`src/ui/preview/media_sequence.rs`, `src/ui/preview/model/mod.rs`, `src/ui/preview/route/mod.rs`), when pane filter/search is active, position eyebrows compute `index`/`count` over the filtered hits and display `"N of M in results"`, and Previous/Next media stepping cycles strictly within the matching filter results.
- **Actual**: Eyebrows always display `"N of M in folder"` with the unfiltered folder count, and Previous/Next step into entries hidden by the active filter.

## Root Cause

- `crates/strata-app/src/preview/labels.rs:171-190`: `listing_position` never checks whether pane filter/search is active (`app.filter`), always reading `app.browser.entry_at(depth, position)` and setting `results: false`.
- `crates/strata-app/src/preview/media/sequence.rs:162-182` and `crates/strata-app/src/preview/media/mod.rs:253-258`: `sequence::listing` and `place` similarly ignore active filter hits and hardcode `results: false`.
- Note `crates/strata-app/src/preview/labels.rs:155-169` (`position_caption`) already has the `"%{position} of %{count} in results"` translation branch ready, but nothing ever sets `results: true`.

## Proposed Fix

1. Add a shared helper returning `(Vec<FileEntry>, bool /* in_results */)` for the active preview depth: when pane filter/search is active for that depth, enumerate matching entries from `app.filter` (`hits()`) and return `in_results = true`; otherwise enumerate `app.browser.entry_at(depth, ..)` and return `in_results = false`.
2. Use that helper in both `crates/strata-app/src/preview/labels.rs::listing_position` and `crates/strata-app/src/preview/media/sequence.rs::listing`, passing `in_results` into `Position { index, count, results: in_results }`.
3. Ensure `sequence::step` selects the target inside the filtered listing (updating filter cursor/selection cleanly) and refresh position/listing whenever filter results change.
4. Add tests narrowing a folder of audio, video, `.stl`, and `.gpx` files with `Ctrl+F`, asserting `"N of M in results"` and bounded Previous/Next stepping.

## Resolution

- Added `filter::targets::{displayed_at, showing_at, cursor_at}` and shared `preview::labels::active_listing` so `preview::labels::listing_position` (3D model and GPX/KML route eyebrows) and `preview::media::sequence::listing` / `preview::media::place` (audio and video eyebrows and stepping) read active filtered/search entries when a filter is active at `current_depth` and set `Position { results: true }` (`"N of M in results"`).
- Bounded `preview::media::sequence::step` to anchor on the active filter cursor when replacement search results are showing, trimmed `Checks::reads.covered` in `keep_only` so evicted folder entries are re-read when clearing a filter, and kept Columns filters open in `filter::blur` while focus is inside the preview drawer of the filtered column.
- Added `ModelState::set_position`, `RouteState::set_position`, and `preview::refresh_listing` wired into filter delivery, pruning, in-place filtering, view switching, and filter dismissal so open media, model, and route eyebrows refresh live when filter queries change or clear.
- Added regression coverage in `crates/strata-app/src/preview/tests/filter_listing.rs` (Columns, List, Icons video stepping, subfolder audio stepping, live 3D model and GPX route eyebrow refreshes, and filter clear restoration) and `crates/strata-app/src/preview/media/sequence/tests.rs`.
