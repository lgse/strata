---
id: QA2-REM-03
title: "Integrations catalog 320 px column floor ignores text_size, crushing cards into unreadable vertical ribbons at text_size=24"
status: fixed
severity: P2
area: remote
source_pass: pass2
category: "UI/Visual Bug"
feature_nodes: [remote/file-providers/integrations, browser/view-modes/text-size]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-REM-03: Integrations catalog 320 px column floor ignores text_size, crushing cards into unreadable vertical ribbons at text_size=24

## Summary

The Settings → Integrations catalog grid calculates its column count using a fixed unscaled `MIN_COLUMN_WIDTH = 320.0` against physical `content_width()`. At `text_size=24` inside a standard `1200×760` window, Settings collapses its sidebar to the compact icon rail (`56 px`), leaving `1,056 px` of content width, so the grid fits **3 columns** (`344 px` per card). After subtracting the logo tile and `"Install"` button (`143 px` wide), titles and descriptions are squeezed into `121 px`-wide vertical ribbons (`949 px` tall card for a 260-char description, taller than the window itself).

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `ver-rem` session launched with `--pref text_size=24 --env STRATA_INTEGRATION_CATALOG=/tmp/strata-qa-catalog` (4 entries) at `1200×760`:
    ```text
    group#integrations-catalog-grid role="panel" (100,867 1056x1301)
      group#integration-cloud-sync-card role="panel" (100,867 344x949)
        label role="label" name="Cloud Sync Drive" (158,877 121x111)
        label role="label" name="Keep folders synchronized with your cloud drive..." (158,994 121x770)
        button#integration-cloud-sync-install role="button" name="Install Cloud Sync Drive" (291,877 143x45)
      group#integration-git-helper-card role="panel" (456,867 344x355)
        label role="label" name="Git Status Helper" (514,877 121x111)
        label role="label" name="Show live Git modified, staged, and ignored badges in repositories." (514,994 121x176)
        button#integration-git-helper-install role="button" name="Install Git Status Helper" (647,877 143x45)
    ```
  - Every card title wraps one word per line (`121×111`), even the short 1-sentence `Git Status Helper` description wraps to `121×176`, and `Cloud Sync Drive` stretches to `344×949` (`121×770` description ribbon).

## Reproduction Steps

1. Prepare a catalog directory (`STRATA_INTEGRATION_CATALOG=/tmp/strata-qa-catalog`) with 3–4 entries (or use the bundled catalog).
2. Start Strata at `1200×760` with large text:
   ```bash
   qa-agent.sh ver-rem start --pref text_size=24 --env STRATA_INTEGRATION_CATALOG=/tmp/strata-qa-catalog
   ```
3. Open Settings (`{"key":"ctrl+comma"}`), navigate to Integrations (`{"click":{"role":"button","name":"Integrations"}}`), and inspect `group#integrations-catalog-grid` via `{"query":"tree"}` and screenshot.

## Expected vs Actual

- **Expected**: The catalog grid scales its minimum column width (and card header stacking breakpoint) with the active text scale factor so large-text users drop smoothly to 2 or 1 column rather than squeezing card copy into ~121 px ribbons.
- **Actual**: At `text_size=24` in a `1200×760` window, `grid_columns` selects 3 columns (`344 px` each) and `catalog_card_body` keeps the `143 px` `"Install"` button inline beside the text (because `layout.narrow_controls` is `false` at `logical_width ≈ 630 > 620`), crushing text into `121 px`-wide vertical ribbons.

## Root Cause

- `crates/strata-app/src/settings_dialog/integrations/catalog.rs:25,67-77`:
  ```rust
  const MIN_COLUMN_WIDTH: f32 = 320.0;
  ...
  fn grid_columns(layout: ResponsiveLayout, shown: usize) -> usize {
      let content_w = layout.content_width();
      let fit = (((content_w + GRID_GAP) / (MIN_COLUMN_WIDTH + GRID_GAP)).floor() as usize)
          .clamp(1, MAX_COLUMNS);
      fit.min(shown.max(1))
  }
  ```
  `ResponsiveLayout` (`crates/strata-app/src/settings_dialog/responsive.rs:52-54,84-87`) already computes `scale = text_size / DEFAULT` and `logical_width = dialog_width / scale`, **but** `layout.content_width()` returns unscaled physical `dialog_width - rail_width - pad_x * 2.0`, and `grid_columns` divides it by unscaled `MIN_COLUMN_WIDTH = 320.0`.
- Compounding factor: `catalog.rs:194` passes `layout.narrow_controls` (based on dialog-wide `logical_width < 620.0`, not per-card width!) to `catalog_card_body`, so individual `344 px` cards never stack their `"Install"` button below the copy when `logical_width` is `630 px`.

## Proposed Fix

1. Expose the active text scale (or a `logical_content_width()` method dividing `content_width()` by `scale`) on `ResponsiveLayout` in `crates/strata-app/src/settings_dialog/responsive.rs` (also factoring in `LookParams.text_scale` once `SET-01` lands).
2. In `crates/strata-app/src/settings_dialog/integrations/catalog.rs:67-77`, compute `fit` against `MIN_COLUMN_WIDTH * scale` (or `layout.logical_content_width() / MIN_COLUMN_WIDTH`), and compute per-card stacking in `catalog_card` from the actual card width (`card_width / scale < NARROW_CARD_THRESHOLD`) rather than dialog-wide `layout.narrow_controls`.
3. Add a unit test in `crates/strata-app/src/settings_dialog/integrations/tests.rs` asserting `grid_columns` drops to 1–2 columns at `text_size=24` and `1200×760` and that card copy maintains a reasonable minimum width.

## Resolution

- Exposed the active combined typography `scale` factor on `ResponsiveLayout` in `crates/strata-app/src/settings_dialog/responsive.rs`.
- Updated `grid_columns` in `crates/strata-app/src/settings_dialog/integrations/catalog.rs` to scale `MIN_COLUMN_WIDTH` by `layout.scale.max(1.0)`, dropping a `1200×760` catalog grid from 3 squeezed columns to 1 full-width column at `text_size=24` while preserving 2 columns at normal desktop text sizes (`13–14 px`).
- Replaced the dialog-wide `layout.narrow_controls` check in `catalog_card` with per-card `card_stacks_action(layout, cols)`, stacking the card's trailing action below copy whenever the individual card width drops below `NARROW_CARD_WIDTH * layout.scale.max(1.0)`.
- Added unit and live offscreen rendering tests in `crates/strata-app/src/settings_dialog/integrations/tests.rs`.
