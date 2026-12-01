---
id: REM-12
title: "Catalog card descriptions are not clamped to 2 lines in Settings → Integrations"
status: fixed
severity: P3
area: remote
source_pass: pass1
category: "Parity Gap"
feature_nodes: [remote/file-providers/integrations]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# REM-12: Catalog card descriptions are not clamped to 2 lines in Settings → Integrations

## Summary

Catalog cards in Settings → Integrations render their description with unconstrained line wrapping instead of clamping and ellipsizing at 2 lines as specified and implemented on `main`. Even short bundled descriptions expand to 3–4 lines, and long descriptions (up to the 400-byte catalog limit) stretch cards vertically across hundreds of pixels (compounding severely with `QA2-REM-03` at `text_size=24`).

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `ver-rem` session with custom catalog (`STRATA_INTEGRATION_CATALOG=/tmp/strata-qa-catalog`) at default `1200×760`:
    - `Cloud Sync Drive` (266-char description) renders 10 wrapped lines inside `group#integration-cloud-sync-card (312,494 402x220)`, description label bounds `(378,538 209x120)`.
    - `Git Status Helper` (66-char description) renders 3 wrapped lines (`209x36`), and `KDE Connect` renders 3 wrapped lines (`402x136`) (`rem12-integrations-catalog.png`).

## Reproduction Steps

1. Start Strata (either with the bundled catalog or with `STRATA_INTEGRATION_CATALOG` containing a 200–400 character description).
2. Open Settings (`{"key":"ctrl+comma"}`) and click `Integrations` (`{"click":{"role":"button","name":"Integrations"}}`).
3. Scroll to the `CATALOG` grid and inspect card heights and description line counts via `{"query":"tree"}` and screenshot.

## Expected vs Actual

- **Expected**: Matching `main` (`description.set_lines(2)` + `EllipsizeMode::End`) and `features/remote/file-providers/integrations.md`, each catalog card description clamps to at most 2 lines with trailing ellipsis.
- **Actual**: Catalog card descriptions wrap onto arbitrarily many lines (3–4 lines on bundled entries, 10+ lines on 260-char entries at default text size, and up to 770 px tall at `text_size=24`).

## Root Cause

- `crates/strata-app/src/settings_dialog/integrations/catalog.rs:183`: `catalog_card` builds the description via `note_text(look, tr(&entry.description), false)`.
- `crates/strata-app/src/settings_dialog/integrations/view.rs:200-211`: `note_text` applies `.wrap()` without `.max_lines(2)`, even though Rune's `text(...)` supports `.max_lines(usize)` (already used in `columns/badge.rs` and `icons_grid/tile.rs`).
- **Main reference**: `src/ui/settings/integrations.rs:447-450`.

## Proposed Fix

1. Apply `.max_lines(2)` to the description text element in `crates/strata-app/src/settings_dialog/integrations/catalog.rs:183` (either chained directly on `note_text(...)` or via a dedicated helper so inline error notes remain unclamped).
2. Add a layout geometry regression test in `crates/strata-app/src/settings_dialog/integrations/tests.rs` with a 300+ character catalog description asserting the description height does not exceed 2 lines.

## Resolution

Applied `.wrap_anywhere().max_lines(2)` (matching `main`'s `WrapMode::WordChar`, 2-line limit, and trailing end ellipsis) to the catalog card description in `crates/strata-app/src/settings_dialog/integrations/catalog.rs` while keeping `note_text` unclamped for inline error messages and requirement notes. Added an offscreen regression test in `crates/strata-app/src/settings_dialog/integrations/tests.rs` verifying 2-line clamping with ellipsis for long descriptions and unbroken tokens (including at `text_size=24`), full accessible text preservation, and unclamped wrapping for inline error notes.
