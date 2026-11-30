---
id: OPS-DND-14
title: "Progress dock completed cards do not pause countdown on keyboard focus and Text size notice is missing"
status: fixed
severity: P2
area: operations
source_pass: pass1
category: "Parity Gap"
feature_nodes: [operations/progress/dock]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# OPS-DND-14: Progress dock completed cards do not pause countdown on keyboard focus and Text size notice is missing

## Summary

Two Progress Dock behaviors from `main` are missing on `strata-next`: (1) completed dock cards only pause their 5-second auto-dismiss countdown on pointer hover (`on_hover_change`), never when keyboard focus enters the card's Pin, Complete, or Dismiss buttons, allowing a focused card to expire and vanish mid-interaction; and (2) changing text size via `Ctrl++`, `Ctrl+-`, or `Ctrl+0` never emits a `"Text size: Npx"` status notice even though `progress_dock::model::Notice::status()` is already implemented for it.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live QA (`ver-ops-dnd`, Rune `81d3d067`): pressed `ctrl+plus` on the active listing and queried the accessibility tree → `Text size notice shown: False Operations: False`.
  - Source verified at `crates/strata-components/src/progress_dock/view.rs:313-317` (only hooks `.on_hover_change(...)`, no focus-within handler), `crates/strata-components/src/progress_dock/model.rs:263,305-308,617-630` (tracks only `hovered: bool`; defines `Notice::status()`), and `crates/strata-app/src/appearance/text_size.rs:46-52` (`set` never calls `transfer::show_notice`).

## Reproduction Steps

1. **Missing `"Text size: Npx"` notice**:
   ```json
   {"click":{"entry":"readme.md"}}
   {"key":"ctrl+plus"}
   {"sleep":200}
   {"query":"tree"}
   ```
   Observe no `region#dock` / `"Text size: …px"` status notice appears (same for `ctrl+minus` and `ctrl+0`).
2. **Completed card countdown ignores keyboard focus**:
   - Complete any docked operation (e.g. `Compress…`) so the 5-second completion card appears.
   - Without moving the pointer over the card, press `Tab` until focus lands on the card's Pin (`Keep notification`), `Complete`, or `X` (`Dismiss notification`) button.
   - Observe the card footer continues counting down (`· closing in 4s…3s…`) instead of showing `· paused`, and auto-dismisses after 5 seconds while still focused.

## Expected vs Actual

- **Expected**: On `main` (`src/ui/progress_dock/completion.rs`, `src/ui/progress_dock/tests.rs:197` `keyboard_focus_pauses_expiry`, `src/ui/browser/view_modes.rs:215`, `src/ui/notice.rs:28-30`), focusing any control inside a completed dock card pauses the 5-second countdown and shows `"paused"` (resuming remaining time on blur), and `Ctrl++` / `Ctrl+-` / `Ctrl+0` emit a `"Text size: Npx"` status notice in the dock.
- **Actual**: Completed cards ignore keyboard focus and expire while focused, and text-size shortcuts emit no dock notice.

## Root Cause

- `crates/strata-components/src/progress_dock/model.rs:263,424,538,617-630`: `Op` tracks only `hovered: bool`, with no `focused: bool` state feeding `Countdown::set_paused(hovered || focused)`.
- `crates/strata-components/src/progress_dock/view.rs:313-317`: The card element attaches only `.on_hover_change(...)` and no focus-within callback (`on_focus_within` / button focus handlers).
- `crates/strata-app/src/appearance/text_size.rs:46-52`: `set` saves `settings.text_size` and calls `shell::follow_look(app)` without calling `transfer::show_notice` with `Notice::new(...).status()`.

## Proposed Fix

1. Add `focused: bool` alongside `hovered: bool` on `Op` in `crates/strata-components/src/progress_dock/model.rs`, pausing the countdown whenever `op.hovered || op.focused` is true and showing `"paused"`.
2. Wire focus-within change tracking on the completed card in `crates/strata-components/src/progress_dock/view.rs` so keyboard focus entering/leaving any card button calls `dock.focus(id, focused, tx)`.
3. Emit `Notice::new(rust_i18n::t!("Text size: %{size}px", size = ...)).status()` from `crates/strata-app/src/appearance/text_size.rs::set` (coordinating with `OPS-DND-07` so notices show window-wide).
4. Add unit tests mirroring `main`'s `keyboard_focus_pauses_expiry` and `thumbnail_size.rs:110`.

## Resolution

- Replaced per-button focus bitmask tracking with `focused: bool` on `Op` (`Dock::focus`) and `.on_focus_within_change(...)` on dock cards in `crates/strata-components/src/progress_dock/{model.rs,view.rs}`, so keyboard focus anywhere inside a completed card pauses the countdown (showing `· paused`), stays paused seamlessly while moving focus between Pin/Dismiss/Complete or overlapping with pointer hover, and resumes remaining time on blur.
- Wired `"Text size: %{size}px"` dock status notices (`Notice::status().shown_for(1.2)`) into keyboard (`Ctrl++`, `Ctrl+=`, `Ctrl+-`, `Ctrl+0`) and `Ctrl+wheel` text-size actions in `crates/strata-app/src/appearance/{text_size.rs,wheel.rs}`, restored the localized `"Text size: %{size}px"` catalog entry across all 13 `data/locales/messages/*.json` files, and kept Appearance popover stepper buttons and Settings dialog edits silent.
- Added behavioral regression tests in `crates/strata-components/src/progress_dock/tests.rs` and `crates/strata-app/src/appearance/tests/{text_size.rs,wheel.rs,popover.rs}`.
