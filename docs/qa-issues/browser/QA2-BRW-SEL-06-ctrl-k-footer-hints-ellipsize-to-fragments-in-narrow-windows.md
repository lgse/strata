---
id: QA2-BRW-SEL-06
title: "Ctrl+K global search footer shortcut hints ellipsize simultaneously to unreadable fragments in narrow (420x300) windows"
status: fixed
severity: P2
area: browser
source_pass: pass2
category: "UI/Visual Bug"
feature_nodes: [browser/search]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-BRW-SEL-06: Ctrl+K global search footer shortcut hints ellipsize simultaneously to unreadable fragments in narrow (`420×300`) windows

## Summary

Inside the `Ctrl+K` global search palette at narrow window widths (`420×300`, dialog width `396 px`), the fixed-height single-row footer applies `.min_w(0.0).shrink()` and `.truncate()` uniformly to all three shortcut hints. As a result, all three hints compress simultaneously into unreadable stubs (`↑ / ↓ navi…`, `↵ op…`, `Alt+Enter open containing…`).

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live-retested on Rune `81d3d067` (`ver-brw-sel` session, `qa2-brw-sel-06-ctrlk-420x300.png`):
    ```text
    label role="label" name="↑ / ↓  navigate" (30,265 85x12)
    label role="label" name="open" (151,265 20x12)
    label role="label" name="Alt+Enter  open containing folder" (206,265 184x12)
    ```
  - Screenshot visually confirms all three labels are truncated to `↑ / ↓  navi…`, `↵ op…`, and `Alt+Enter  open containing…`.
  - Verified directly in `crates/strata-components/src/search_palette/view.rs:592-619`.

## Reproduction Steps

1. Launch Strata and resize to `420×300`.
2. Send:
   ```json
   {"resize":{"width":420,"height":300}}
   {"wait":{"window_width":420}}
   {"key":"ctrl+k"}
   {"wait":{"dialog":true}}
   {"type":"strata-docs"}
   {"query":"tree"}
   ```
3. Capture a screenshot or inspect the footer hint label widths: `open` shrinks to `20 px` (`op…`) while `↑ / ↓ navigate` shrinks to `85 px` (`navi…`).

## Expected vs Actual

- **Expected**: At narrow dialog widths, footer hints either wrap cleanly onto two lines (with `min_h(FOOTER_HEIGHT)` instead of rigid `.h(FOOTER_HEIGHT)`), keep short primary hints (`navigate`, `open`) un-shrunk while only eliding or hiding lower-priority secondary hints, so users never see 2–4 character stubs like `op…`.
- **Actual**: All three hints shrink proportionally in a rigid single-row `FOOTER_HEIGHT` container, truncating even the 4-character word `"open"` to `"op…"`.

## Root Cause

- `crates/strata-components/src/search_palette/view.rs:594-619` (`footer`):
  - Uses a fixed-height non-wrapping `row().h(FOOTER_HEIGHT)` (line 597).
  - Marks every hint container `.min_w(0.0).shrink()` (line 603) with `.truncate()` on the text (line 616), causing flexbox to shrink every hint proportionally — even tiny hints like `"open"` — whenever total width exceeds the dialog width.

## Proposed Fix

1. In `crates/strata-components/src/search_palette/view.rs:594-619`:
   - Either replace rigid `.h(FOOTER_HEIGHT)` with `.min_h(FOOTER_HEIGHT).py(...).flex_wrap()` so hints wrap cleanly onto a second line in narrow windows without truncating `"open"` or `"navigate"`, OR
   - Keep short primary hints non-shrinking (`no shrink` on `navigate` / `open`) and let only the longest trailing hint shrink/wrap or drop gracefully below a narrow width threshold.
2. Add a layout test in `crates/strata-components/src/search_palette/tests.rs` at `420×300` verifying none of the primary hint labels (`"navigate"`, `"open"`) are truncated below their measured text width.

## Resolution

Updated `footer` in `crates/strata-components/src/search_palette/view.rs` to replace the fixed single-row `.h(FOOTER_HEIGHT)` container with a wrapping row (`.min_h(FOOTER_HEIGHT).py(look.space.sm).gaps(look.space.sm, FOOTER_GAP).flex_wrap()`), while keeping `.min_w(0.0).shrink()` and `.truncate()` on individual hints and the partial-results notice so hints wrap intact onto a second line in narrow dialogs instead of shrinking simultaneously, capping only a single item wider than the entire row. At normal desktop width (`1200×760`), hints remain on a single row at `FOOTER_HEIGHT`. Added relational layout tests in `crates/strata-components/src/search_palette/tests.rs` covering wide/narrow wrapping, partial-results positioning, usable results height, and oversized single-hint capping.
