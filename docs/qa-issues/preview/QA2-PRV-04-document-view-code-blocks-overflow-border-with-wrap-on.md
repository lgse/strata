---
id: QA2-PRV-04
title: "Rendered DocumentView fenced code blocks overflow past their border and clip off-screen on long unbroken tokens with Word Wrap ON"
status: fixed
severity: P2
area: preview
source_pass: pass2
category: "UI/Visual Bug"
feature_nodes: [preview/preview-panel/documents]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-PRV-04: Rendered DocumentView fenced code blocks overflow past their border and clip off-screen on long unbroken tokens with Word Wrap ON

## Summary

When Word Wrap is ON (the default), fenced code blocks (and long unbroken identifiers/URLs in prose) in rendered `DocumentView` previews use `.wrap()` (word-boundary wrap only) instead of `.wrap_anywhere()` and do not clip overflow on the code panel. As a result, long unbroken tokens punch straight through the right rounded border of the code box and get hard-clipped at the right window edge with no way to scroll horizontally.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `qa-agent.sh ver-prv` reproduction on repinned Rune `81d3d067`: screenshots `doc-rich-dark.png` and `doc-rich-light.png` show `very_long_function_signature_for_wrapping_test(` (truncated mid-identifier) bleeding past the right border of the code panel and hard-clipping at the right edge of the 1200 px window.
  - Source verified at `crates/strata-components/src/document_view/render.rs:414-415` (`styled_text`: `t.wrap().w_full()`) and `484-485,497-515` (`code`: `t.wrap().w_full()` inside an unclipped `col().w_full().role("code")...`), contrasting with `crates/strata-components/src/code_view/render.rs:129` which uses `.wrap_anywhere().w_full()`.

## Reproduction Steps

1. Create a Markdown file (`rich.md`) containing a fenced Rust code block with a long unbroken token:
   ````markdown
   ```rust
   fn very_long_function_signature_for_wrapping_test(alpha: usize) {}
   ```
   ````
2. Preview `rich.md` in a 398–450 px drawer with Word Wrap ON (default):
   ```bash
   export STRATA_QA_REPO=/home/wmfeht/dev/strata-next
   "$QA" ver-prv start --pref single_click_previews=true --pref browser_mode=list
   "$QA" ver-prv send '{"select":{"entry":"rich.md"}}' '{"sleep":300}'
   "$QA" ver-prv screenshot doc-rich-dark.png
   ```
3. Inspect the fenced code block: the long identifier punches through the right border and clips at the right edge of the window.

## Expected vs Actual

- **Expected**: Matching `CodeView` (`code_view/render.rs:129`), when Word Wrap is ON, over-long unbroken tokens in fenced code blocks and prose break cleanly within the container width (`wrap_anywhere`) so text stays completely inside the rounded code block border and remains readable.
- **Actual**: `.wrap()` refuses to break inside long tokens, causing text to paint outside the code block border and clip off-screen at the viewport edge.

## Root Cause

- `crates/strata-components/src/document_view/render.rs:484-485` (`code`) and `414-415` (`styled_text`) call `t.wrap().w_full()` instead of `t.wrap_anywhere().w_full()` (with `.min_w(0.0)`).
- `crates/strata-components/src/document_view/render.rs:497-515` (`panel`) does not clip overflow either, allowing overflowing text glyphs to paint across the code block's right border and outer margin.

## Proposed Fix

1. In `crates/strata-components/src/document_view/render.rs:484-485` (and `414-415` for prose with long unbroken URLs/identifiers), switch wrapped mode from `t.wrap().w_full()` to `t.wrap_anywhere().w_full().min_w(0.0)` (matching `code_view/render.rs:129`).
2. Add overflow clipping on the wrapped code panel (`render.rs:497-515`) as defense-in-depth so glyphs can never paint outside the code block border.
3. Add a `document_view` component layout test with a 100-character unbroken token inside a fenced code block at 350 px width asserting the text element's laid-out width does not exceed the code panel's inner width and wraps onto multiple lines.

## Resolution

- Switched wrapped fenced code blocks (`code`) and wrapped prose (`styled_text`) in `crates/strata-components/src/document_view/render.rs` from `.wrap().w_full()` to `.wrap_anywhere().w_full().min_w(0.0)`, matching `code_view/render.rs`. Rune's `wrap_anywhere()` still breaks normal multi-word text at spaces first and only breaks mid-token when a single token exceeds the line width.
- Added `.clip_soft(0.0)` to wrapped code panels in `crates/strata-components/src/document_view/render.rs` so child glyphs can never paint outside the code block border while leaving Word Wrap OFF horizontal scroll containers intact.
- Added regression tests in `crates/strata-components/src/document_view/tests/wrap.rs` covering 100-character unbroken code tokens and long prose URLs at 350 px width, word-boundary wrapping for normal prose, and horizontal scrolling in unwrapped mode.
