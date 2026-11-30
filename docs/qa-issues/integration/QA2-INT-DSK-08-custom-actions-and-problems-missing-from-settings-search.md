---
id: QA2-INT-DSK-08
title: "Installed custom actions and broken-action `PROBLEMS` are missing from Settings search"
status: fixed
severity: P2
area: integration
source_pass: pass2
category: "Parity Gap"
feature_nodes: [integration/custom-actions, settings/preferences]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-INT-DSK-08: Installed custom actions and broken-action `PROBLEMS` are missing from Settings search

## Summary

Settings search indexes only three static rows for the **Actions** page (`Custom actions`, `New custom action`, `Import custom action`) and never indexes installed custom actions or broken-action **PROBLEMS** entries. Searching Settings by an installed action's name, description, or broken directory ID returns `"No settings match your search."`.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Verified in `crates/strata-app/src/settings_dialog/search_index.rs:434-453`: the static `ROWS` table includes only `"custom-actions"`, `"new-action"`, and `"import-action"` for page `"actions"`, with no dynamic indexing of `ActionCatalog` actions or `ActionLoadFailure` problems.
  - Reproduced live in QA session `ver-int-dsk` on Rune `81d3d067` with both a valid installed action (`Printer Mark`, `group#settings-action-row-printer-mark`) and a broken manifest (`missing-tool`, `group#settings-action-problem-missing-tool`) loaded in Settings → **Actions**:
    ```text
    search-input#settings-search-field role="text" name="Search settings" text="Printer Mark" [focused]
    status#settings-search-status role="status bar" name="No settings match your search."
    label#settings-search-empty role="label" name="No settings match your search."
    ```
    Searching `"missing-tool"` likewise returned `"No settings match your search."`.

## Reproduction Steps

1. Start Strata (`"$QA" ver-int-dsk start --bus`).
2. Create a valid custom action named `"Printer Mark"` and a broken manifest directory named `"missing-tool"` under `$XDG_CONFIG_HOME/strata/actions/`.
3. Open Settings (`Ctrl+,`), visit **Actions** to verify both appear, then focus `Search settings` and type `Printer Mark`, followed by `missing-tool`:
   ```json
   {"click":{"role":"text","name":"Search settings"}}
   {"type":"Printer Mark"}
   {"query":"tree"}
   ```
4. Observe that both queries return `"No settings match your search."`.

## Expected vs Actual

- **Expected**: Per `features/integration/custom-actions.md` (`lgse/strata#1554`), installed custom actions (by name/description/id) and broken-action **PROBLEMS** entries participate in Settings search and navigate to / highlight the matching row on the **Actions** page.
- **Actual**: Only the three static header rows for the **Actions** page are searchable; dynamically loaded custom actions and problem entries are completely invisible to Settings search.

## Root Cause

- `crates/strata-app/src/settings_dialog/search_index.rs:434-453` builds search results purely from static `ROWS` entries (`"custom-actions"`, `"new-action"`, `"import-action"`) without appending dynamic entries from `app.custom_actions.catalog()` (loaded `actions` and `failures`).

## Proposed Fix

- Extend `settings_dialog::search_index` to dynamically append searchable entries for each loaded custom action (matching `name`, `id`, and `description`, targeting `settings-action-row-<id>` on the `"actions"` page) and each `ActionLoadFailure` (matching `directory` and error message, targeting `settings-action-problem-<directory>` on the `"actions"` page), ensuring `shared_registry(app)` is loaded when Settings search runs.
- Add unit tests in `crates/strata-app/src/settings_dialog/` verifying that searching by a custom action's name, description, or broken manifest directory name returns the corresponding Settings search hit and navigates to the **Actions** page.

## Resolution

- Appended dynamic `IndexRow::member` entries under `"custom-actions"` on the `"actions"` page in `crates/strata-app/src/settings_dialog/search_index.rs` for each loaded `ActionHandle` (matching `name`, `id`, and `description`) and each `ActionLoadFailure` (matching `directory`, localized/English error message, and `"problems"` / localized `"PROBLEMS"`), invalidated live via `IndexStamp`'s `ActionCatalog` pointer check.
- Updated `crates/strata-app/src/settings_dialog/actions/view.rs` to filter and wrap action and problem rows with `SettingsSearch::row` (preserving `settings-action-row-<id>` / `settings-action-problem-<directory>` keys while enabling scroll-into-view, jump flash highlight, and matched-title emphasis) and hide the `PROBLEMS` heading when no problem rows match.
- Added `follow_visible_search_page` in `crates/strata-app/src/settings_dialog/mod.rs` so an active search moves off an empty page if an async catalog load populates matches on another page.
- Added unit and hosted offscreen regression tests in `crates/strata-app/src/settings_dialog/search_index/tests.rs` and `crates/strata-app/src/settings_dialog/actions/tests.rs`.
