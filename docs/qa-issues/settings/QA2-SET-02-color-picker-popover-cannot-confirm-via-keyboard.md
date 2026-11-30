---
id: QA2-SET-02
title: "Custom Theme Editor color picker popover cannot be confirmed via keyboard (`Return` does not close; `Escape` reverts color)"
status: fixed
severity: P1
area: settings
source_pass: pass2
category: "Accessibility Bug"
feature_nodes: [settings/themes]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-SET-02: Custom Theme Editor color picker popover cannot be confirmed via keyboard (`Return` does not close; `Escape` reverts color)

## Summary

In the Custom Theme Editor, the `ColorPicker` popover has no `Done`/`Apply` button, pressing `Return` in the `Hex color` input updates the preview without closing the popover, and pressing `Escape` closes the popover while **reverting** the color back to its pre-open value. As a result, only clicking outside the popover with a pointer commits a picked color — keyboard-only users have no way to confirm a color change.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `qa-agent.sh ver-set` Accessibility tree:
    ```text
    # After typing "#ff0000" into "Hex color" and pressing Return:
    dialog#settings-theme-color-background-popover-content role="dialog" name="Background" (225,344 264x328)
    # After pressing Escape:
    button#settings-theme-color-background-button role="button" name="Background" description="#03111e" [focused] (330,676 54x24)
    ```
    The popover stayed open on `Return`, and `Escape` reverted `#ff0000` back to `#03111e`.

## Reproduction Steps

1. Launch Strata via `qa-drive.sh` or `qa-agent.sh`:
   ```json
   {"key":"ctrl+comma"}
   {"wait":{"dialog":"Settings"}}
   {"click":{"role":"button","name":"Appearance settings"}}
   {"reveal_control":{"role":"button","name":"Add theme"}}
   {"click":{"role":"button","name":"Add theme"}}
   {"reveal_control":{"role":"button","name":"Background"}}
   {"click":{"role":"button","name":"Background"}}
   {"click":{"role":"text","name":"Hex color"}}
   {"key":"ctrl+a"}
   {"type":"#ff0000"}
   {"key":"Return"}
   {"query":"tree"}
   ```
2. Observe `dialog#settings-theme-color-background-popover-content` remains open with no `Done`/`Apply` button.
3. Press `{"key":"Escape"}` and run `{"query":"tree"}` — observe `button#settings-theme-color-background-button` reverted to `description="#03111e"`.

## Expected vs Actual

- **Expected**: Pressing `Return` in the `Hex color` input (when valid) or activating an explicit `Done`/`Apply` control commits the chosen color, closes the popover, and returns focus to the swatch button; `Escape` cancels and reverts to the pre-open value.
- **Actual**: `Return` commits the text without closing the popover, no confirm button exists, and `Escape` reverts the chosen color — making keyboard-only color confirmation impossible.

## Root Cause

- `crates/strata-components/src/controls/color_picker/view/parts.rs:308-318`: the `Hex color` `on_input_key` handler on `Key::Enter` runs `let moved = w.st(s).commit_text(); w.commit(s, moved, tx); true` without closing the popover (`close(false)`).
- `crates/strata-components/src/controls/color_picker/state.rs:338-355`: `close(cancel: true)` (invoked on `Escape`) unconditionally restores `self.hsv = start`, reverting any color edited via sliders or hex input, and the popover renders no keyboard-accessible confirm action (`close(false)`).

## Proposed Fix

1. In `crates/strata-components/src/controls/color_picker/view/parts.rs:312-318`, when `Key::Enter` is pressed on a valid hex value (or after committing text with `!state.invalid`), close the popover with `cancel = false` (committing the value and returning focus to the swatch trigger button).
2. Add a keyboard-focusable `Done` (or `Apply`) button inside the `ColorPicker` popover (or allow `Enter` while the saturation/hue sliders are focused to commit & close) so keyboard users who adjust color via arrow keys on the plane/hue sliders can also confirm without touching the mouse.
3. Add a unit/offscreen test in `crates/strata-components/src/controls/color_picker/tests.rs` verifying that typing a valid hex color + `Return` commits and closes the popover, while `Escape` cancels and reverts.

## Resolution

- Updated `ColorPicker` so pressing `Return` in the `Hex color` input commits and closes the popover (`close(false)`) when the hex text is valid, returning focus to the swatch trigger button, while keeping the popover open in its invalid state when the hex text is invalid.
- Enabled `Return` confirmation on the Saturation/Value plane, Hue slider, and Alpha slider when the picker is open in a popover, and added a keyboard-focusable `Done` confirm button to the popover footer (localized via `PickerWords::done` using the existing `"Done"` translation key across all 13 locales, and activated with `Return` or `Space`).
- Enabled `Return` activation on the trigger swatch button and preserved `Escape` cancellation (reverting to the pre-open value and returning focus to the trigger button) and outside-click confirmation.
- Added offscreen behavioral tests in `crates/strata-components/src/controls/color_picker/tests.rs` and `crates/strata-app/src/settings_dialog/theme_editor/tests.rs`.
