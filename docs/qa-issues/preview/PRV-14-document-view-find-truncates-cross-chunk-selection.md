---
id: PRV-14
title: "Find in DocumentView truncates selection when a match spans multiple split units"
status: fixed
severity: P2
area: preview
source_pass: pass1
category: "Rune Bug"
feature_nodes: [preview/preview-panel/find]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: ["anomalyco/rune#542"]
consolidated_ids: []
---

# PRV-14: Find in DocumentView truncates selection when a match spans multiple split units

## Summary

Long paragraphs in `DocumentView` are split into virtualized units at the 2 KiB chunk boundary. Although `DocumentState::find` matches phrases that cross a unit boundary, `DocumentState::select_current` clamps the active text selection to the end of `m.start.unit`, so closing Find (`Escape`) and pressing `Ctrl+C` copies only the prefix from the first chunk instead of the full match.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified directly in `crates/strata-components/src/document_view/state.rs:466-480`:
  ```rust
  let len = self.shown(m.start.unit).0.len();
  let end = if m.end.unit == m.start.unit {
      m.end.offset
  } else {
      len
  };
  let row = self.row_key(m.start.unit);
  self.pending.push(Request::Reveal(row.clone()));
  self.pending
      .push(Request::Select(format!("{row}/t"), m.start.offset..end));
  ```
  Note: Cross-linked to `anomalyco/rune#542` for related positioned-text/selection accessibility tracking, while Strata's own multi-unit selection representation (`Request::Select` + `DocumentContent::copy`) can be fixed directly in `strata-components`.

## Reproduction Steps

1. Create a Markdown document containing a paragraph longer than 2 KiB where a target phrase (`CROSS_CHUNK_TARGET_PHRASE`) straddles the 2 KiB unit split boundary.
2. Open the document in the preview panel, press `Ctrl+F`, and type `CROSS_CHUNK_TARGET_PHRASE`.
3. Confirm the match is found, press `Escape` to close Find (leaving the match selected), then press `Ctrl+C` and inspect the clipboard contents.

## Expected vs Actual

- **Expected**: Matching `main` (`src/ui/virtual_preview/find.rs`), the entire matched phrase spanning `m.start` through `m.end` across both split units is selected and copied by `Ctrl+C`.
- **Actual**: `select_current()` only emits a single-element `Request::Select(format!("{row}/t"), m.start.offset..len)`, truncating the selection at the end of `m.start.unit` so `Ctrl+C` drops the portion in `m.end.unit`.

## Root Cause

- `crates/strata-components/src/document_view/state.rs:466-480` (`select_current`) constructs a single-node `Request::Select(key, Range<usize>)` targeting only `m.start.unit`'s `"t"` text node, clamping `end` to `len` whenever `m.end.unit != m.start.unit`.
- `DocumentState`'s selection model only drives a single Rune text node per Find selection instead of selecting across the `selection_group` from `(m.start.unit, m.start.offset)` to `(m.end.unit, m.end.offset)`.
- Reference `main`: `src/ui/virtual_preview/find.rs`.

## Proposed Fix

1. Extend `Request::Select` (and `DocumentState`'s active selection state, coordinated with `PRV-04`) to support multi-unit ranges `((start_unit, start_offset), (end_unit, end_offset))` across `DocumentView`'s `selection_group` (e.g. via Rune's multi-node `Tx::set_text_selection` / range selection across mounted unit rows, and falling back to `DocumentContent` for copying when endpoints span virtualized rows).
2. Update `DocumentState::select_current` (`crates/strata-components/src/document_view/state.rs:466-480`) to select the full match span from `m.start` to `m.end`.
3. Add a unit test in `crates/strata-components/src/document_view/` searching for a phrase crossing a 2 KiB unit split and asserting `Escape` → `Ctrl+C` copies the complete matched string.

## Resolution

Updated `DocumentState`'s Find selection pipeline (`Request::Select(DocPos, DocPos)`, `select_current`, and `flush`) in `crates/strata-components/src/document_view/state.rs` to apply the full `(m.start, m.end)` document range through `DocumentState::apply_caret`. Multi-unit Find matches now drive Rune's native text selection on the first non-empty unit (resolving `/t` or `/wide/t` based on wrap state), paint selection highlights across continuation units without double-blending, preserve the full multi-unit selection across `Escape` / `find_end`, copy the complete matched text (including virtualized rows) on `Ctrl+C`, and support `Shift+Arrow` extension and `Enter` / `Shift+Enter` match stepping cleanly. Added behavioral regression tests in `crates/strata-components/src/document_view/tests/find.rs` and `crates/strata-app/src/preview/tests/find.rs`.
