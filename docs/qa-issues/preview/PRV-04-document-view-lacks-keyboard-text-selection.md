---
id: PRV-04
title: "Rendered DocumentView lacks keyboard text selection and Right collapse"
status: fixed
severity: P1
area: preview
source_pass: pass1
category: "Parity Gap"
feature_nodes: [preview/preview-panel/documents]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: ["anomalyco/rune#542"]
consolidated_ids: []
---

# PRV-04: Rendered DocumentView lacks keyboard text selection and Right collapse

## Summary

Rendered document previews (`Markdown`, `DOCX`, `ODT`, `RTF`, `HTML`) do not support keyboard caret navigation, keyboard text selection (`Shift+Arrows`, `Shift+Home/End`, `Ctrl+Shift+Left/Right`), or collapsing an active selection with `Right`. While `CodeView` implements a keyboard caret model in `code_view/caret.rs`, `DocumentView`'s key handler ignores all `Shift`-modified keys.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified in `crates/strata-components/src/document_view/mod.rs:205-274`: `scroll_key_in` returns `false` immediately on line `243` (`if m.alt || m.shift { return false; }`), handles `Home`/`End` as full-document scroll edges (lines `260-271`) instead of line-edge movement, and has no handler for `Key::Right` collapsing an active selection. Note: Rune already provides `.selectable(true)`, `El::selection_group(true)`, and `El::caret_browsing(true)` (`#2104`) on `81d3d067`; upstream `anomalyco/rune#542` tracks related PDF/positioned-text accessibility work, so `DocumentView` keyboard selection is implementable on Strata's side today.

## Reproduction Steps

1. Open a Markdown, DOCX, ODT, RTF, or HTML file in the preview panel and focus the rendered `DocumentView` (`document#preview-document`).
2. Press `Shift+Down`, `Shift+Right`, `Shift+End`, or `Ctrl+Shift+Right`.
3. Drag-select text in the rendered document, then press `Right`.

## Expected vs Actual

- **Expected**: Matching `main` (`src/ui/virtual_preview/keyboard.rs` and `features/preview/preview-panel/documents/index.md`), keyboard users can place and extend text selection across virtualized document rows via `Shift+Arrows`, `Shift+Home/End`, and `Ctrl+Shift+Left/Right`, move to line edges with `Home`/`End`, collapse an active selection with `Right`, and copy the selection with `Ctrl+C`.
- **Actual**: All `Shift`-modified arrow/Home/End keys return `false` and do nothing; `Home`/`End` scroll to the top/bottom of the document; `Right` does not collapse an active selection.

## Root Cause

- `crates/strata-components/src/document_view/mod.rs:205-274`: `key_in` handles only `Ctrl+A`, `Ctrl+C` (for whole-document selection), and bare `Left` (`DocumentIntent::Leave`), then delegates to `scroll_key_in`.
- `crates/strata-components/src/document_view/mod.rs:243`: `if m.alt || m.shift { return false; }` drops all `Shift+...` selection keys.
- `DocumentState` (`crates/strata-components/src/document_view/state.rs`) has no document-unit caret/anchor/head model comparable to `crates/strata-components/src/code_view/caret.rs`.
- Reference `main`: `src/ui/virtual_preview/keyboard.rs`.

## Proposed Fix

1. Add a document-unit caret and selection model `(anchor: DocPos, head: DocPos)` across virtualized text units to `DocumentState` (or integrate Rune's `El::caret_browsing(true)` / `selection_group(true)` with cross-virtual-row selection tracking, sharing logic with `PRV-14` for multi-unit selection).
2. Handle `Shift+Up/Down/Left/Right`, `Shift+Home/End`, `Ctrl+Shift+Left/Right` (using grapheme-cluster stepping), and `Right` collapsing an active selection in `crates/strata-components/src/document_view/mod.rs::key_in`.
3. Add component tests in `crates/strata-components/src/document_view/` extending selection across multiple virtualized rows (including scrolled-out rows), collapsing with `Right`, and copying via `Ctrl+C`.

## Resolution

- Added a document-unit caret and selection model (`DocPos`, `caret.rs`) to `DocumentView` / `DocumentState` supporting `Shift+Left/Right` (extended grapheme cluster stepping via `unicode-segmentation`), `Ctrl+Shift+Left/Right` (grapheme-safe word stepping), `Shift+Up/Down` (line and cross-unit stepping preserving grapheme column), `Home`/`End` (line-edge movement in default mode, document-edge scroll in 10xer `document_home_end` mode), `Ctrl+Home`/`Ctrl+End` and `Ctrl+Shift+Home`/`Ctrl+Shift+End` (document-edge movement and scrolling), `Right` collapsing keyboard, pointer drag, and `Ctrl+A` selections (or advancing an active caret), `Left` collapsing standalone selections or emitting `DocumentIntent::Leave` when hosted, and model-backed `Ctrl+C` copying across scrolled-out virtual rows, inline math, code blocks, and embedded tables.
- Rendered non-anchor multi-unit selection highlights using semantic `Kit::selection()` tokens via `TextHighlight` without double-blending the Rune-selected anchor unit, kept the moving head scrolled into view, reconciled external selection clears via `on_selection_change`, and wired `document_home_end` and context-menu selection restoration in `strata-app`.
- Added component tests in `crates/strata-components/src/document_view/tests/keyboard.rs` and an end-to-end `strata-app` test in `crates/strata-app/src/preview/tests/text_polish.rs` covering both default and 10xer modes.
