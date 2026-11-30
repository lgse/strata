---
id: BRW-VIEW-03
title: "Folder peek popovers and Ctrl+K search palette never render thumbnails"
status: fixed
severity: P1
area: browser
source_pass: pass1
category: "Parity Gap"
feature_nodes: [browser/thumbnails, browser/search, preview/quick-preview/folder-peek]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: [BRW-SEL-16, PRV-23]
---

# BRW-VIEW-03: Folder peek popovers and Ctrl+K search palette never render thumbnails

## Summary

In `main`, both folder peek popovers and the `Ctrl+K` search palette render image/media/STL thumbnails for matching entries while respecting the **Show thumbnails** and **STL model thumbnails** preferences. In `strata-next`, although `FolderPeek` and `SearchPalette` already expose `.thumbnails(...)` hooks in `strata-components`, `strata-app` never wires them, so both surfaces unconditionally show generic file-type icons. *(Consolidates `BRW-SEL-16` item #1 and `PRV-23`.)*

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified at `8c235cb5c`:
  - `crates/strata-app/src/peek.rs:294-318` builds `FolderPeek::new(...)` without calling `.thumbnails(...)` or `.on_visible(...)` and allocates no `thumbnails::Viewer`.
  - `crates/strata-app/src/palette/mod.rs:143-158` builds `SearchPalette` without calling `.thumbnails(...)`, and `crates/strata-app/src/palette/search.rs:146-159` constructs `PaletteItem` with only `.icon(...)` and `.icon_key(...)`, never setting a `ThumbKey`.
  - Meanwhile the component APIs already exist at `crates/strata-components/src/folder_peek/mod.rs:234` and `crates/strata-components/src/search_palette/view.rs:105-113`.

## Reproduction Steps

1. Create a subfolder containing PNG/JPEG/SVG images (e.g., `media/sample.png`).
2. Enable **Show thumbnails** and **Folder peeking** in Settings, then hover or peek (`i` in 10xer / folder peek) on `media/`.
3. Observe that `sample.png` inside the folder peek card renders a generic image icon rather than its thumbnail.
4. Press `Ctrl+K` and search for `sample`.
5. Observe that the `sample.png` result row in the search palette renders a generic image icon rather than its thumbnail.

## Expected vs Actual

- **Expected** (`main` `src/ui/browser/peek.rs:67-115`, `src/ui/search/results.rs:289-374`): Folder peek rows and `Ctrl+K` search results render thumbnails when **Show thumbnails** is enabled (and STL thumbnails when enabled), reverting to file-type icons when disabled.
- **Actual**: Both surfaces always display generic file-type icons because `strata-app` never wires `.thumbnails(...)` or classifies `ThumbKey` on peek/search items.

## Root Cause

- `crates/strata-app/src/peek.rs:294-318`: `peek()` builds `FolderPeek` without attaching a `thumbnails::Viewer` or `.thumbnails(...)` callback.
- `crates/strata-app/src/palette/mod.rs:143-158` and `crates/strata-app/src/palette/search.rs:146-159`: `SearchPalette` is built without `.thumbnails(...)`, and `search::item()` never populates `ThumbKey` on `PaletteItem`.

## Proposed Fix

- Allocate a `thumbnails::Viewer` on `Peek` and `Palette`, registering/unregistering visible rows when the popover or palette opens, scrolls, or closes.
- Pass `.thumbnails(...)` (and `.on_visible(...)`) when building `FolderPeek` in `crates/strata-app/src/peek.rs` and `SearchPalette` in `crates/strata-app/src/palette/mod.rs`, and classify `ThumbKey` via `thumbnails::kind` on `PaletteItem` and peek rows while honoring `show_thumbnails` and `stl_thumbnails`.
- Add offscreen tests in `crates/strata-app/src/peek/` and `crates/strata-app/src/palette/tests.rs` verifying that images show thumbnails when enabled and fall back to icons when `show_thumbnails = false`.

## Resolution

Wired window `ThumbnailStore` and `thumbnails::Viewer` support into both Folder Peek (`crates/strata-app/src/peek.rs`) and the `Ctrl+K` Search Palette (`crates/strata-app/src/palette/`):

- Extended `thumbnails::Viewer` (`crates/strata-app/src/thumbnails/viewer.rs`) so shared-store cancellation dispatches across all active viewers, added `Viewer::clear` / `thumbnails::drop_viewer` for clean teardown on close/tab-hide, extended entry resolution to check open peek and search palette entries (as well as the active browser view), and continued pumping queued requests on completion.
- Attached `.thumbnails(shell::thumbnails)`, `worn` preference propagation (`stl_thumbnails` and custom icons), HiDPI `Step::for_tile` sizing, and `Part::poll` syncing/teardown on `Peek`.
- Added `crates/strata-app/src/palette/thumbs.rs` and wired `.thumbnails(shell::thumbnails, step)`, `.on_visible(...)`, `ThumbKey` classification on `PaletteItem`, live `show_thumbnails` / `stl_thumbnails` updates, `EntryId` GC tracking, and teardown on close/clear/tab-hide on `Palette`.
- Added behavioral offscreen tests in `crates/strata-app/src/peek/tests.rs` and `crates/strata-app/src/palette/tests.rs`, plus viewer cleanup coverage in `crates/strata-app/src/thumbnails/tests.rs`.
