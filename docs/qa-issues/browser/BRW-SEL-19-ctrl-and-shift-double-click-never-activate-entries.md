---
id: BRW-SEL-19
title: "Ctrl+double-click and Shift+double-click never activate or open entries"
status: fixed
severity: P1
area: browser
source_pass: pass1
category: "Rune Bug"
feature_nodes: [browser/selection/pointer-intent]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# BRW-SEL-19: Ctrl+double-click and Shift+double-click never activate or open entries

## Summary

Double-clicking a folder or file while `Ctrl` or `Shift` is held never activates/opens the entry across Columns, Icons, and List views. `PointerMachine::primary_release` unconditionally returns `None` whenever `mods.ctrl || mods.shift` before reaching `activation_for_click`, breaking parity with `main` (`lgse/strata#2096`).

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `ver-brw-sel` session on Rune `81d3d067` (List view at fixture root):
    - Sent `{"select":{"entry":"todo.txt"}}` then `{"click":{"entry":"alpha-folder"},"count":2,"mods":["ctrl"]}` → directory remained `strata-qa-fixture-8u2Qvu` (`focused: "alpha-folder"`, `selected: ["todo.txt"]`); folder never opened.
    - Sent `{"select":{"entry":"todo.txt"}}` then `{"click":{"entry":"alpha-folder"},"count":2,"mods":["shift"]}` → directory remained `strata-qa-fixture-8u2Qvu` (`selected`: all 9 entries); folder never opened.
  - Verified directly in `crates/strata-components/src/collection/pointer/machine.rs:551-576`.

## Reproduction Steps

1. Launch Strata in List view (`Ctrl+3`) on a folder containing `alpha-folder` and `todo.txt`.
2. Send:
   ```json
   {"select":{"entry":"todo.txt"}}
   {"click":{"entry":"alpha-folder"},"count":2,"mods":["ctrl"]}
   {"query":"state"}
   ```
   and repeat with `"mods":["shift"]`.
3. Observe `directory` remains the parent folder instead of entering `alpha-folder`.

## Expected vs Actual

- **Expected**: Matching `main` (`lgse/strata#2096`, `features/browser/selection/pointer-intent.md`): *"A Ctrl or Shift double-click on an entry still opens a folder or launches a file."*
- **Actual**: `Ctrl+double-click` and `Shift+double-click` only modify selection and never emit `Outcome::Activate`.

## Root Cause

- `crates/strata-components/src/collection/pointer/machine.rs:551-576` (`primary_release`):
  ```rust
  let mods = g.press.mods;
  if mods.ctrl || mods.shift {
      return None;
  }
  ```
  Lines 559–561 return early for all click counts whenever `ctrl` or `shift` is held, skipping `activation_for_click(g.count, id, kind, settings)` on line 566 even when `g.count == 2`.
- Reference in `main`: `src/ui/collection_interaction/double_press.rs:10-22`.

## Proposed Fix

1. In `crates/strata-components/src/collection/pointer/machine.rs:558-575`, suppress single-click activation (`g.count == 1`), `kept_group` collapse, `Outcome::Clicked`, and slow-click rename when `mods.ctrl || mods.shift`, while allowing `g.count == 2` to emit `Outcome::Activate { id, how: ActivateBy::DoubleClick }` matching `main`'s `double_press.rs` rules.
2. Add unit tests in `crates/strata-components/src/collection/pointer/tests.rs` asserting both `Ctrl+double-click` and `Shift+double-click` emit `Outcome::Activate` while `Ctrl+single-click` and `Shift+single-click` never activate or arm slow rename.

## Resolution

Updated `PointerMachine::primary_release` in `crates/strata-components/src/collection/pointer/machine.rs` so modified clicks (`mods.ctrl || mods.shift`) emit `Outcome::Activate { id, how: ActivateBy::DoubleClick }` when `g.count == 2`, while continuing to suppress single-click activation, `Outcome::Clicked`, `kept_group` collapse, and slow-click rename for `g.count != 2`. Added regression tests in `crates/strata-components/src/collection/pointer/tests.rs` and `crates/strata-components/src/collection/pointer/tests/element.rs` covering Ctrl/Shift single-clicks, double-clicks, triple-clicks, slow click pairs, and dragged second presses across both `ClickCount::Two` and `ClickCount::One` modes.
