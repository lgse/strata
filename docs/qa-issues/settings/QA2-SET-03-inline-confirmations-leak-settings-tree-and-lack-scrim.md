---
id: QA2-SET-03
title: "Inline confirmation overlays (`Delete this theme?`, `Reset all keybinds?`) leak the underlying Settings tree to accessibility and lack a dimming scrim over Settings"
status: fixed
severity: P2
area: settings
source_pass: pass2
category: "Accessibility Bug"
feature_nodes: [settings/themes, settings/preferences, app/dialogs]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-SET-03: Inline confirmation overlays (`Delete this theme?`, `Reset all keybinds?`) leak the underlying Settings tree to accessibility and lack a dimming scrim over Settings

## Summary

Unlike `Delete this action?` (which uses `StrataDialog` on the modal overlay layer), `Delete this theme?`, `Reset all keybinds?`, and inline save notices use `inline_message` mounted as a sibling inside `settings-stack` while `settings-body` remains exposed to AccessKit. This leaks every underlying Settings control behind the modal (creating duplicate `"Delete"` buttons where targeting `name="Delete"` clicks the hidden row button behind the dialog and dismisses it without deleting), and visually floats the dialog off-center without a full-dialog modal dimming scrim.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `qa-agent.sh ver-set` Accessibility tree while `Delete this theme?` (`QA Custom`) is open:
    ```text
    button#settings-nav-general role="button" name="General" (36,118 216x48)
    button#settings-theme-delete-qa-custom role="button" name="Delete" (1086,374 28x28)
    dialog#settings-theme-delete-dialog role="dialog" name="Delete this theme?" description="QA Custom" (320,308 560x144)
      button#settings-theme-delete-cancel role="button" name="Cancel" (716,416 71x24)
      button#settings-theme-delete-confirm role="button" name="Delete" [focused] (793,416 71x24)
      button#settings-theme-delete-close role="button" name="Close dialog" (844,320 24x24)
    ```
    All background Settings sidebar and Appearance buttons remain live in the Accessibility tree alongside the confirmation dialog.

## Reproduction Steps

1. Have a custom theme (`QA Custom`) in `$XDG_CONFIG_HOME/strata/themes/qa-custom.toml` (or create one via `Add theme`).
2. Drive via `qa-drive.sh` or `qa-agent.sh`:
   ```json
   {"key":"ctrl+comma"}
   {"wait":{"dialog":"Settings"}}
   {"click":{"role":"button","name":"Appearance settings"}}
   {"click":{"role":"text","name":"Search themes"}}
   {"type":"QA Custom"}
   {"click":{"role":"button","name":"Delete"}}
   {"query":"tree"}
   ```
3. Observe `button#settings-nav-general` and `button#settings-theme-delete-qa-custom` remain present in the accessibility tree alongside `dialog#settings-theme-delete-dialog` and `button#settings-theme-delete-confirm`.
4. Similarly, add a keybind override on `Keyboard settings`, click `Reset all`, and run `{"query":"tree"}`.

## Expected vs Actual

- **Expected**: Nested confirmation dialogs inside Settings (`Delete this theme?`, `Reset all keybinds?`, save notices) render as true modal dialogs on the overlay layer (matching `Delete this action?` via `StrataDialog`), hiding background Settings controls from AccessKit and dimming the entire Settings surface behind them.
- **Actual**: `inline_message` mounts inside `settings-stack` while `settings-body` only calls `.inert()` (not `.a11y_hidden()` or modal isolation on `frame.layer`), leaking the entire Settings accessibility tree and exposing duplicate `"Delete"` buttons.

## Root Cause

- `crates/strata-app/src/settings_dialog/mod.rs:656-679`: sets `body = body.inert()` when `notice_open` is true and appends `inline_overlay` as a sibling inside `settings-stack` rather than mounting a stacked `StrataDialog` onto `frame.layer` (compare `actions::build_overlays(app, frame.layer)` at line `698`).
- `crates/strata-app/src/settings_dialog/message.rs:46-91`: `inline_message()` builds a non-modal `col()` with `.pin(Some(0.0), ...)` and `.fill(kit.c.scrim)` instead of using `StrataDialog` / `El::modal_tx`, so Rune's modal accessibility tree isolation never hides `settings-body`.

## Proposed Fix

1. Render `Delete this theme?`, `Reset all keybinds?`, and Settings save notices using `StrataDialog` on `frame.layer` (stacked above Settings, identical to `Delete this action?` in `actions::build_overlays`) — or mark `settings-body` `.a11y_hidden()` and make `inline_message` a proper modal scrim over the entire window/dialog.
2. Add an offscreen accessibility test opening `Delete this theme?` and `Reset all keybinds?` and asserting that no background `settings-nav-*` or row buttons appear in the accessibility tree while the confirmation is open, and that clicking `{"role":"button","name":"Delete"}` triggers `confirm_delete`.

## Resolution

- Replaced `settings_dialog::message::inline_message` (and deleted `crates/strata-app/src/settings_dialog/message.rs`) so `Delete this theme?`, `Reset all keybinds?`, and Settings save notices all render as stacked `StrataDialog` modals on `frame.layer` (`stacked(true)` over Settings, matching `Delete this action?` in `actions::build_overlays` and the standalone Update Dialog).
- Removed the `settings-stack` / `body.inert()` wrapper in `settings_dialog::build`; Rune's modal stack now isolates the accessibility tree (exposing zero background `settings-nav-*` or row controls and a single `"Delete"` button while `Delete this theme?` is open), keeps the full-window backdrop mounted, routes Escape / structural Escape aliases / Close X / outside clicks / Return cleanly, and returns focus inside Settings via `return_focus`.
- Updated `tests/qa/scenarios/preferences/unsaved-changes-one-notice.jsonl` (and its mutation patch) to check the `"Folder peeking"` switch state after Escape closes the modal save notice, and added offscreen behavioral tests covering all three dialogs.
