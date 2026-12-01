---
id: QA2-PRV-07
title: "Unwrapped CodeView continuation glyph \"↳\" renders as a missing-glyph tofu box resembling \"0\" in the line-number gutter"
status: fixed
severity: P3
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

# QA2-PRV-07: Unwrapped CodeView continuation glyph "↳" renders as a missing-glyph tofu box resembling "0" in the line-number gutter

## Summary

When Word Wrap is OFF in `CodeView` and a line exceeds the 2 KiB chunk split size, continuation rows display `"↳"` (`U+21B3`) in the line-number gutter using the monospace font (`Adwaita Mono` on default GNOME/container setups). Because `Adwaita Mono` lacks `U+21B3` (and no fallback glyph renders it), it appears as a missing-glyph slashed rectangle that visually reads like line number **`0`** between lines `2` and `3`. In addition, horizontally scrolled code touches the sticky gutter edge with `0 px` clearance.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `qa-agent.sh ver-prv` reproduction on repinned Rune `81d3d067`: screenshot `longline-wrapoff.png` (showing 5 kB line 2 in `long_line.txt` with word wrap OFF) clearly displays two slashed missing-glyph tofu boxes resembling `0` in the gutter between line `2` and line `3`.
  - Source verified at `crates/strata-components/src/code_view/render.rs:161-182` (`build_gutter_cell`):
    ```rust
    let label = if cont {
        "↳".to_owned()
    } else {
        (line + 1).to_string()
    };
    let mut n = text(label).font(p.mono)...
    ```

## Reproduction Steps

1. Create a text file (`long_line.txt`) with a short line 1, a 5,000-byte line 2, and a short line 3.
2. Preview `long_line.txt` and toggle Word Wrap OFF:
   ```bash
   export STRATA_QA_REPO=/home/wmfeht/dev/strata-next
   "$QA" ver-prv send '{"select":{"entry":"long_line.txt"}}' '{"sleep":250}' '{"click":{"role":"toggle button","name":"Toggle word wrap"}}' '{"sleep":150}'
   "$QA" ver-prv screenshot longline-wrapoff.png
   ```
3. Inspect the line-number gutter between lines `2` and `3` (missing-glyph tofu box resembling `0`), and scroll the code horizontally to observe text touching the sticky gutter divider.

## Expected vs Actual

- **Expected**: Continuation rows in the line-number gutter render a clean, guaranteed-available continuation marker (such as a bundled Lucide vector icon, subtle dot, or blank gutter cell — never a missing-glyph tofu box that looks like `0`), and horizontally scrolled code keeps clean separation beside the sticky gutter.
- **Actual**: `"↳"` (`U+21B3`) renders as a slashed rectangle tofu box under `Adwaita Mono` between lines `2` and `3`, and horizontally scrolled code characters touch the sticky gutter border directly.

## Root Cause

- `crates/strata-components/src/code_view/render.rs:163-176` renders the literal Unicode character `"↳"` (`U+21B3`) in `p.mono`, which is absent from `Adwaita Mono` and falls back to `.notdef` tofu.
- `crates/strata-components/src/code_view/render.rs:177-180` sticks the gutter cell with `.sticky_left(0.0)` while scrolled code passes underneath with no border/padding separation.

## Proposed Fix

1. In `crates/strata-components/src/code_view/render.rs:161-182`, replace the `"↳"` text glyph for `cont == true` with either a crisp bundled monochrome SVG icon (`IconName::CornerDownRight` / small dot) or a blank gutter cell so it never depends on monospace font coverage for `U+21B3`.
2. Add a subtle right border or visual inset on the sticky unwrapped gutter cell so horizontally scrolled code retains clear visual separation from the line numbers.
3. Add a visual/component check on `long_line.txt` with word wrap OFF verifying continuation rows render without `.notdef` glyphs.

## Resolution

- Replaced the literal `"↳"` (`U+21B3`) monospace text glyph in `crates/strata-components/src/code_view/render.rs` (`build_gutter_cell`) with the bundled monochrome Lucide icon `IconName::CornerDownRight` tinted with the semantic line-number color (`kit.c.text_weak`), right-aligned and vertically centered to match numbered row width and height while staying `.a11y_hidden()` and non-selectable.
- Preserved the single full-viewport-height `gutter_divider` at `x = w` with each sticky unwrapped gutter cell (including continuation rows) extending `p.pad` (`8 pt`) past the divider with opaque `p.surface` fill so horizontally scrolled code retains `p.pad - 1` (`7 pt`) clearance past the divider without adding a duplicate vertical hairline.
- Added headless behavioral regression tests in `crates/strata-components/src/code_view/tests.rs` covering continuation-row icon rendering, row alignment, clean clipboard copy, and horizontal-scroll sticky gutter clearance past `gutter_divider`.
