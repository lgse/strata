---
id: PRV-03
title: "Rendered DocumentView does not use the focusable, accessible document-position scrollbar"
status: fixed
severity: P1
area: preview
source_pass: pass1
category: "Parity Gap"
feature_nodes: [preview/preview-panel/documents/scrollbar]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# PRV-03: Rendered DocumentView does not use the focusable, accessible document-position scrollbar

## Summary

Rendered documents (`Markdown`, `DOCX`, `ODT`, `RTF`, `HTML`) in `DocumentView` use an overlay, `a11y_hidden()`, unfocusable pixel-offset `Bar` instead of the dedicated non-overlaying, keyboard-focusable, document-unit position scrollbar that `main` shares across both source and rendered documents. Additionally, Rune `81d3d067` (via PR `#2860`, closing `anomalyco/rune#2847`) now maps `El::role("scrollbar")` to `accesskit::Role::ScrollBar`, unblocking true `ScrollBar` accessibility semantics for both `DocumentView` and `CodeView` (which currently works around `#2847` with `.role("slider")`).

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live` (**Unblocked by Rune `81d3d067` `#2860`**)
- **Evidence**: Live `qa-agent.sh ver-prv` verification against repinned Rune `81d3d067`:
  - Opening 503-line `long_500.txt` (`CodeView`): `query: tree` reports `slider#preview-code-position role="slider" name="Document position" text="Line 1 of 503" (1196,72 4x656)` (still using `.role("slider")` at `code_view/mod.rs:399` as a pre-`#2860` workaround).
  - Opening multi-section `rich.md` (`DocumentView`, 7640 px tall): `query: tree` shows only `scroll-view#preview-document-scroll role="scroll pane" (751,72 449x656)` with **no** accessible or focusable scrollbar/position element at all (`document_view/mod.rs:141-144` overlays `scroll::bar::Bar`, which is `a11y_hidden()` and unfocusable).

## Reproduction Steps

1. Start a live QA session with a long text file (`long_500.txt`, 500+ lines) and a long Markdown document (`rich.md`, 80+ sections):
   ```bash
   export STRATA_QA_REPO=/home/wmfeht/dev/strata-next
   "$QA" ver-prv start --pref single_click_previews=true --pref browser_mode=list
   ```
2. Select `long_500.txt` and run `{"query":"tree"}`: observe `slider#preview-code-position role="slider" name="Document position" text="Line 1 of 503"`.
3. Select `rich.md` and run `{"query":"tree"}`: observe `document#preview-document` has no `preview-document-position` scrollbar node, cannot receive keyboard focus on its scrollbar (`Home`/`End`/arrows), and overlays its pixel-offset `Bar` directly on top of rendered content.

## Expected vs Actual

- **Expected**: Matching `main` (`src/ui/virtual_preview/scrollbar.rs`, `src/ui/virtual_preview/mod.rs`), both `CodeView` and `DocumentView` place a non-overlaying, focusable document-position scrollbar beside the viewport tracking document units (avoiding virtual row height-estimation jumps) and exposing `role="scrollbar"` (`accesskit::Role::ScrollBar`, now supported in Rune `81d3d067` via `#2860`) with `range_value`, `orientation`, and `a11y_value`.
- **Actual**: `DocumentView` overlays `scroll::bar::Bar` (`a11y_hidden()`, unfocusable, pixel-offset over `ESTIMATED_ROW = 28.0`), and `CodeView`'s `position_bar` still sets `.role("slider")` at `code_view/mod.rs:399`.

## Root Cause

- `crates/strata-components/src/document_view/mod.rs:127-144` wraps `viewport` in `st.bar.area(overlay(viewport, [bar]))` using `crates/strata-components/src/scroll/bar/mod.rs` instead of a side-by-side document-position bar.
- `crates/strata-components/src/code_view/position.rs` and `crates/strata-components/src/code_view/mod.rs:360-446` implement the document-position scrollbar only for `CodeView`, and line `399` sets `.role("slider")` because earlier Rune (`7a7ed14e`) mapped `"scrollbar"` to `Group`/`Button` (`anomalyco/rune#2847`).
- Rune `81d3d067` includes PR `#2860` fixing `El::role("scrollbar")` → `accesskit::Role::ScrollBar`, so no upstream Rune blocker remains.

## Proposed Fix

1. Extract `code_view/position.rs` and `position_bar` (`code_view/mod.rs:360-446`) into a shared document-position scrollbar module in `crates/strata-components`.
2. Switch `.role("slider")` to `.role("scrollbar")` (with `.orientation(Orientation::Vertical)` and `.controls(&scroll_key)`) now that Rune `81d3d067` ships `#2860`.
3. Mount the shared position scrollbar beside `DocumentView`'s scroll viewport in `crates/strata-components/src/document_view/mod.rs:127-144`, tracking virtualized document units and reporting unit/percentage accessible values.
4. Add component and `--qa` tests verifying both `CodeView` and `DocumentView` expose `Role::ScrollBar`, accept keyboard focus (`Home`/`End`/`Up`/`Down`/`PageUp`/`PageDown`), and drag smoothly across unmounted virtual rows.

## Resolution

Extracted the document-position scrollbar state, settling sync, and view builder into `crates/strata-components/src/scroll/position/`, switched the role from `"slider"` to `"scrollbar"` with `Orientation::Vertical` and `controls(&scroll_key)` (mapping `"scroll-bar"` to `"scroll bar"` in `strata-app`'s QA role table), and mounted the shared non-overlaying, focusable position scrollbar beside `DocumentView`'s viewport with localized `"Document position"` labels and percentage accessible values. Added offscreen behavioral tests covering `CodeView`, `DocumentView`, and `strata-app`'s preview drawer.
