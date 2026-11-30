---
id: INT-10X-04
title: "< and > media stepping from the file listing is unwired, and toggling 10xer mode live does not update an open media player's keys"
status: fixed
severity: P1
area: integration
source_pass: pass1
category: "Parity Gap"
feature_nodes: [integration/10xer-mode/preview-keys]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# INT-10X-04: `<` and `>` media stepping from the file listing is unwired, and toggling 10xer mode live does not update an open media player's keys

## Summary

Two 10xer media-preview keybinding behaviors are missing in `strata-next`: (1) `<` and `>` (`TENXER_MEDIA_PREVIOUS` / `TENXER_MEDIA_NEXT`) are advertised in the 10xer Shortcut Reference (`F1`) but never dispatched from file listings, so pressing `<` or `>` while the file list has focus does nothing; and (2) toggling 10xer mode on or off while a media preview is already open fails to update the player's `MediaKeys` map (`MediaKeys::tenxer()` vs `MediaKeys::default_map()`).

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `crates/strata-desktop/src/keys/bindings/preview.rs:18-20` defines `TENXER_MEDIA_PREVIOUS` (`<`) and `TENXER_MEDIA_NEXT` (`>`), and `crates/strata-app/src/shortcuts/tenxer.rs:283` advertises them in F1, but searching `crates/strata-app/src/` confirms zero dispatch callers outside shortcut documentation.
  - `crates/strata-app/src/preview/transport.rs:57-59` only registers `MEDIA_PREVIOUS` and `MEDIA_NEXT` (`Ctrl+Alt+<` / `Ctrl+Alt+>`).
  - `crates/strata-app/src/preview/media/mod.rs:231-235` only calls `state.set_keys(...)` inside `player(...)` at viewer construction time; `preview::sync_preferences` never updates `MediaState::set_keys` when `tenxer_mode` toggles.

## Reproduction Steps

1. Open a folder containing two or more audio or video files in 10xer mode and preview the first file while keeping focus in the file listing (Columns, List, or Icons).
2. Press `<` or `>` (`Shift+,` / `Shift+.`) from the file list and observe that playback does not step to the previous/next media file.
3. Focus the open media preview (`l`), then toggle 10xer mode off (`Ctrl+Shift+M`) while keeping the media preview open, and press `m`, `<`, or `>` inside the player. Observe that the player remains stuck on `MediaKeys::tenxer()` (or stays stuck on `MediaKeys::default_map()` if opened before enabling 10xer mode).

## Expected vs Actual

- **Expected**: Matching `main` (`src/ui/window/keyboard/items/tenxer_items.rs:44-46, 253-255, 331-339`), pressing `<` / `>` in 10xer mode from a listing steps to the previous/next sibling media file while an open media preview is showing, and toggling 10xer mode live immediately switches an already-open media player between `MediaKeys::tenxer()` and `MediaKeys::default_map()`.
- **Actual**: `<` and `>` from the listing do nothing, and an already-open media player retains whichever `MediaKeys` map was active when the viewer was first constructed.

## Root Cause

- `crates/strata-app/src/preview/transport.rs:57-59` binds `PREVIOUS`/`NEXT` strictly to `MEDIA_PREVIOUS`/`MEDIA_NEXT`; neither `transport.rs` nor `crates/strata-app/src/tenxer/keys.rs` checks `TENXER_MEDIA_PREVIOUS` / `TENXER_MEDIA_NEXT` (and `MediaKeys::window_command` is never called by `strata-app`).
- `crates/strata-app/src/preview/media/mod.rs:219-235` configures `state.set_keys(if opening.tenxer { MediaKeys::tenxer() } else { MediaKeys::default_map() })` only on viewer creation, with no update path in `preview::sync_preferences` or `tenxer::keys::toggle_mode`.
- Reference `main`: `src/ui/window/keyboard/items/tenxer_items.rs:44-46, 253-255, 331-339`.

## Proposed Fix

- Dispatch `TENXER_MEDIA_PREVIOUS` and `TENXER_MEDIA_NEXT` when `shell::preferences(app).tenxer_mode` is true and a media preview is active (either in `crates/strata-app/src/preview/transport.rs` alongside `MEDIA_PREVIOUS`/`MEDIA_NEXT` or in `crates/strata-app/src/tenxer/keys.rs::listing_keys`), invoking `preview::media::command(app, MediaCommand::Previous / Next, tx)`.
- Add a helper in `crates/strata-app/src/preview/media/mod.rs` to call `state.set_keys(if tenxer { MediaKeys::tenxer() } else { MediaKeys::default_map() })` on an active `Viewer::Media`, and call it from `preview::sync_preferences` and `tenxer::keys::toggle_mode`.
- Add offscreen tests stepping between two media files with `<`/`>` from the listing (Columns, List, Icons) and toggling `Ctrl+Shift+M` while a media preview is open.

## Resolution

- Wired `TENXER_MEDIA_PREVIOUS` and `TENXER_MEDIA_NEXT` (`<` / `>`, including custom `[keymap.tenxer]` overrides) in `crates/strata-app/src/tenxer/preview_keys.rs` and `crates/strata-app/src/tenxer/keys.rs` via `preview::step_media`, stepping visible media previews from Columns, List, and Icons listings (and focused non-control media preview surfaces) without stealing focus or hijacking text inputs, chords, or non-media previews.
- Added `preview::media::sync_keys` / `preview::sync_media_keys` and centralized live 10xer toggling in `tenxer::set_mode` (used by both `Ctrl+Shift+M` and the Settings switch), plus called `media::sync_keys` from `preview::sync_preferences` and `Tenxer::poll` so sibling windows, Settings toggles, and shortcut toggles immediately switch any open media player between `MediaKeys::tenxer()` and `MediaKeys::default_map()`.
- Added offscreen behavioral tests in `crates/strata-app/src/preview/tests/media_tenxer.rs`.
