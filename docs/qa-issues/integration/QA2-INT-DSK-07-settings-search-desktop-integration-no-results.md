---
id: QA2-INT-DSK-07
title: "Searching Settings for `\"desktop integration\"` returns zero results"
status: fixed
severity: P2
area: integration
source_pass: pass2
category: "Parity Gap"
feature_nodes: [integration/portal-file-chooser/setup, settings/preferences]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-INT-DSK-07: Searching Settings for `"desktop integration"` returns zero results

## Summary

Typing `"desktop integration"` into Settings search returns `"No settings match your search."`, even though the section heading on Settings → **General** is literally **DESKTOP INTEGRATION** (**System file manager**). This violates the shipped specification (`lgse/strata#1975`) that searching Settings for `"desktop integration"` finds General → **System file manager**.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Verified in `crates/strata-app/src/settings_dialog/search_index.rs:265-278`: the `"desktop"` row (`"System file manager"`) has keywords `"configure portal file chooser open save dialog default file manager"` — omitting `"desktop integration"`. Only `"udiskie-unlock"` (lines `272-278`) includes `"desktop integration"`, and that row is hidden whenever `udiskie` is unavailable.
  - Reproduced live in QA session `ver-int-dsk` on Rune `81d3d067`:
    ```text
    search-input#settings-search-field role="text" name="Search settings" text="desktop integration" [focused]
    status#settings-search-status role="status bar" name="No settings match your search."
    label#settings-search-empty role="label" name="No settings match your search."
    ```

## Reproduction Steps

1. Start Strata (`"$QA" ver-int-dsk start --bus`).
2. Open Settings (`Ctrl+,`), focus `Search settings`, and type `desktop integration`:
   ```json
   {"key":"ctrl+comma"}
   {"click":{"role":"text","name":"Search settings"}}
   {"type":"desktop integration"}
   {"query":"tree"}
   ```
3. Observe `label#settings-search-empty` displaying `"No settings match your search."`.

## Expected vs Actual

- **Expected**: Per `features/integration/portal-file-chooser/setup.md` (`lgse/strata#1975`), searching Settings for `"desktop integration"` finds General → **System file manager**.
- **Actual**: Searching `"desktop integration"` returns zero results whenever the `udiskie-unlock` row is not visible.

## Root Cause

- `crates/strata-app/src/settings_dialog/search_index.rs:265-271`:
  ```rust
  row!(
      "desktop",
      "general",
      "desktop-integration",
      "System file manager",
      "configure portal file chooser open save dialog default file manager",
  ),
  ```
  The search matcher checks title and keywords, not the group key (`"desktop-integration"`) or the rendered section heading `"DESKTOP INTEGRATION"`, and `"desktop integration"` was omitted from the keywords string.

## Proposed Fix

- Add `"desktop integration"` (and `"reveal in file manager omarchy"` if helpful) to the keywords of `row!("desktop", ...)` in `crates/strata-app/src/settings_dialog/search_index.rs:265-271` (and consider indexing localized section titles automatically across all Settings groups so searching any visible section heading always matches its rows).
- Add a unit test in `crates/strata-app/src/settings_dialog/` searching `"desktop integration"` with `udiskie_available = false` and asserting the `"desktop"` (`"System file manager"`) row is returned.

## Resolution

- Indexed every Settings section's English and localized heading text as row keywords in `crates/strata-app/src/settings_dialog/search_index.rs` (backed by a `section_heading` lookup verified against `controls::heading_with_top`), so searching `"desktop integration"` or any localized visible section heading (e.g., French `"Intégration au bureau"`, German `"Desktop-Integration"`, Japanese `"デスクトップ統合"`) matches General → **System file manager** (`"desktop"`) even when `udiskie` is unavailable.
- Added behavioral regression tests in `crates/strata-app/src/settings_dialog/search_index/tests.rs` verifying English and localized searches with `udiskie = false`, Enter/jump navigation to `("general", Some("desktop"))`, and section-heading ranking against keyboard shortcuts.
