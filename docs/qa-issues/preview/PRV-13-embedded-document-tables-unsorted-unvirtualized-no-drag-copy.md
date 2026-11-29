---
id: PRV-13
title: "Embedded document tables open unsorted, 3-state sort cycle to unsorted, lack cell-range drag selection and row virtualization"
status: open
severity: P2
area: preview
source_pass: pass1
category: "Parity Gap"
feature_nodes: [preview/preview-panel/documents, preview/preview-panel/documents/odt]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# PRV-13: Embedded document tables open unsorted, 3-state sort cycle to unsorted, lack cell-range drag selection and row virtualization

## Summary

While standalone spreadsheets (`CSV`, `TSV`, `XLSX`, `ODS`) in `strata-next` use `SheetGrid` (which matches `main`), tables embedded inside rendered documents (`Markdown`, `HTML`, `DOCX`, `ODT`, `RTF`) use a separate `document_view::table` implementation with four parity gaps: they open unsorted instead of ascending by column 0, clicking a sorted header cycles 3 states (`Asc → Desc → Unsorted`) instead of toggling `Asc ↔ Desc`, all body rows are instantiated eagerly without virtualization, and cell-range drag selection + TSV clipboard copy are missing.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `qa-agent.sh ver-prv` repro on Rune `81d3d067` with `rich.md` containing table rows `Zebra`, `Alpha`, `Middle`: `query: tree` and `doc-rich-dark.png` confirm rows render in unsorted source order (`Zebra`, `Alpha`, `Middle`) with no sort indicator on column `Name`.
  - Source verified at:
    - `crates/strata-components/src/document_view/table/mod.rs:53-73`: initializes `sort: Vec::new()` and `order = (0..body_count as u32).collect()`.
    - `crates/strata-components/src/document_view/table/sort.rs:83-95`: `clicked` returns an empty `Vec` on the third click (`Asc → Desc → Unsorted`).
    - `crates/strata-components/src/document_view/table/render.rs:94-99`: eagerly builds all body rows without `virtual_rows(...)` and has no cell-range drag/TSV copy handler.

## Reproduction Steps

1. Open a rendered document (`rich.md`, `report.docx`, or `report.odt`) containing a multi-row table whose first column is not already sorted (`Zebra`, `Alpha`, `Middle`):
   ```bash
   export STRATA_QA_REPO=/home/wmfeht/dev/strata-next
   "$QA" ver-prv start --pref single_click_previews=true --pref browser_mode=list
   "$QA" ver-prv send '{"select":{"entry":"rich.md"}}' '{"sleep":300}' '{"query":"tree"}'
   ```
2. Observe the table opens unsorted (`Zebra`, `Alpha`, `Middle`) with no ascending sort indicator on column 0.
3. Click the `Name` header three times: observe it cycles `Asc → Desc → Unsorted` instead of toggling `Asc ↔ Desc`.
4. Attempt to drag-select a rectangular range of cells and press `Ctrl+C` (no cell-range selection or TSV copy occurs).
5. Open an ODT/DOCX document containing an embedded table with hundreds of rows and observe eager row instantiation.

## Expected vs Actual

- **Expected**: Matching `main` (`src/ui/table_view.rs:136-138`, shared between standalone spreadsheets and embedded document tables) and `strata-next`'s own `SheetGrid`: embedded tables open sorted ascending by column 0, toggle `Asc ↔ Desc` on header click (preserving secondary `Shift+click` sort across scroll via `DocumentState`'s persistent `tables` map), virtualize rows for large tables, and support cell-range drag selection + TSV clipboard copy.
- **Actual**: Embedded tables open unsorted, 3-state cycle back to unsorted, eagerly instantiate every body row in `render.rs`, and lack cell-range drag selection and TSV copy.

## Root Cause

- `crates/strata-components/src/document_view/table/mod.rs:53-73` (`TableState::new`): initializes `sort: Vec::new()` rather than sorting ascending by column 0.
- `crates/strata-components/src/document_view/table/sort.rs:83-95` (`clicked`): cycles `Asc → Desc → Unsorted` unlike `crates/strata-components/src/sheet_grid/sort.rs:78`.
- `crates/strata-components/src/document_view/table/render.rs:94-99`: iterates all `order` rows directly instead of virtualizing large tables, and renders plain text cells without rectangular range-selection/TSV copy support.
- Reference `main`: `src/ui/table_view.rs:136-138`.

## Proposed Fix

1. Share sort initialization and `clicked` toggle logic with `crates/strata-components/src/sheet_grid/sort.rs` (open ascending on column 0 when body rows exist, toggle `Asc ↔ Desc` on primary header clicks while keeping `Shift+click` secondary sort columns persisted in `DocumentState::tables` so `PRV-35` remains fixed).
2. Virtualize body rows for large embedded tables in `crates/strata-components/src/document_view/table/render.rs` (e.g., capping height with `virtual_rows` once row count exceeds a threshold, or embedding a shared `SheetGrid` core).
3. Add rectangular cell-range drag selection and `Ctrl+C` TSV clipboard export to embedded tables.
4. Add unit/component tests covering initial sort order, `Asc ↔ Desc` toggle + persistent `Shift+click` secondary sort, large-table virtualization, and cell-range TSV copy.
