---
id: QA2-OPS-XFR-02
title: "Compress… dialog displays no visible error text when submitting an invalid archive name"
status: fixed
severity: P2
area: operations
source_pass: pass2
category: "UI/Visual Bug"
feature_nodes: [operations/archives]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-OPS-XFR-02: Compress… dialog displays no visible error text when submitting an invalid archive name

## Summary

Submitting an invalid archive name (such as `../outside`, `/foo`, or a reserved name) in the **Compress…** dialog highlights the `Archive name` field border in red and attaches an invisible AccessKit `description`, but renders zero visible error text anywhere in the dialog. Sighted users receive no explanation for why clicking **Compress** did nothing.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Reproduced live in `ver-ops-xfr` on Rune `81d3d067`: entered `../outside` in `Archive name` and clicked **Compress**. AccessKit tree under `dialog#compress-1-dialog`:
    ```text
    scroll-view#compress-1-body role="scroll pane" (360,298 480x180)
      label role="label" name="Archive name" (376,310 448x20)
      group#compress-1-name-frame role="panel" (376,334 448x24)
        text-input#compress-1-name role="text" name="Archive name" description="Names cannot contain /" text="../outside" [focused] (382,336 436x20)
      label role="label" name="Format" (376,370 448x20)
    ```
    No visible error label node is rendered anywhere in the dialog.
  - Verified in `crates/strata-app/src/compress/view.rs:101-131` (contrasted with `crates/strata-app/src/archive/view.rs:53-68`, which renders red `text(...)` below the Extract password input).

## Reproduction Steps

1. Start Strata in any directory containing `notes.txt`.
2. Open **Compress…**, enter an invalid archive name containing `/`, and click **Compress**:
   ```json
   {"select":{"entry":"notes.txt"}}
   {"click":{"entry":"notes.txt"},"button":3}
   {"wait":{"menu_items":{"contains":["Compress…"]}},"message":"menu"}
   {"click":{"menu_item":"Compress…"}}
   {"wait":{"dialog":true},"message":"compress dialog"}
   {"key":"ctrl+a"}
   {"type":"../outside"}
   {"click":{"dialog_button":"Compress"}}
   {"query":"tree"}
   ```
3. Inspect the dialog visually and via the AccessKit tree.

## Expected vs Actual

- **Expected**: Submitting an invalid archive name displays the validation reason (`"Names cannot contain /"`, `"That name is reserved"`, `"Enter a name"`, etc.) visibly in red below the `Archive name` field, matching Strata's Extract password dialog (`crates/strata-app/src/archive/view.rs:53-68`) and inline rename validation UX.
- **Actual**: The `Archive name` input border turns red and `text-input#compress-1-name` receives `description="Names cannot contain /"`, but no visible error text is drawn anywhere in the dialog.

## Root Cause

- `crates/strata-app/src/compress/view.rs:101-131` (`name_field`) sets `.invalid(invalid)` and `input = input.description(tr(error))` on the `text_input`, then returns only `field_frame(look, inner, form.name.focused, invalid)` without wrapping it in a `col()` that conditionally renders a red `text(tr(error))` (with `LiveRegion::Polite`) when `form.name_error` is `Some(error)`.

## Proposed Fix

- In `crates/strata-app/src/compress/view.rs:101-131` (`name_field`), wrap the `field_frame` in a `col().gap(look.space.xs)` and, when `let Some(error) = form.name_error`, append a `text(tr(error))` label styled with `kit.ty.small`, `kit.c.danger.fg`, `.wrap()`, and `.live_region(LiveRegion::Polite)` (matching `crates/strata-app/src/archive/view.rs:53-68`).
- Add a unit/offscreen test in `crates/strata-app/src/compress/tests.rs` asserting that submitting `../outside` renders a visible error label with `"Names cannot contain /"` inside the dialog.

## Resolution

- Added `name_section` in `crates/strata-app/src/compress/view.rs` to render the localized validation error visibly below the `Archive name` input (`kit.ty.small`, `kit.c.danger.fg`, `keep_words_whole`, `.wrap()`, `.live_region(LiveRegion::Polite)`) whenever `form.name_error` is `Some(error)`, matching `crates/strata-app/src/archive/view.rs`.
- Tracked `name_error_attempt` in `crates/strata-app/src/compress.rs` so repeated failed submissions refresh the polite live-region key.
- Extended `crates/strata-app/src/compress/tests.rs` to verify that invalid names (`../outside`, `.`, empty) keep the dialog open, mark `Archive name` invalid, and render a visible error label inside the dialog, and that editing to a valid name clears both the error label and invalid state.
