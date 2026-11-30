---
id: PRV-20
title: "Focused media timeline keybindings ignore user [keymap.*] overrides"
status: fixed
severity: P2
area: preview
source_pass: pass1
category: "Parity Gap"
feature_nodes: [preview/quick-preview]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# PRV-20: Focused media timeline keybindings ignore user [keymap.*] overrides

## Summary

Strata allows users to customize preview media shortcuts (`media_seek_start`, `media_seek_end`, `media_seek_back_page`, `media_seek_forward_page`, `media_volume_step_up`, `media_volume_step_down`, etc.) via `[keymap.*]` in `settings.toml`. However, when constructing `MediaState`, `strata-app` hardcodes `MediaKeys::tenxer()` or `MediaKeys::default_map()` instead of building keybindings from the active user keymap (`shell::live_keys(app)`), so all user overrides are ignored while the media timeline has focus.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified directly in `crates/strata-app/src/preview/media/mod.rs:231-235`:
  ```rust
  state.set_keys(if opening.tenxer {
      MediaKeys::tenxer()
  } else {
      MediaKeys::default_map()
  });
  ```
  `crates/strata-desktop/src/keys/bindings/preview.rs:29-32` defines the customizable `MEDIA_SEEK_*` and `MEDIA_VOLUME_STEP_*` commands, but `preview/media/mod.rs` never reads them from `shell::live_keys(app)` (nor updates them when keybindings change live).

## Reproduction Steps

1. Add custom overrides in `settings.toml` under `[keymap.default]` (for example, adding a custom key to `media_seek_end` or removing `+` from `media_volume_step_up` while keeping `=`).
2. Open a video or audio preview and move keyboard focus to the playback timeline (`slider#preview-media-timeline`).
3. Press the newly bound `media_seek_end` key or the unbound `+` key.

## Expected vs Actual

- **Expected**: Matching `main` (`src/ui/preview/keyboard.rs:91-148`, `features/preview/quick-preview.md`), a focused media timeline honors all active `[keymap.*]` overrides (including live updates from Settings → Keyboard), while keeping `Home`/`End`/`Page Up`/`Page Down` working even if listing navigation commands (`first_item`/`last_item`/`page_up`/`page_down`) are rebound.
- **Actual**: Focused media timeline keys strictly follow the hardcoded `MediaKeys::default_map()` / `MediaKeys::tenxer()` tables, ignoring all user `[keymap.*]` additions and removals.

## Root Cause

- `crates/strata-app/src/preview/media/mod.rs:231-235` selects static `MediaKeys::tenxer()` or `MediaKeys::default_map()` based solely on `opening.tenxer`, never consulting `shell::live_keys(app)`.
- `crates/strata-app/src/preview/mod.rs` also does not refresh `MediaKeys` on an already-open `Viewer::Media` when the active keymap or 10xer mode changes (related to `INT-10X-04`).
- Reference `main`: `src/ui/preview/keyboard.rs:91-148`.

## Proposed Fix

1. Build `MediaKeys` dynamically from `shell::live_keys(app)` (mapping each `MEDIA_*` command in `strata-desktop/src/keys/bindings/preview.rs` into `MediaKeys`, while preserving standard slider fallback keys `Home`/`End`/`PageUp`/`PageDown` as specified by `preview/quick-preview`).
2. Refresh `media.state.set_keys(...)` whenever preferences or keybindings change (`preview::sync_preferences` / keymap sync).
3. Add unit tests verifying that adding a custom key to `media_seek_end` and removing `+` from `media_volume_step_up` (while keeping `=`) take effect on a focused media timeline immediately.

## Resolution

- Added `crates/strata-app/src/preview/media/keys.rs` to build `MediaKeys` dynamically from `shell::live_keys(app)` for the active keymap table (`Map::Default` vs `Map::Tenxer`), translating all `MEDIA_*` and `TENXER_MEDIA_*` command bindings (including tolerated modifiers like `Shift` on `0`) while preserving standard slider fallback keys (`Home`, `End`, `Page Up`, `Page Down`) independently of listing navigation overrides.
- Tracked the active `(Rc<Keymap>, Map)` snapshot on `MediaViewer` and refreshed `media.state.set_keys(...)` (and transport tooltip labels) live whenever keybindings, preferences, or 10xer mode change (`media::sync_keys`, `media::poll`, `preview::sync_preferences`, and Settings → Keyboard edits).
- Added behavioral regression tests in `crates/strata-app/src/preview/tests/media_keys.rs` covering custom `media_seek_end` additions, removing `+` from `media_volume_step_up` while keeping `=`, live keymap updates on an already-open preview (both default and 10xer tables), and preserving `Home`/`End`/`Page Up`/`Page Down` after rebinding listing navigation commands.
