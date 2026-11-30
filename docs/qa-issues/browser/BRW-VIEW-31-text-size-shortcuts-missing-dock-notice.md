---
id: BRW-VIEW-31
title: "Keyboard and wheel text-size shortcuts never show the 'Text size: Npx' dock notice"
status: fixed
severity: P2
area: browser
source_pass: pass1
category: "Parity Gap"
feature_nodes: [browser/view-modes/text-size]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: [OPS-DND-14]
---

# BRW-VIEW-31: Keyboard and wheel text-size shortcuts never show the "Text size: Npx" dock notice

## Summary

In `main` (`lgse/strata#1721`), changing UI text size via keyboard shortcuts (`Ctrl++`, `Ctrl+=`, `Ctrl+-`, `Ctrl+0`) or `Ctrl+wheel` shows a brief `"Text size: Npx"` status notice (1.2 s, no check icon) in the bottom-right notice dock, while changes from Settings or the Appearance popover buttons remain silent. In `strata-next`, `appearance/text_size.rs` updates `settings.text_size` without emitting any dock notice. *(Consolidates `OPS-DND-14` item #2.)*

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live QA (`ver-brw-views` on Rune `81d3d067`): Sent `{"key":"ctrl+equal","repeat":11}`, verified `text_size = 24`, and queried elements:
    `BRW-VIEW-31 notices after ctrl+equal: []` — zero dock notice elements appeared (also visible in `ver-qa2-brw-view-02-appearance-24px.png`).
  - Source verified at `crates/strata-app/src/appearance/text_size.rs:42-52`: `set()` updates `settings.text_size` and calls `shell::follow_look(app)` with zero calls to `crate::transfer::show_notice(...)`. Searching `crates/strata-app/src/` for `"Text size:"` confirms it is unwired.

## Reproduction Steps

1. Launch Strata in any view mode.
2. Press `Ctrl+=` (`{"key":"ctrl+equal"}`), `Ctrl+-`, `Ctrl+0`, or scroll with `Ctrl+wheel`.
3. Observe that the UI text size updates immediately, but no `"Text size: Npx"` status notice appears in the bottom-right notice dock.

## Expected vs Actual

- **Expected** (`main` `src/ui/browser/view_modes.rs:212-219`, `src/ui/window/tests/keyboard_dispatch/thumbnail_size.rs:108-112`, `lgse/strata#1721`): Keyboard and `Ctrl+wheel` text-size changes show `"Text size: Npx"` in the bottom-right notice dock for 1.2 s (no check icon), whereas Appearance popover stepper buttons and Settings changes show no notice.
- **Actual**: Keyboard and `Ctrl+wheel` text-size shortcuts never display any dock notice.

## Root Cause

- `crates/strata-app/src/appearance/text_size.rs:17-52`: `LARGER`, `SMALLER`, `RESET`, and `step()` all call `set()` which updates preferences and `shell::follow_look(app)` without calling `crate::transfer::show_notice(...)`.
- Note: `crates/strata-app/src/appearance/popover.rs:433-455, 493-495` should remain distinct from keyboard/wheel invocation so Appearance popover clicks stay silent.

## Proposed Fix

- In `crates/strata-app/src/appearance/text_size.rs`, thread `tx: &mut Tx` into `LARGER`, `SMALLER`, `RESET`, and `step()` (called from `appearance/wheel.rs:64-68`), and emit:
  ```rust
  let notice = Notice::new(
      rust_i18n::t!("Text size: %{size}px", size = size.root_font_px()).into_owned(),
  )
  .status()
  .shown_for(1.2);
  crate::transfer::show_notice(app, notice, tx);
  ```
- Keep `appearance/popover.rs` stepper buttons and Settings dialog changes silent.
- Add offscreen tests verifying the `"Text size: Npx"` notice appears on keyboard/`Ctrl+wheel` steps and resets (including clamping at min/max) and does not appear when using the Appearance popover or Settings.

## Resolution

- Resolved together with `OPS-DND-14`: threaded `tx: &mut Tx` into `LARGER`, `SMALLER`, `RESET`, and `step()` in `crates/strata-app/src/appearance/{text_size.rs,wheel.rs}` to emit a replacing 1.2 s `"Text size: %{size}px"` dock status notice (including when clamped at min/max), restored the localized message across all 13 `data/locales/messages/*.json` catalogs, and routed `appearance/popover.rs` stepper buttons through silent helpers so popover and Settings changes emit no notice.
- Added offscreen regression tests in `crates/strata-app/src/appearance/tests/{text_size.rs,wheel.rs,popover.rs}`.
