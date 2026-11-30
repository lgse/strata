---
id: QA2-APP-07
title: "Stacked Custom Action Editor (New action) hardcodes .blocking(true), ignoring backdrop clicks when clean"
status: fixed
severity: P2
area: app
source_pass: pass2
category: "Parity Gap"
feature_nodes: [app/dialogs, integration/custom-actions]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-APP-07: Stacked Custom Action Editor (New action) hardcodes .blocking(true), ignoring backdrop clicks when clean

## Summary

The stacked Custom Action Editor modal (`New action` / `Edit action`) opened over Settings unconditionally passes `.blocking(true)` to `StrataDialog`, so clicking the backdrop outside the dialog does nothing even when the form is completely clean and untouched.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live on `ver-app` (Rune `81d3d067`): opening Settings → **Actions** → **New action…** and immediately clicking the backdrop at `(5, 5)` without touching any field leaves `dialog = "New action"` open.
  - Source verified in `crates/strata-app/src/settings_dialog/actions/editor_view.rs:103-111` (line 110 unconditionally calls `.blocking(true)`).

## Reproduction Steps

1. Run via `qa-drive.sh`:
   ```json
   {"key":"ctrl+comma"}
   {"click":{"role":"button","name":"Actions"}}
   {"click":{"role":"button","name":"New action…"}}
   {"click":{"window":true},"at":[5,5]}
   {"query":"state"}
   ```
2. Observe `"dialog": "New action"` remains open despite the form being completely clean/untouched.

## Expected vs Actual

- **Expected** (`features/app/dialogs.md` `#107`, `qa/sweeps/app.md`: *"From Settings, open the action editor; close it by Escape, Enter, backdrop, and close button"*): Clicking the backdrop outside a clean/untouched Custom Action Editor dismisses the editor back to Settings; backdrop clicks should only be blocked while the form is dirty (unsaved edits) or actively saving.
- **Actual**: `editor_view.rs:110` hardcodes `.blocking(true)`, ignoring backdrop clicks unconditionally.

## Root Cause

- `crates/strata-app/src/settings_dialog/actions/editor_view.rs:103-111`:
  ```rust
  StrataDialog::new(
      format!("settings-action-editor-{}", session.generation),
      title,
      close_editor,
  )
  .open(true)
  .stacked(true)
  .blocking(true)
  ```
  Instead of computing `session.is_dirty() || session.saving`, `.blocking(true)` is hardcoded.

## Proposed Fix

- Replace `.blocking(true)` in `crates/strata-app/src/settings_dialog/actions/editor_view.rs:110` with `.blocking(session.is_dirty() || session.saving)` (matching the Compress dialog's dirty-form backdrop guard).
- Add a unit test in `crates/strata-app/src/settings_dialog/actions/` verifying backdrop click dismisses a clean `New action` editor back to Settings while keeping a dirty or saving editor open.

## Resolution

- Added an initial field snapshot (`EditorFields`) and `EditorSession::is_dirty()` / `EditorSession::blocks_backdrop()` (`self.is_dirty() || self.saving`) in `crates/strata-app/src/settings_dialog/actions/editor.rs`, covering all editable General, Script, and Behavior fields across both `New action` and `Edit action` sessions.
- Replaced the hardcoded `.blocking(true)` in `crates/strata-app/src/settings_dialog/actions/editor_view.rs` with `.blocking(session.blocks_backdrop())`, allowing backdrop clicks outside a clean editor to dismiss only the editor back to Settings while blocking backdrop clicks whenever the form has unsaved edits or is actively saving.
- Added offscreen regression tests in `crates/strata-app/src/settings_dialog/actions/tests.rs` covering clean `New action` and `Edit action` backdrop dismissal (with focus return to Settings) and dirty/saving backdrop blocking.
