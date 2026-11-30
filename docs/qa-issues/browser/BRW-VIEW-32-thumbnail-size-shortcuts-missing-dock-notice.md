---
id: BRW-VIEW-32
title: "Thumbnail-size shortcuts (Ctrl+Alt+±/0, Ctrl+Shift+wheel, 10xer ±) never show the 'Thumbnail size: Npx' dock notice"
status: fixed
severity: P2
area: browser
source_pass: pass1
category: "Parity Gap"
feature_nodes: [browser/view-modes/thumbnail-size]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# BRW-VIEW-32: Thumbnail-size shortcuts (`Ctrl+Alt+±/0`, `Ctrl+Shift+wheel`, 10xer `±`) never show the "Thumbnail size: Npx" dock notice

## Summary

In `main` (`lgse/strata#1721`), every thumbnail-size step or reset triggered via keyboard (`Ctrl+Alt++`, `Ctrl+Alt+=`, `Ctrl+Alt+-`, `Ctrl+Alt+0`, 10xer `+`/`=`/`-`) or `Ctrl+Shift+wheel` displays a `"Thumbnail size: Npx"` status notice in the bottom-right notice dock for 1.2 s with no check icon (while dragging the Thumbnail size popover slider remains silent). In `strata-next`, `icons/size.rs` updates the thumbnail size without emitting any dock notice.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live QA (`ver-brw-views` on Rune `81d3d067`): In Icons view (`Ctrl+2`), sent `{"key":"ctrl+alt+equal"}` and queried elements:
    `BRW-VIEW-32 notices after ctrl+alt+equal: []` — thumbnail size stepped cleanly but zero dock notice elements appeared.
  - Source verified at `crates/strata-app/src/icons/size.rs:76-87`: `resized()` saves the new size and updates `app.icons.size` with zero calls to `crate::transfer::show_notice(...)`. Searching `crates/strata-app/src/` for `"Thumbnail size:"` confirms it is unwired.

## Reproduction Steps

1. Switch to **Icons** view (`{"key":"ctrl+2"}`).
2. Press `Ctrl+Alt+=` (`{"key":"ctrl+alt+equal"}`), `Ctrl+Alt+-`, `Ctrl+Alt+0`, or scroll with `Ctrl+Shift+wheel` (or `+`/`-` in 10xer mode).
3. Observe that tile/thumbnail sizes update, but no `"Thumbnail size: Npx"` status notice appears in the bottom-right notice dock.

## Expected vs Actual

- **Expected** (`main` `src/ui/browser/view_modes.rs:206-210`, `src/ui/window/tests/keyboard_dispatch/thumbnail_size.rs:58, 86`, `lgse/strata#1721`): Stepping, clamping at 32/256 px, or resetting thumbnail size via keyboard or `Ctrl+Shift+wheel` displays `"Thumbnail size: Npx"` in the bottom-right notice dock for 1.2 s (no check icon), while dragging the popover slider does not.
- **Actual**: No dock notice is ever emitted for thumbnail-size shortcuts.

## Root Cause

- `crates/strata-app/src/icons/size.rs:76-87` (`resized`): updates the per-folder/default size and `app.icons.size` without invoking `crate::transfer::show_notice(...)`.
- Reference in `main`: `src/ui/browser/view_modes.rs:206-210`.

## Proposed Fix

- In `crates/strata-app/src/icons/size.rs:resized()`, emit:
  ```rust
  let notice = Notice::new(
      rust_i18n::t!("Thumbnail size: %{size}px", size = stored(size)).into_owned(),
  )
  .status()
  .shown_for(1.2);
  crate::transfer::show_notice(app, notice, tx);
  ```
  (Note: popover slider drags go through `pane_header::thumbnail_size::slid`, not `icons/size.rs::resized`, so popover drags naturally stay silent.)
- Add assertions in `crates/strata-app/src/icons/size/tests.rs` verifying stepping, clamping at 32/256, and resetting emit `"Thumbnail size: Npx"` while popover slider changes do not.

## Resolution

- Emitted `Notice::new(rust_i18n::t!("Thumbnail size: %{size}px", size = stored(size)).into_owned()).status().shown_for(1.2)` via `crate::transfer::show_notice` from `crates/strata-app/src/icons/size.rs::resized`, covering `Ctrl+Alt+±/0`, 10xer `±`/`=`, and `Ctrl+Shift+wheel` (including clamping at 32 px and 256 px) while leaving popover slider drags, popover actions, and preference updates silent.
- Restored the `"Thumbnail size: %{size}px"` catalog entry across all 13 `data/locales/messages/*.json` files from `main`.
- Added behavioral offscreen regression tests in `crates/strata-app/src/icons/size/tests.rs` covering shortcuts, clamping, `Ctrl+Shift+wheel`, 10xer keys, 1.2 s auto-dismiss, and popover slider silence.
