---
id: BRW-SEL-02
title: "Secondary click on another entry while a context menu is open does not close-and-retarget in one click"
status: blocked-upstream
severity: P2
area: browser
source_pass: pass1
category: "Parity Gap"
feature_nodes: [browser/context-menu]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: ["anomalyco/rune#2848"]
consolidated_ids: []
---

# BRW-SEL-02: Secondary click on another entry while a context menu is open does not close-and-retarget in one click

## Summary

Right-clicking a different file or folder while a context menu is already open only dismisses the open menu and swallows the secondary press instead of selecting the newly clicked entry and opening its context menu in one click. This breaks parity with `main` (`lgse/strata#1155`) and keeps `tests/qa/scenarios/dialogs_and_menus/secondary-click-retargets-menu.jsonl` marked as a `known_bug`.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `ver-brw-sel` session on Rune `81d3d067` (List view): remembered `alpha-folder`, right-clicked `todo.txt` to open its context menu, then sent `{"click":{"kept":"alpha"},"button":3}`. Resulting state: `menu: null`, `focused: "todo.txt"`, `selected: ["todo.txt"]` — the menu closed, but `alpha-folder` was neither selected nor opened in a new menu.
  - Verified in Rune `81d3d06` (`crates/rune/src/runtime/input/secondary.rs`) that `outside_secondary_policy` still restricts `OutsideSecondary::DismissRepost` to Windows (`anomalyco/rune#2848` remains open).

## Reproduction Steps

1. Launch Strata in List view on a folder containing `alpha-folder` and `todo.txt` (matches `tests/qa/scenarios/dialogs_and_menus/secondary-click-retargets-menu.jsonl`).
2. Send:
   ```json
   {"remember":{"entry":"alpha-folder"},"as":"alpha"}
   {"select":{"entry":"todo.txt"}}
   {"click":{"entry":"todo.txt"},"button":3}
   {"wait":{"menu_items":{"contains":["Properties"]}}}
   {"click":{"kept":"alpha"},"button":3}
   {"query":"state"}
   ```
3. Observe `menu` becomes `null` and `selected` remains `["todo.txt"]` instead of retargeting to `["alpha-folder"]` with its menu open.

## Expected vs Actual

- **Expected**: A single right-click on `alpha-folder` while `todo.txt`'s context menu is open dismisses `todo.txt`'s menu, updates selection to `alpha-folder`, and opens `alpha-folder`'s context menu (matching `main` and `secondary-click-retargets-menu.jsonl`).
- **Actual**: The right-click dismisses `todo.txt`'s menu and swallows the secondary press; a second right-click is required to open `alpha-folder`'s menu.

## Root Cause

- **Strata layer**: `crates/strata-components/src/context_menu/view.rs:192-206, 233-236` mounts a full-window `{key}-scrim` with `.on_press_tx(scrim_dismiss)` and wraps the top menu surface in `.modal_tx(true, modal_dismiss)`. Neither forwards an outside secondary press to the underlying view.
- **Upstream Rune layer (`anomalyco/rune#2848`)**: In Rune `81d3d06` (`crates/rune/src/runtime/input/secondary.rs`), `outside_secondary_policy` hardcodes `OutsideSecondary::DismissRepost` to Windows only and returns `OutsideSecondary::DismissSwallow` on Linux and macOS with no per-modal opt-in (e.g., `El::modal_secondary_repost(bool)`).
- Reference in `main`: `src/ui/browser/context_menu.rs` (`install_secondary_release_retarget`), `src/ui/browser/context_menu/item_menu.rs:796`.

## Proposed Fix

1. Once upstream `anomalyco/rune#2848` adds an opt-in API (such as `El::modal_secondary_repost(true)`), enable it on the context menu modal in `crates/strata-components/src/context_menu/view.rs:234-236` and ensure `{key}-scrim` does not block secondary press hit-testing when `modal_tx` handles dismissal (or route scrim secondary press through Rune's stack-picking `Tx::elements_at` / repost path).
2. Remove the `known_bug` annotation from `tests/qa/scenarios/dialogs_and_menus/secondary-click-retargets-menu.jsonl` and verify it passes in CI.
