---
id: QA2-OPS-XFR-05
title: "Archive preview file list (list-box#preview-archive) has an empty accessible name"
status: fixed
severity: P3
area: operations
source_pass: pass2
category: "Accessibility Bug"
feature_nodes: [operations/archives/preview, app/accessibility]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-OPS-XFR-05: Archive preview file list (`list-box#preview-archive`) has an empty accessible name

## Summary

The file list inside the Archive Preview drawer (`list-box#preview-archive`) is exposed to AccessKit / AT-SPI2 with an empty accessible name (`""`) and no description, because `crates/strata-app/src/preview/labels.rs:121` explicitly sets `labels.list = String::new()`. Screen readers announce an unlabeled list when focus moves into the archive contents.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Reproduced live in `ver-ops-xfr` on Rune `81d3d067` by opening Archive Preview on `archives_test/valid.zip`:
    ```text
    group#preview-archive-preview role="panel" (802,72 398x656)
      group#preview-archive-crumbs role="panel" (808,78 386x20)
        label#preview-archive-crumb-current role="label" name="Contents" (808,78 74x20)
      label#preview-archive-count role="label" name="1 file, 1 folder" (808,102 386x12)
      list-box#preview-archive role="list" (808,118 386x604)
    ```
    `list-box#preview-archive` has neither `name` nor `description`.
  - Verified in `crates/strata-app/src/preview/labels.rs:116-125` (`labels.list = String::new();` at line `121`) and `crates/strata-components/src/viewers/archive/mod.rs:378` (`.name(a.labels.list.clone())`).

## Reproduction Steps

1. Place a valid archive (e.g., `valid.zip`) in a directory and open Strata in Columns view.
2. Select `valid.zip`, press `Return` (or `Space`) to open the Archive Preview drawer, and inspect the AccessKit tree:
   ```json
   {"select":{"entry":"archives_test"}}
   {"wait":{"entries":{"contains":["valid.zip"]},"dir":"archives_test"},"message":"archives_test"}
   {"select":{"entry":"valid.zip","dir":"archives_test"}}
   {"key":"Return"}
   {"wait":{"preview":true},"message":"zip preview"}
   {"query":"tree"}
   ```
3. Inspect the `list-box#preview-archive` node.

## Expected vs Actual

- **Expected**: `list-box#preview-archive` carries a localized accessible name such as `tr("Archive contents")` (or `tr("Contents")`), matching file-browser lists (`name="<dir>" description="Files"`) and Open With (`name="Applications"`).
- **Actual**: `list-box#preview-archive` is exposed as `list-box#preview-archive role="list"` with an empty accessible name and no description.

## Root Cause

- `crates/strata-app/src/preview/labels.rs:116-125` initializes `ArchiveLabels::default()` and explicitly overwrites `labels.list = String::new();` at line `121`.
- `crates/strata-components/src/viewers/archive/mod.rs:378` forwards `.name(a.labels.list.clone())` verbatim onto the `Collection` list-box, leaving the AccessKit node unnamed.

## Proposed Fix

- Set `labels.list = tr("Archive contents")` (or `tr("Contents")`, reusing existing translations or adding the key across locale files) in `crates/strata-app/src/preview/labels.rs:121`.
- Add an accessibility assertion in `crates/strata-app/src/preview/tests.rs` (or `crates/strata-components/src/viewers/archive/tests.rs`) confirming `list-box#preview-archive` exposes a non-empty accessible name.

## Resolution

- Set `labels.list = tr("Archive contents")` in `crates/strata-app/src/preview/labels.rs` instead of clearing it to `String::new()`, matching `ArchiveLabels::default()`.
- Added localized `"Archive contents"` translations across all 13 catalogs under `data/locales/`.
- Added regression test `archive_preview_list_exposes_localized_accessible_name` in `crates/strata-app/src/preview/archive/tests.rs` asserting `list-box#preview-archive` exposes `name = "Archive contents"` in the AccessKit tree.
