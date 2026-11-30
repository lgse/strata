---
id: QA2-INT-DSK-04
title: "Settings → Actions `PROBLEMS` error text overflows card border and window edge"
status: fixed
severity: P2
area: integration
source_pass: pass2
category: "UI/Visual Bug"
feature_nodes: [integration/custom-actions]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-INT-DSK-04: Settings → Actions `PROBLEMS` error text overflows card border and window edge

## Summary

In Settings → **Actions**, broken custom-action error messages under **PROBLEMS** fail to wrap inside their flex row container. Long validation or TOML parse errors render on a single unwrapped line that bleeds straight through the right border of the 816 px card, across the Settings dialog margin, and gets hard-clipped at the edge of the window.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Reproduced live in QA session `ver-int-dsk` on Rune `81d3d067` (`1200×760` viewport) both in `query: tree` and visually in `ver-actions-list.png` / `ver-actions-printer-list.png`:
    ```text
    group#settings-action-problem-missing-tool role="panel" (312,270 816x48)
      label role="label" name="missing-tool: The action file is not valid TOML: unknown field `kinds`, expected one of `schema_version`, `id`, `name`, `description`, `icon`, `enabled`, `menu`, `when`, `run`" (330,284 1365x20)
    ```
  - The red error label spans `1365 px` wide (`x=330..1695`) inside an `816 px` card (`x=312..1128`), visibly overflowing the card border and clipping at the `1200 px` window edge.

## Reproduction Steps

1. Start Strata (`"$QA" ver-int-dsk start --bus`).
2. Create an invalid manifest in `$XDG_CONFIG_HOME/strata/actions/missing-tool/action.toml` (for example, placing `kinds = ["file"]` at the top level instead of under `[when]`):
   ```toml
   schema_version = 1
   id = "missing-tool"
   name = "Missing Tool"
   kinds = ["file"]
   [run]
   runtime = "command"
   program = "echo"
   ```
3. Open Settings → **Actions**:
   ```json
   {"key":"ctrl+comma"}
   {"click":{"role":"button","name":"Actions"}}
   {"query":"tree"}
   ```
4. Observe `group#settings-action-problem-missing-tool` (`w=816`) containing a single-line `1365×20` label overflowing past the card border and off the window.

## Expected vs Actual

- **Expected**: Problem messages wrap cleanly onto multiple lines inside the `816 px` card bounds (respecting the `18 px` horizontal padding), growing the row height vertically so the full error message is readable without clipping.
- **Actual**: The `text(line).wrap()` node inside `row().w_full()` lacks `.min_w(0.0).grow(1.0)` (or a `col()` container), so flex layout measures its intrinsic unwrapped width (`1365 px`) and renders it past the card and window borders.

## Root Cause

- `crates/strata-app/src/settings_dialog/actions/view.rs:384-395`:
  ```rust
  row()
      .key(format!("settings-action-problem-{}", failure.directory))
      .w_full()
      .px(18.0)
      .py(14.0)
      .child(
          text(line)
              .font(look.kit.ty.ui_medium)
              .color(look.kit.c.danger.fg)
              .wrap(),
      )
  ```
  In Rune's flex layout, a `text(...).wrap()` child inside a horizontal `row()` does not shrink below its unwrapped intrinsic width unless constrained with `.min_w(0.0).grow(1.0)` (or placed inside a `col().w_full()` with `.w_full()`).

## Proposed Fix

- In `crates/strata-app/src/settings_dialog/actions/view.rs:384-395`, add `.min_w(0.0).grow(1.0)` to `text(line).wrap()` (or switch the outer container from `row()` to `col().w_full()` and give the text `.w_full()`).
- Add a headless layout test with a long `ActionLoadFailure` message asserting that the rendered label's right edge stays strictly inside `settings-action-problem-<dir>`'s right edge and wraps across multiple lines.

## Resolution

- Switched `problem_row` in `crates/strata-app/src/settings_dialog/actions/view.rs` to `col().w_full().min_w(0.0)` and constrained its error label with `.w_full().min_w(0.0).wrap_anywhere()` so both multi-word validation messages and long unbroken tokens wrap cleanly within the `PROBLEMS` card bounds across desktop and narrow widths while preserving `settings-action-problem-<directory>` and the Settings search highlight wrapper.
- Updated `action_row`'s summary label in `crates/strata-app/src/settings_dialog/actions/view.rs` with `.w_full().min_w(0.0).wrap_anywhere()` so long unbroken unavailable executable tokens also wrap cleanly inside the row without overflowing into adjacent controls.
- Added `problem_and_action_rows_wrap_long_messages_and_tokens_inside_card_bounds` in `crates/strata-app/src/settings_dialog/actions/tests.rs`.
