---
id: QA2-OPS-DND-08
title: "Progress Dock header buttons duplicate name into description, causing double screen-reader announcements"
status: fixed
severity: P3
area: operations
source_pass: pass2
category: "Accessibility Bug"
feature_nodes: [operations/progress/dock, app/accessibility]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-OPS-DND-08: Progress Dock header buttons duplicate name into description, causing double screen-reader announcements

## Summary

On completed Progress Dock cards, the header icon buttons (`Keep notification` pin toggle and `Dismiss notification` close button) pass the exact same string to both `.label(...)` and `.help(...)`. Because Rune exposes `.help(...)` as the element's accessible `description`, AccessKit / AT-SPI2 announces each button's text twice (e.g., `"Keep notification, toggle button, Keep notification"`).

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live QA (`ver-ops-dnd`, Rune `81d3d067`) AccessKit tree on completed Compression card:
    ```text
    button#dock-card-1-pin role="toggle button" name="Keep notification" description="Keep notification" (1118,596 16x16)
    button#dock-card-1-cancel role="button" name="Dismiss notification" description="Dismiss notification" (1140,596 16x16)
    ```
  - Source verified at `crates/strata-components/src/progress_dock/view.rs:168-176,329-339`.

## Reproduction Steps

1. Trigger any docked operation (e.g. `Compress…`) and wait for its completed card to appear:
   ```json
   {"wait":{"present":{"role":"button","name":"Dismiss completed notification"}},"timeout_ms":20000}
   {"query":"tree"}
   ```
2. Inspect `button#dock-card-*-pin` and `button#dock-card-*-cancel` in the accessibility tree.
3. Observe both buttons expose identical `name` and `description` attributes (`name="Keep notification" description="Keep notification"` and `name="Dismiss notification" description="Dismiss notification"`).

## Expected vs Actual

- **Expected**: Icon buttons must not emit an identical redundant `description` repeating `name` verbatim (per Strata's accessibility convention). If hover tooltips are desired on these icon-only controls, their accessible description should either be omitted when identical to `name` or provide genuinely distinct supplemental context.
- **Actual**: `.label(...)` and `.help(...)` receive identical strings, causing AccessKit/AT-SPI2 to duplicate `name` into `description` and speak both aloud.

## Root Cause

- `crates/strata-components/src/progress_dock/view.rs:171-172`:
  ```rust
  .label(words.keep.clone())
  .help(words.keep.clone())
  ```
- `crates/strata-components/src/progress_dock/view.rs:333-334`:
  ```rust
  .label(words.dismiss.clone())
  .help(words.dismiss.clone())
  ```
  (By contrast, running cards at lines `344-345` use distinct strings: `.label(op.spec.cancel_label.clone())` e.g. `"Cancel deleting"` vs `.help(words.cancel_operation.clone())` `"Cancel operation"`.)

## Proposed Fix

1. In `crates/strata-components/src/progress_dock/view.rs:171-172` and `333-334`, clear redundant accessible description when `.help(...)` repeats `.label(...)` verbatim (e.g., use `.description("")` if Rune supports suppressing `help` from `description`, or drop duplicate `.help(...)` / provide distinct descriptive help text, matching how Strata handles icon buttons elsewhere in `strata-components`).
2. Add an accessibility unit test in `crates/strata-components/src/progress_dock/` asserting `node.description() != node.label()` on completed card header buttons.

## Resolution

- Updated the completed card pin (`Keep notification`) and dismiss (`Dismiss notification`) `IconButton` builders in `crates/strata-components/src/progress_dock/view.rs` to set `.help(...)` without repeating the same string in `.label(...)`, letting `rune_kit::IconButton` supply both the accessible name and hover tooltip while omitting a duplicate accessible description.
- Guarded the running card cancel button in `DockView::card_close_button` so `.label(op.spec.cancel_label)` is only attached when it is non-empty and differs from `words.cancel_operation`, preserving distinct descriptions (e.g., `"Cancel deleting"` / `"Cancel operation"`) while suppressing duplicates when `cancel_label` matches the default `"Cancel operation"`.
- Added regression test `dock_header_buttons_omit_duplicate_a11y_descriptions_while_keeping_tooltips` in `crates/strata-components/src/progress_dock/tests.rs` verifying AccessKit names/descriptions and hover tooltips across completed and running cards.
