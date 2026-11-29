---
id: APP-09
title: "Structural key aliases (escape, activate, focus_next, arrows) are not wired to dialogs, menus, or Settings"
status: open
severity: P1
area: app
source_pass: pass1
category: "Parity Gap"
feature_nodes: [app/keyboard-shortcuts/remapping, app/window/key-dispatch]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# APP-09: Structural key aliases (escape, activate, focus_next, arrows) are not wired to dialogs, menus, or Settings

## Summary

Remapped structural key aliases (`escape`, `activate`, `focus_next`, `focus_previous`, `up`, `down`, `left`, `right`) do not work in modal dialogs, context menus, popovers, Settings, or the F1 Shortcut Reference on `strata-next`. Although `strata-desktop` defines `KeyPress::unclaimed_alias()`, it has zero callers in `strata-app` or `strata-components`.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `crates/strata-desktop/src/keys/parts.rs:53-57` defines `KeyPress::unclaimed_alias()`, with zero callers across `crates/strata-app/` and `crates/strata-components/`.
  - Rune already provides `El::on_key_preview` (`anomalyco/rune#1879` / PR `#2010`) + `Tx::send_key`, which intercept before `text_input` and modals and redeliver same-frame; `strata-next` has zero calls to `on_key_preview`.

## Reproduction Steps

1. In Settings → Keyboard (or `settings.toml`), add `<Control>bracketleft` to `escape` (or remap `focus_next` / `activate` / arrows).
2. Open a modal dialog (e.g., `Shift+Delete`), Settings (`Ctrl+,`), F1 Shortcut Reference, or a context menu.
3. Press `Ctrl+[` (the remapped `escape` alias).
4. Observe that the dialog/menu/popover/Settings/F1 ignores the alias and stays open.

## Expected vs Actual

- **Expected** (`main` `src/ui/keys/alias.rs`, `lgse/strata#1885`): Keys added to `escape`, `activate`, `focus_next`, `focus_previous`, `up`, `down`, `left`, or `right` act as those canonical keys across the file list, sidebar, dialogs, menus, popovers, file chooser, and Settings (while respecting multi-line text-box guards).
- **Actual**: Modal/menu/popover handlers (`dialog/keys.rs:30`, `reference/keys.rs:108,124`, `ContextMenu`, and Rune's native Tab/Enter/Escape handling) only inspect raw `rune::KeyEvent` without translating `unclaimed_alias()`, and `commands/owners.rs:149-169` cuts dispatch past `ZoomShortcut` when modals/menus/popovers are open.

## Root Cause

- `crates/strata-desktop/src/keys/parts.rs:53-57` (`KeyPress::unclaimed_alias`) is completely unwired.
- `crates/strata-app/src/shell/chrome.rs` does not install a root `El::on_key_preview` interceptor translating unclaimed structural aliases via `Tx::send_key`.

## Proposed Fix

- Install a root `on_key_preview` handler at the window/shell dispatch boundary in `crates/strata-app` that rewrites unclaimed structural aliases (`press.unclaimed_alias()`) into synthetic canonical `rune::KeyEvent`s via `tx.send_key(...)` (with re-entrancy guard and multi-line text-field guards matching `main`'s `src/ui/keys/alias.rs`).
- Port `main`'s `src/ui/window/tests/keyboard_dispatch/structural_aliases.rs` covering dialogs, menus, popovers, Settings, and F1.
