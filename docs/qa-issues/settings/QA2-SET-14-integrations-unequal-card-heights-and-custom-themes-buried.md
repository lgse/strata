---
id: QA2-SET-14
title: "Integrations catalog cards render with unequal heights in the 2-column grid, and `Your themes` custom themes sit at the bottom below all 95 built-in themes"
status: fixed
severity: P3
area: settings
source_pass: pass2
category: "UI/Visual Bug"
feature_nodes: [remote/file-providers/integrations, settings/themes]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-SET-14: Integrations catalog cards render with unequal heights in the 2-column grid, and `Your themes` custom themes sit at the bottom below all 95 built-in themes

## Summary

Two Settings layout/discoverability polish issues appear in live usage:
1. On Settings → `Integrations`, the 2-column catalog grid (`integrations-catalog-grid`) aligns cards to the top (`items_start()`) without equalizing row heights, so side-by-side cards (`KDE Connect` at `402×136` vs `LocalSend` at `402×148`) have visibly misaligned bottom borders (further exaggerated by `REM-12`'s missing `.max_lines(2)`).
2. On Settings → `Appearance`, custom themes under `"Your themes"` are appended beneath all 95 built-in themes (`y = 5680`), so a user who creates or owns custom themes cannot see them without scrolling past all 95 bundled themes or manually searching.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `qa-agent.sh ver-set` Accessibility tree:
    - Integrations catalog grid:
      ```text
      group#integration-kdeconnect-card role="panel" (312,268 402x136)
      group#integration-localsend-card role="panel" (726,268 402x148)
      ```
    - Appearance Theme Library with `"QA Custom"` created:
      ```text
      group#settings-theme-custom-row-qa-custom role="panel" (312,5680 816x56)
      ```

## Reproduction Steps

1. Launch Strata via `qa-drive.sh` or `qa-agent.sh`:
   ```json
   {"key":"ctrl+comma"}
   {"wait":{"dialog":"Settings"}}
   {"click":{"role":"button","name":"Integrations"}}
   {"query":"tree"}
   ```
   Observe `integration-kdeconnect-card` (`402x136`) and `integration-localsend-card` (`402x148`) have mismatched heights in the same row.
2. Add a custom theme (`qa-custom.toml`), switch to `Appearance settings`, and run `{"query":"tree"}` — observe `group#settings-theme-custom-row-qa-custom` sits at `y = 5680` below all 95 built-in themes.

## Expected vs Actual

- **Expected**:
  1. Cards in the same row of `integrations-catalog-grid` stretch to equal height (matching `main`'s uniform grid cells, paired with `REM-12`'s `.max_lines(2)` description cap).
  2. `"Your themes"` is easily discoverable — either listed above built-in themes or scrolled into view immediately after saving a new custom theme.
- **Actual**: Integrations cards in the same row have jagged bottom edges (`136 px` vs `148 px`), and `"Your themes"` is buried at `y = 5680` at the very bottom of the 95-theme list.

## Root Cause

- `crates/strata-app/src/settings_dialog/integrations/catalog.rs:45-53`: sets `.items_start()` on `integrations-catalog-grid` (explicitly preventing row cross-axis stretch), so each card shrinks to its content height instead of matching its row sibling.
- `crates/strata-app/src/settings_dialog/appearance_page.rs:348-366` (`build_catalog_cards`): pushes all bundled themes first and appends the `"Your themes"` header and custom theme rows at the end of `rows` (and saving a new custom theme never scrolls `settings-theme-catalog-scroll` to it).

## Proposed Fix

1. Remove `.items_start()` (use default stretch alignment, ensuring cards fill cell height with `.h_full()`) in `crates/strata-app/src/settings_dialog/integrations/catalog.rs:45-53` so cards in each grid row share equal bottom borders (while keeping expanded `Requirements` graceful if only one card expands, or stretching header/body consistently).
2. Place `"Your themes"` at the top of the Theme Library when custom themes exist (or scroll `settings-theme-catalog-scroll` to reveal a newly created custom theme on save) in `crates/strata-app/src/settings_dialog/appearance_page.rs:348-366`.
3. Verify via `query: tree` that `integration-kdeconnect-card` and `integration-localsend-card` report identical heights and that a newly saved custom theme is immediately visible.

## Resolution

- **Integrations catalog row alignment (`crates/strata-app/src/settings_dialog/integrations/catalog.rs`)**: Switched `integrations-catalog-grid` from `.items_start()` to `.items_stretch()` and added `.grow(1.0)` on each card's body so side-by-side cards in a row stretch to identical heights and keep their `Requirements` footers aligned flush at the bottom without stretching subsequent rows when one card expands `Requirements`. (On `upstream/main`, GTK `FlowBox` used `homogeneous(true)` with a vertical `SizeGroup` on card bodies.)
- **Custom themes discoverability (`crates/strata-app/src/settings_dialog/appearance_page.rs`, `crates/strata-app/src/settings_dialog/theme_editor/mod.rs`)**: Placed `"Your themes"` and custom theme rows above `"Built-in themes"` (localized across all 13 locales; both headings omitted when no custom themes match, and `"Built-in themes"` omitted when no bundled themes match), and scrolled `settings-theme-catalog-scroll` to the saved custom theme row in `finish_save` so newly saved themes are immediately visible even when the catalog was scrolled down. (Note: `upstream/main` appended a separate custom `FlowBox` after the 95 bundled themes without headings or scroll-on-save; surfacing `"Your themes"` at the top with a `"Built-in themes"` divider improves discoverability alongside `strata-next`'s inline custom theme management.)
- **Tests**: Added behavioral offscreen tests in `crates/strata-app/src/settings_dialog/integrations/tests.rs` (`catalog_grid_row_siblings_equalize_height_and_align_requirements_footer`) and `crates/strata-app/src/settings_dialog/theme_editor/tests.rs` (`custom_themes_appear_above_builtin_themes_and_reveal_on_save`).
