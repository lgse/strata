---
id: QA2-SET-07
title: "Theme Library collapses to a 4 px empty sliver with no empty-state text when `Search themes` has no matches"
status: fixed
severity: P2
area: settings
source_pass: pass2
category: "UI/Visual Bug"
feature_nodes: [settings/themes]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-SET-07: Theme Library collapses to a 4 px empty sliver with no empty-state text when `Search themes` has no matches

## Summary

When a query in Settings → Appearance → `Search themes` matches zero themes (or after deleting the only matching custom theme), `scroll-view#settings-theme-catalog-scroll` collapses to a `4 px` tall empty double-border sliver with no empty-state text — unlike `Search keybinds` (`"No matching shortcuts"`) and `Search settings` (`"No settings match your search."`).

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `qa-agent.sh ver-set` Accessibility tree after typing `"zzzzzz"` into `Search themes`:
    ```text
    scroll-view#settings-theme-catalog-scroll role="scroll pane" (312,206 816x4)
    ```
    Height collapsed to `4 px` (just `pb(look.space.xs)`) with zero child labels or empty-state message.

## Reproduction Steps

1. Launch Strata via `qa-drive.sh` or `qa-agent.sh`:
   ```json
   {"key":"ctrl+comma"}
   {"wait":{"dialog":"Settings"}}
   {"click":{"role":"button","name":"Appearance settings"}}
   {"click":{"role":"text","name":"Search themes"}}
   {"type":"zzzzzz"}
   {"query":"tree"}
   ```
2. Observe `scroll-view#settings-theme-catalog-scroll` has height `4 px` (`816x4`) and renders no empty-state label.

## Expected vs Actual

- **Expected**: When zero themes match the active search/filter combination, the Theme Library container displays a centered/padded localized empty-state message (e.g., `"No matching themes"`), matching `Search keybinds` and `Search settings`.
- **Actual**: `build_catalog_cards()` returns an empty `Vec`, and `theme_catalog_scroller()` renders an empty `col().pb(look.space.xs)` that collapses to `4 px` tall with no text.

## Root Cause

- `crates/strata-app/src/settings_dialog/appearance_page.rs:296-297, 350-367, 416-445`: `build_catalog_cards()` returns an empty `Vec<El>` when neither bundled nor custom themes pass `theme_matches()`, and `theme_catalog_scroller()` inserts no empty-state placeholder element when `cards.is_empty()`.

## Proposed Fix

1. In `theme_catalog_scroller()` (or `build_catalog_cards()`) in `crates/strata-app/src/settings_dialog/appearance_page.rs:416-445`, when `cards.is_empty()`, render a padded muted empty-state message (`tr("No matching themes")`) inside the card frame so it keeps a clean height and announces the empty state to assistive technology.
2. Add a localized catalog string if not already present (or reuse existing phrasing) and add an offscreen test asserting the empty-state label appears when searching `"zzzzzz"` in `Search themes`.

## Resolution

- Rendered a centered, padded `status` live-region empty state (`tr("No matching themes")`, key `settings-theme-catalog-empty`) inside `theme_catalog_scroller()` in `crates/strata-app/src/settings_dialog/appearance_page.rs` whenever `cards.is_empty()`, using semantic `Look` spacing, typography, and muted text tokens.
- Added `"No matching themes"` translations across all 13 `data/locales/*.json` catalogs.
- Added offscreen regression test `settings_dialog::tests::theme_catalog_shows_empty_state_when_search_has_no_matches` verifying the empty state appears on `"zzzzzz"` and clears back to theme cards when the search query is cleared.
