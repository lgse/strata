---
id: PRV-11
title: "Unwrapped rendered documents stay centered at 1280 px and use per-row scroll instead of a shared horizontal scrollbar"
status: fixed
severity: P2
area: preview
source_pass: pass1
category: "Parity Gap"
feature_nodes: [preview/preview-panel/documents, preview/preview-panel/layout]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# PRV-11: Unwrapped rendered documents stay centered at 1280 px and use per-row scroll instead of a shared horizontal scrollbar

## Summary

When word wrap is toggled OFF on rendered documents (`Markdown`, `HTML`, `RTF`, `DOCX`, `ODT`), `DocumentView` continues to center every row inside a 1280 px `CONTENT_MAX_WIDTH` container and attaches an isolated `.scroll_x()` to each individual row instead of left-aligning the entire document canvas under a single shared horizontal scrollbar.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified in `crates/strata-components/src/document_view/render.rs:282-290` (unconditionally renders `col().w_full().items_center()...child(col().w_full().max_w(CONTENT_MAX_WIDTH)...)`) and lines `418,488` (each unwrapped text/code row wraps itself in `col().key("wide").w_full().scroll_x().child(t)`), while `crates/strata-components/src/document_view/mod.rs:127-140` uses vertical-only `.scroll(ScrollSpec { stick_bottom: false })`.

## Reproduction Steps

1. Open a Markdown or HTML file containing both a long unwrapped paragraph and a wide fenced code block in a preview drawer wider than 1280 px (or any width narrower than the unwrapped lines).
2. Click **Toggle word wrap** in the preview header to turn word wrap OFF.
3. Scroll horizontally on one paragraph or code block and inspect document alignment and horizontal scrollbars.

## Expected vs Actual

- **Expected**: Matching `main` (`src/ui/virtual_preview/mod.rs`, `features/preview/preview-panel/layout.md` Behavior #36, `features/preview/preview-panel/documents/index.md` Behaviors #41-42), turning word wrap OFF left-aligns every row to the left edge (even when the drawer is >1280 px wide) and widens the document canvas to its longest line under a single shared horizontal scrollbar that scrolls all rows together.
- **Actual**: Rows remain centered within a 1280 px max-width column and each individual paragraph/code block scrolls horizontally on its own with no shared document horizontal scrollbar.

## Root Cause

- `crates/strata-components/src/document_view/render.rs:282-290`: `build_row` always wraps each unit in `.items_center()` + `.max_w(CONTENT_MAX_WIDTH)` regardless of `st.wraps()`.
- `crates/strata-components/src/document_view/render.rs:414-419,484-489`: when `!wrap`, `styled_text` and `code` put `.scroll_x()` on each individual unit instead of letting the row expand inside a horizontally scrollable document canvas.
- `crates/strata-components/src/document_view/mod.rs:127-140`: `viewport` enables vertical `.scroll(...)` only, with no `.scroll_xy(...)` or shared horizontal scrollbar when `!st.wraps()`.

## Proposed Fix

1. In `crates/strata-components/src/document_view/render.rs:282-290`, when `!st.wraps()`, omit `.items_center()` and `.max_w(CONTENT_MAX_WIDTH)` so rows align to the left edge and span the shared unwrapped content width.
2. Remove per-row `.scroll_x()` at `render.rs:418` and `render.rs:488` when `!wrap` (preserving a marker or state flag if needed for tests) and measure/provide a shared unwrapped canvas width for the document viewport.
3. In `crates/strata-components/src/document_view/mod.rs:127-144`, enable shared horizontal scrolling (`.scroll_xy(...)` + horizontal scrollbar) when `!st.wraps()`.
4. Add component tests on a >1280 px viewport and a narrow viewport with unwrapped Markdown prose + wide fenced code verifying left alignment and synchronized horizontal scrolling across rows.

## Resolution

- Updated `crates/strata-components/src/document_view/render.rs` so unwrapped rows (`!st.wraps()`) omit `.items_center()` and `.max_w(CONTENT_MAX_WIDTH)` (and uncap table `room` to the full viewport width), left-aligning every row to the left edge even on viewports wider than 1280 px.
- Removed per-row `col().key("wide").w_full().scroll_x()` wrappers from `styled_text` and `code` in `render.rs` (simplifying `text_selector` in `state.rs` to `{row}/t`), and added `widest_units` / `unwrapped_width` measurement across the document's widest text and code units so off-screen virtualized rows are accounted for in the shared canvas width.
- Enabled `.scroll_xy()` and overlaid a shared horizontal `scroll::Bar` (`{key}-sideways`, matching `CodeView`) in `crates/strata-components/src/document_view/mod.rs` when `!st.wraps()`, releasing the horizontal bar and resetting scroll state cleanly when toggling wrap back on.
- Added behavioral tests in `crates/strata-components/src/document_view/tests/wrap.rs` covering left alignment on a 1600×700 viewport, single shared horizontal scrolling via wheel and scrollbar across prose/code/quote rows on a 400×400 viewport, off-screen wide row width measurement, and Word Wrap ON → OFF → ON toggling (horizontal offset reset and `QA2-PRV-04` containment preservation).
