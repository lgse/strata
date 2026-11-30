---
id: QA2-INT-DSK-01
title: "Custom Action Editor `Script` tab pushes `Script file`/`Program` off-screen and leaves `Arguments` stuck at 280 px"
status: fixed
severity: P1
area: integration
source_pass: pass2
category: "UI/Visual Bug"
feature_nodes: [integration/custom-actions]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: [QA2-SET-01, QA2-INT-DSK-03]
---

# QA2-INT-DSK-01: Custom Action Editor `Script` tab pushes `Script file`/`Program` off-screen and leaves `Arguments` stuck at 280 px

## Summary

On the **Script** tab of the Custom Action Editor (`New action…` / `Edit action`), the **Runtime** segmented control stretches across 100% of the dialog's 716 px content width, shoving its right-hand sibling field (**Script file** in Python/Bash mode, or **Program** in Command mode) completely outside the 760 px dialog bounds where it is invisible and unclickable. In addition, in **Command** runtime mode, the **Arguments** multiline textarea omits `.w_full()` and renders at a narrow 280 px width instead of filling the 716 px panel.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Reproduced live in QA session `ver-int-dsk` on Rune `81d3d067` (`1200×760` viewport) with exact AccessKit tree geometry:
    ```text
    dialog#settings-action-editor-1-dialog (220,78 760x604)  # right edge x=980
      scroll-view#settings-action-editor-tab-1-scroll (236,190 728x302)
        group#settings-action-editor-runtime (236,234 716x32)
        label name="Program" (970,206 55x20)
        group#settings-action-editor-program (970,234 199x28)
          text-input#input name="Program" (978,240 183x16)
        group#settings-action-editor-arguments (236,320 280x156)
          multiline-text-input#input name="Arguments" (244,328 264x18)
    ```
  - Same off-screen displacement reproduced in Python/Bash mode (`settings-action-editor-entrypoint` at `x=970..1226`, outside dialog `x=220..980`), and visually confirmed in Pass 2 screenshots (`action-editor-script-dark.png`, `action-editor-script-command-dark.png`, `action-editor-cmd-validation-light.png`, `action-editor-narrow-light.png`).

## Reproduction Steps

1. Start Strata (`"$QA" ver-int-dsk start --bus`).
2. Open Settings → **Actions** → **New action…** → **Script** tab:
   ```json
   {"key":"ctrl+comma"}
   {"click":{"role":"button","name":"Actions"}}
   {"click":{"role":"button","name":"New action…"}}
   {"click":{"role":"page tab","name":"Script"}}
   {"query":"tree"}
   ```
3. Observe `group#settings-action-editor-runtime` spanning `w=716` (`x=236..952`), pushing `Script file` (`x=970`) off the right edge of the dialog (`x=220..980`).
4. Click the **Command** runtime toggle (`{"click":{"role":"toggle button","name":"Command"}}`) and run `{"query":"tree"}`.
5. Observe `group#settings-action-editor-program` pushed off-screen at `x=970..1169` (making Command actions impossible to author with the pointer) and `group#settings-action-editor-arguments` stuck at `w=280` (`(236,320 280x156)`).

## Expected vs Actual

- **Expected**:
  1. **Runtime** takes only its intrinsic width (or shares the row cleanly with `min_w(0.0)` / constrained width), leaving **Script file** (Python/Bash) and **Program** (Command) completely visible and clickable inside the dialog at both standard and narrow widths.
  2. The **Arguments** multiline textarea in Command runtime spans the full available panel width (`716 px`, matching the heading above it and the Python/Bash `Script` editor).
- **Actual**:
  1. `group#settings-action-editor-runtime` expands to `716 px`, pushing `Script file` and `Program` to `x=970` (outside the `x=220..980` dialog).
  2. `group#settings-action-editor-arguments` renders at `280×156` (under 40% of the panel width).

## Root Cause

- `crates/strata-app/src/settings_dialog/actions/editor_view.rs:291-295, 701-714`: `top_row` puts `field_block(look, "Runtime", "How it starts", runtime_bar)` directly inside `row().w_full().gap(18.0)`, and `field_block` returns `col().w_full().gap(8.0)...` (`line 713`). Because the first child of the flex row requests `w_full()` (100% of the row = 716 px), it consumes the entire row width and shoves `secondary_field.grow(1.0)` past the right edge of the dialog.
- `crates/strata-app/src/settings_dialog/actions/editor_view.rs:393-401`: `arguments_section` builds `text_area(...).rows(8).build(kit).key(EDITOR_ARGUMENTS_KEY)` without `.w_full()`, so the multiline text area falls back to its default `280 px` intrinsic width.

## Proposed Fix

- In `crates/strata-app/src/settings_dialog/actions/editor_view.rs`:
  1. Give the **Runtime** `field_block` an intrinsic or fixed/shrinkable width (do not apply `.w_full()` to the first child of `top_row` — e.g., add a `field_block_intrinsic` / non-`w_full` variant or wrap in a flex-basis / explicit width container while giving `secondary_field` `.min_w(0.0).grow(1.0)`), and ensure both blocks stay inside dialog bounds on narrow viewports (stacking vertically if needed).
  2. Chain `.w_full()` onto the `Arguments` `text_area` element at lines `393-400`.
- Add a headless layout test asserting that on the **Script** tab in both Python and Command runtimes (at `1200×760` and narrow `640×520`), `settings-action-editor-runtime`, `settings-action-editor-entrypoint` / `settings-action-editor-program`, and `settings-action-editor-arguments` all lie strictly within `settings-action-editor-1-dialog`'s horizontal bounds and `settings-action-editor-arguments` fills the content width.

## Resolution

- Sized the **Runtime** field block in `crates/strata-app/src/settings_dialog/actions/editor_view.rs` with `.w_fit()` inside a wrapping `top_row` (`row().w_full().flex_wrap().gap(18.0)`), giving the companion **Script file** / **Program** field `.grow(1.0).min_w(260.0)` so both controls share the row cleanly and wrap cleanly on narrower viewports.
- Added `.width(None)` to the Command runtime **Arguments** `text_area` so it spans the full panel width instead of falling back to `rune_kit::TextArea`'s 280 px default width.
- Added behavioral regression test `settings_dialog::actions::tests::script_tab_fields_accept_pointer_focus_and_typing_across_runtimes_and_widths` verifying pointer focus and typing into **Script file**, **Program**, and the right side of **Arguments** at both `1200×760` and `640×520`.
