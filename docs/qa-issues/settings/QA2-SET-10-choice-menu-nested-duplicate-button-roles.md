---
id: QA2-SET-10
title: "Every Settings dropdown wraps an interactive `toggle button` inside a duplicate `button` role with identical label and bounds"
status: fixed
severity: P2
area: settings
source_pass: pass2
category: "Accessibility Bug"
feature_nodes: [settings/preferences, app/accessibility]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-SET-10: Every Settings dropdown wraps an interactive `toggle button` inside a duplicate `button` role with identical label and bounds

## Summary

Every Settings dropdown built via `choice_menu()` (`Language`, `Default sort`, `Default sort direction`, `Search time limit`, `Search entry limit`, `Drag & drop to another device`, `Modified date format`, `Decoding backend`, `Interface font`, `File icon colors`, `Release channel`, `Omarchy variant`) exposes two nested interactive button roles (`button#settings-choice-<id>` wrapping `button#settings-choice-<id>-toggle`) with identical accessible name, description, and geometry. This creates noisy duplicate button nodes for screen readers and accessibility tree consumers.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `qa-agent.sh ver-set` Accessibility tree on Settings → General:
    ```text
    button#settings-choice-language role="button" name="Language" description="Auto-detect" (950,144 160x32)
      button#settings-choice-language-toggle role="toggle button" name="Language" description="Auto-detect" (950,144 160x32)
    ```
    And identically for `default-sort-key`, `default-sort-dir`, `release-channel`, `interface-font`, etc.

## Reproduction Steps

1. Launch Strata via `qa-drive.sh` or `qa-agent.sh`:
   ```json
   {"key":"ctrl+comma"}
   {"wait":{"dialog":"Settings"}}
   {"query":"tree"}
   ```
2. Inspect any `settings-choice-*` dropdown (e.g., `settings-choice-language`) — observe two nested button nodes with identical name, description, and bounds.

## Expected vs Actual

- **Expected**: Each Settings dropdown exposes a single interactive `button` / `toggle button` (or `combobox`) node in the accessibility tree, with any outer layout wrapper marked neutral (`role("none")`).
- **Actual**: `choice_menu()` sets `.role("button").label(title).description(spec.current)` on the non-focusable outer wrapper `el()` AND `choice_toggle_button()` sets `.role("button").label(title).description(current).checked(is_open)` on the inner focusable button, producing duplicate nested interactive controls.

## Root Cause

- `crates/strata-app/src/settings_dialog/controls.rs:486-497` (`choice_menu`):
  ```rust
  let mut wrapper = el()
      .key(format!("settings-choice-{id}"))
      .role("button")
      .label(title)
      .description(spec.current)
      .disabled(spec.disabled)
      .focusable(false)
      .child(inner);
  ```
- `crates/strata-app/src/settings_dialog/controls.rs:525-540` (`choice_toggle_button`): already exposes `.role("button").label(title).description(current).checked(is_open).focusable(!disabled).disabled(disabled)` on the interactive `toggle` button.

## Proposed Fix

1. Change the outer `wrapper` in `choice_menu()` (`crates/strata-app/src/settings_dialog/controls.rs:486-497`) to a neutral container (`.role("none")` without duplicate `.label`/`.description`/`.disabled`), or remove the wrapper altogether when `compact` sizing can live directly on `inner` (`buttons::on_return(toggle_key, toggle)`).
2. Check existing QA/unit tests that reference `settings-choice-{id}` vs `settings-choice-{id}-toggle` so key stability is preserved without duplicating the accessibility button role.
3. Add an accessibility tree test asserting each `choice_menu` emits exactly one interactive button node.

## Resolution

Removed the redundant non-focusable `role("button")` wrapper `el()` from `choice_menu()`, `font_picker::build()`, and `release_picker::build_control()` so each Settings dropdown returns its single interactive `toggle` button (`buttons::on_return(toggle_key, toggle)`) directly, preserving compact full-width sizing, accessible name, current-value description, toggle checked state, disabled state, and Return/Escape/click menu behavior. Updated the affected Settings unit tests and QA scenarios (`settings-choice-buttons-expose-value`, `settings-choice-options-expose-chosen`, `language-selection-after-relaunch`) to target the single `toggle button` node directly, and added an accessibility regression test covering all Settings dropdowns across inline and compact layouts.
