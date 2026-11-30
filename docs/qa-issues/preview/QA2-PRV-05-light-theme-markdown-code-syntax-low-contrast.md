---
id: QA2-PRV-05
title: "Light-theme syntax highlighting in rendered Markdown code blocks has poor contrast"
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

# QA2-PRV-05: Light-theme syntax highlighting in rendered Markdown code blocks has poor contrast

## Summary

In light theme, syntax-highlighted fenced code blocks in rendered Markdown (`DocumentView`) draw `Type` and `Constant` tokens (such as `usize`, `Result`, `String`, `Box`, `Ok`) in pale amber/yellow over the light-gray `code_fill` container, producing very low legibility and failing comfortable foreground contrast.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `qa-agent.sh ver-prv` reproduction on repinned Rune `81d3d067`: screenshot `doc-rich-light.png` clearly shows `usize`, `Result`, `String`, `Box`, and `Ok` rendered in pale washed-out yellow/gold on the light-gray `code_fill` background.
  - Source verified at `crates/strata-kit/src/theme/syntax.rs:35-78` (resolving `Palette { statement, string, constant, type_, preprocessor }` from theme `Colors::syntax` without enforcing contrast against `code_fill`) and `crates/strata-components/src/document_view/render.rs:92` (`code_fill`).

## Reproduction Steps

1. Preview `rich.md` containing a fenced `rust` code block with types/constants (`usize`, `Result`, `String`, `Box`, `Ok`):
   ```bash
   export STRATA_QA_REPO=/home/wmfeht/dev/strata-next
   "$QA" ver-prv start --pref single_click_previews=true --pref browser_mode=list
   "$QA" ver-prv send '{"select":{"entry":"rich.md"}}' '{"env":{"theme":"light"}}' '{"sleep":200}'
   "$QA" ver-prv screenshot doc-rich-light.png
   ```
2. Inspect the light-theme fenced code block and check contrast of `usize`, `Result`, `String`, `Box`, and `Ok` against the gray code background.

## Expected vs Actual

- **Expected**: Every syntax highlight role (`Keyword`, `String`, `Constant`, `Type`, `Preprocessor`, `Comment`) in built-in light themes maintains accessible foreground contrast (WCAG AA >= 4.5:1) against both `bg_base` and `code_fill`.
- **Actual**: Light-theme `Type` and `Constant` tokens use pale amber/gold colors whose contrast against `code_fill` is low and hard to read.

## Root Cause

- `crates/strata-kit/src/theme/syntax.rs:35-78` maps theme `syntax.type_` and `syntax.constant` directly to `Syntax::Type` and `Syntax::Number` without checking or darkening low-contrast light-theme hues against the darker-than-canvas `code_fill` surface (`crates/strata-components/src/document_view/render.rs:92`).
- Built-in light theme palette entries for `type_` / `constant` (in `crates/strata-kit/src/theme/`) are tuned too light for a tinted gray `code_fill` surface.

## Proposed Fix

1. Audit built-in light theme `syntax` colors in `crates/strata-kit/src/theme/` (especially `type_` and `constant` in the default light theme and light variants) and darken them so all code token roles achieve >= 4.5:1 contrast against both `bg_base` and `code_fill`.
2. Consider adding a contrast-check unit test in `crates/strata-kit/src/theme/syntax/tests.rs` that verifies WCAG contrast ratio for every `Role` against `bg_base` and `code_fill` across all built-in light and dark themes.

## Resolution

- Added `CODE_FILL_ALPHA` and `code_fill_surface` in `crates/strata-kit/src/theme/syntax.rs` (shared by `crates/strata-components/src/document_view/render.rs`) and enforced a WCAG AA (>= 4.5:1) contrast floor in `syntax::themes` across `Keyword`, `String`, `Constant`, `Type`, `Preprocessor`, and `Comment` against both `bg_base` and `code_fill`.
- Colors that already meet >= 4.5:1 remain unchanged; low-contrast tokens shift minimally toward black on light surfaces or white on dark surfaces to preserve hue.
- Added regression tests in `crates/strata-kit/src/theme/syntax/tests.rs` verifying all 95 bundled themes and custom low-contrast light/dark themes.
