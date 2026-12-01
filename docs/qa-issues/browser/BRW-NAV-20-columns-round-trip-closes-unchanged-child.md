---
id: BRW-NAV-20
title: "Round-tripping through List with Mirror columns selection off closes an open child column even when selection did not change"
status: fixed
severity: P3
area: browser
source_pass: pass1
category: "Main Bug (Still Present)"
feature_nodes: [browser/navigation]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# BRW-NAV-20: Round-tripping through List with Mirror columns selection off closes an open child column even when selection did not change

## Summary

With **Mirror columns selection** disabled (`mirror_columns_selection = false`), if a parent column has one folder selected while a different child column is open, switching from Columns to List (`Ctrl+3`) and immediately back to Columns (`Ctrl+1`) without changing selection closes the open child column and opens the selected folder instead. This `main` bug (`lgse/strata#2070`) persists identically in `strata-next`.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `ver-brw-nav` run on Rune `81d3d067` with `--pref mirror_columns_selection=false`:
    - Before `Ctrl+3`: `panes: [{"name":"strata-qa-fixture-EvVyC4","selected":["deep"]}, {"name":"documents","selected":[]}]`.
    - After `Ctrl+3` then `Ctrl+1` (zero selection changes): `panes: [{"name":"strata-qa-fixture-EvVyC4","selected":["deep"]}, {"name":"deep","selected":[]}]` — `documents` was closed and replaced by `deep`.
  - Source check: `crates/strata-fs/src/app/browser/columns.rs:222-270` (`follow_selection_on_return`) truncates `depth + 1` whenever `open_child` is not in `selected`, regardless of whether selection changed while in List/Icons.

## Reproduction Steps

1. Start a live QA session with `mirror_columns_selection=false` and at least two folders (`deep`, `documents`):
   ```bash
   "$QA" ver-brw-nav restart --pref mirror_columns_selection=false
   "$QA" ver-brw-nav send '{"click":{"entry":"documents"}}' '{"wait_ms":200}'
   "$QA" ver-brw-nav send '{"key":"Left"}' '{"key":"Up"}' '{"wait_ms":150}'
   ```
   (Column 0 now has `deep` selected while Column 1 still shows `documents`.)
2. Switch to List and immediately back to Columns without touching selection:
   ```bash
   "$QA" ver-brw-nav send '{"key":"ctrl+3"}' '{"wait_ms":150}' '{"key":"ctrl+1"}' '{"wait_ms":150}' | jq '{panes: [.app.panes[] | {name, selected}]}'
   ```

## Expected vs Actual

- **Expected**: Returning to Columns without having changed the selection in List/Icons preserves the already-open child column (`documents`) when Mirror columns selection is off (`lgse/strata#2070`).
- **Actual**: `follow_selection_on_return` truncates `documents` and opens `deep` in column 1 even though the user never changed selection.

## Root Cause

- `strata-next` (shared `strata-fs`, identical to `main`): `crates/strata-fs/src/app/browser/columns.rs:222-270` (`Browser::follow_selection_on_return`) checks only whether `open_child` matches the currently selected entry at `depth`, without tracking whether selection actually changed while in List/Icons view.

## Proposed Fix

1. Track whether selection changed after leaving Columns (or record the pre-switch selection snapshot when switching away from Columns) and skip `follow_selection_on_return` truncation when returning unchanged with `mirror_columns_selection == false`.
2. Add a unit test in `crates/strata-fs/src/app/browser/tests/navigation/returning_columns.rs` verifying that Columns → List → Columns with unchanged selection preserves an open child column differing from the selected folder.

## Resolution

Recorded a `ColumnsDeparture` snapshot (`depth`, `parent_location`, `open_child`, `selection_revision`, and `navigation_generation`) on `Browser::leave_columns()` whenever switching away from Columns view (`shell::show_view`). On return to Columns (`Browser::follow_selection_on_return(mirrors)`), when `columns_mirror_selection` is disabled, an open child column is preserved if neither selection nor navigation changed while away and the open child is still listed as a visible directory (rebasing the snapshot across external renames). Selection/navigation changes, missing/replaced child folders, or returning with mirroring enabled continue to truncate/reopen as before. Added unit coverage in `crates/strata-fs/src/app/browser/tests/navigation/returning_columns.rs` and an end-to-end view-switching test in `crates/strata-app/src/appearance/tests.rs`.
